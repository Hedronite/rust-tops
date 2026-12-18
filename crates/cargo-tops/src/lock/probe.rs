//! Asking a tool for its version: one command, a time limit, and a reason in
//! words when it does not answer.
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long one `--version` ask may take.
pub(crate) const PROBE_LIMIT: Duration = Duration::from_secs(10);

/// How often a running ask is looked at.
const POLL: Duration = Duration::from_millis(5);

/// Set on every [`probe_in`] ask. `rustup` installs a toolchain the host lacks
/// when a proxy is run, and the limit would kill that install partway, leaving
/// a broken toolchain behind. With this the proxy says it is not installed.
const NO_INSTALL: (&str, &str) = ("RUSTUP_AUTO_INSTALL", "0");

#[cfg(unix)]
mod signal_forward {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    use rustix::process::{kill_process_group, Pid, Signal};

    static SIGNAL_HANDLER: OnceLock<()> = OnceLock::new();
    pub(super) static INTERRUPTED: AtomicBool = AtomicBool::new(false);
    pub(super) static ACTIVE_PROBES: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    /// Registers a one-time `SIGINT`/`SIGTERM` forwarder so terminating
    /// `cargo-tops` during a hung probe also kills the probe's process group.
    ///
    /// `PR_SET_PDEATHSIG` is intentionally deferred under `unsafe_code = "forbid"`
    /// (RT-P6): `CommandExt::pre_exec` and raw `prctl` both require `unsafe`.
    pub(super) fn ensure_handler() {
        SIGNAL_HANDLER.get_or_init(|| {
            let Ok(mut signals) = signal_hook::iterator::Signals::new([
                signal_hook::consts::signal::SIGINT,
                signal_hook::consts::signal::SIGTERM,
            ]) else {
                return;
            };
            std::thread::spawn(move || {
                for sig in signals.forever() {
                    INTERRUPTED.store(true, Ordering::SeqCst);
                    kill_groups(&ACTIVE_PROBES);
                    signal_hook::low_level::emulate_default_handler(sig).ok();
                }
            });
        });
    }

    pub(super) fn kill_pgid(pid: u32) {
        let leader = i32::try_from(pid).ok().and_then(Pid::from_raw);
        if let Some(leader) = leader {
            kill_process_group(leader, Signal::KILL).ok();
        }
    }

    pub(super) fn kill_groups(probes: &Mutex<Vec<u32>>) {
        let active = probes.lock().unwrap_or_else(PoisonError::into_inner);
        for &pid in &*active {
            kill_pgid(pid);
        }
    }
}

#[cfg(not(unix))]
mod signal_forward {
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;
    pub(super) static INTERRUPTED: AtomicBool = AtomicBool::new(false);
    pub(super) static ACTIVE_PROBES: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    pub(super) fn ensure_handler() {}
    pub(super) fn kill_pgid(_pid: u32) {}
}

/// Tracks a live probe's process group while `run_probe` waits on it.
struct ProbeGuard<'a> {
    probes: &'a std::sync::Mutex<Vec<u32>>,
    pid: u32,
}

impl<'a> ProbeGuard<'a> {
    fn register(
        probes: &'a std::sync::Mutex<Vec<u32>>,
        pid: u32,
        interrupted: &AtomicBool,
    ) -> Self {
        probes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(pid);
        if interrupted.load(Ordering::SeqCst) {
            signal_forward::kill_pgid(pid);
        }
        Self { probes, pid }
    }
}

impl Drop for ProbeGuard<'_> {
    fn drop(&mut self) {
        self.probes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|&id| id != self.pid);
    }
}

/// A probe that runs each argv in `dir` with the [`PROBE_LIMIT`], and installs
/// nothing: see [`NO_INSTALL`].
pub(crate) fn probe_in(dir: &Path) -> impl FnMut(&[&str]) -> Result<String, String> + '_ {
    move |argv| {
        guard_argv(dir, argv, &[NO_INSTALL])?;
        run_probe_set(dir, argv, PROBE_LIMIT, &[NO_INSTALL])
    }
}

/// [`probe_in`] under the toolchain `channel`: what the tools print once a
/// toolchain file names it. `cargo tops` run through `cargo` inherits the
/// toolchain it was started with, so the channel has to be said.
pub(crate) fn probe_under<'a>(
    dir: &'a Path,
    channel: &'a str,
) -> impl FnMut(&[&str]) -> Result<String, String> + 'a {
    let set = [NO_INSTALL, ("RUSTUP_TOOLCHAIN", channel)];
    move |argv| {
        guard_argv(dir, argv, &set)?;
        run_probe_set(dir, argv, PROBE_LIMIT, &set)
    }
}

/// What `argv` printed on stdout when it exited 0 within `limit`; otherwise
/// the reason, as `could not run`, `exited N`, `was stopped by a signal` or
/// `timed out after <limit>`. The limit covers the whole ask, the read of its
/// output included. The command runs in a group of its own, and a command that
/// runs past the limit is killed with everything it started.
pub(crate) fn run_probe(dir: &Path, argv: &[&str], limit: Duration) -> Result<String, String> {
    guard_argv(dir, argv, &[])?;
    run_probe_set(dir, argv, limit, &[])
}

#[derive(Debug, PartialEq, Eq)]
enum RustupVersion {
    Absent,
    Modern,
    Old(String),
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Installed {
    names: Vec<String>,
    default: Option<String>,
}

fn guard_argv(dir: &Path, argv: &[&str], set: &[(&str, &str)]) -> Result<(), String> {
    if !needs_rustup_guard(argv) {
        return Ok(());
    }
    let explicit = set
        .iter()
        .find(|(key, _)| *key == "RUSTUP_TOOLCHAIN")
        .map(|(_, value)| *value);
    guard_rustup(dir, explicit)
}

fn needs_rustup_guard(argv: &[&str]) -> bool {
    let Some((program, rest)) = argv.split_first() else {
        return false;
    };
    if *program == "rustup" {
        return rest.first() == Some(&"component");
    }
    is_rustup_proxy(program)
}

fn is_rustup_proxy(program: &str) -> bool {
    matches!(
        program,
        "cargo" | "rustc" | "cargo-clippy" | "cargo-fmt" | "rustfmt" | "clippy-driver" | "rustdoc"
    )
}

/// Refuse a read-only probe under an old rustup when the effective toolchain
/// is not installed. Older rustup ignores `RUSTUP_AUTO_INSTALL=0` and would
/// download it; rustup 1.28.1+ honours [`NO_INSTALL`].
pub(crate) fn guard_rustup(dir: &Path, explicit: Option<&str>) -> Result<(), String> {
    let env = std::env::var("RUSTUP_TOOLCHAIN").ok();
    guard_with(dir, explicit, env.as_deref(), "rustup")
}

fn guard_with(
    dir: &Path,
    explicit: Option<&str>,
    env: Option<&str>,
    program: &str,
) -> Result<(), String> {
    match rustup_version_with(dir, program) {
        RustupVersion::Absent | RustupVersion::Modern => Ok(()),
        RustupVersion::Old(version) => ensure_toolchain(dir, explicit, env, program, &version),
    }
}

fn rustup_version_with(dir: &Path, program: &str) -> RustupVersion {
    let out = Command::new(program)
        .arg("--version")
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => RustupVersion::Absent,
        Err(_) => RustupVersion::Old("unknown".to_string()),
        Ok(out) => classify_version(&out),
    }
}

fn classify_version(out: &std::process::Output) -> RustupVersion {
    if !out.status.success() {
        return RustupVersion::Old("unknown".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    match parse_rustup_semver(&text) {
        Some(version) if version >= (1, 28, 1) => RustupVersion::Modern,
        Some(version) => RustupVersion::Old(format!("{}.{}.{}", version.0, version.1, version.2)),
        None => RustupVersion::Old("unknown".to_string()),
    }
}

fn parse_rustup_semver(text: &str) -> Option<(u64, u64, u64)> {
    let word = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("rustup "))?
        .split_whitespace()
        .next()?;
    let mut parts = word.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?;
    let digits = patch.split(|ch: char| !ch.is_ascii_digit()).next()?;
    if digits.is_empty() {
        return None;
    }
    Some((major, minor, digits.parse().ok()?))
}

fn ensure_toolchain(
    dir: &Path,
    explicit: Option<&str>,
    env: Option<&str>,
    program: &str,
    version: &str,
) -> Result<(), String> {
    let requested = channel_from(dir, explicit, env.map(str::to_string));
    let installed = match installed_toolchains_with(dir, program) {
        Ok(installed) => installed,
        Err(why) => return Err(guard_error(version, requested.as_deref(), Some(&why))),
    };
    let Some(channel) = requested.or(installed.default.clone()) else {
        return Err(guard_error(version, None, None));
    };
    if installed
        .names
        .iter()
        .any(|name| toolchain_matches(&channel, name))
    {
        Ok(())
    } else {
        Err(guard_error(version, Some(&channel), None))
    }
}

fn channel_from(dir: &Path, explicit: Option<&str>, env: Option<String>) -> Option<String> {
    explicit
        .filter(|channel| !channel.is_empty())
        .map(str::to_string)
        .or_else(|| env.filter(|channel| !channel.is_empty()))
        .or_else(|| {
            let file = crate::init_meta::toolchain_file(dir, None)?;
            let raw = std::fs::read_to_string(file).ok()?;
            crate::facts::toolchain_channel(&raw)
        })
}

fn installed_toolchains_with(dir: &Path, program: &str) -> Result<Installed, String> {
    let out = Command::new(program)
        .args(["toolchain", "list"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "could not run `rustup toolchain list`".to_string())?;
    if !out.status.success() {
        return Err("`rustup toolchain list` failed".to_string());
    }
    Ok(parse_toolchains(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_toolchains(text: &str) -> Installed {
    let mut installed = Installed::default();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(name) = trimmed.split_whitespace().next() else {
            continue;
        };
        if trimmed.contains("(default)") {
            installed.default = Some(name.to_string());
        }
        installed.names.push(name.to_string());
    }
    installed
}

fn toolchain_matches(channel: &str, installed: &str) -> bool {
    installed == channel
        || installed
            .strip_prefix(channel)
            .is_some_and(|rest| rest.starts_with('-'))
}

fn guard_error(version: &str, channel: Option<&str>, detail: Option<&str>) -> String {
    let channel = channel.unwrap_or("<channel>");
    let extra = detail.map_or(String::new(), |why| format!(" ({why})"));
    format!(
        "rustup {version} cannot guarantee a read-only probe for toolchain `{channel}`{extra}: \
         the toolchain is not installed; upgrade to rustup 1.28.1+ or run `rustup toolchain \
         install {channel}`"
    )
}

/// [`run_probe`] with the variables in `set` added to the command's
/// environment.
fn run_probe_set(
    dir: &Path,
    argv: &[&str],
    limit: Duration,
    set: &[(&str, &str)],
) -> Result<String, String> {
    signal_forward::ensure_handler();
    run_probe_with(dir, argv, (limit, set), &signal_forward::INTERRUPTED)
}

fn run_probe_with(
    dir: &Path,
    argv: &[&str],
    (limit, set): (Duration, &[(&str, &str)]),
    interrupted: &AtomicBool,
) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or("no command")?;
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        .envs(set.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().map_err(|_| "could not run".to_string())?;
    let _guard = ProbeGuard::register(&signal_forward::ACTIVE_PROBES, child.id(), interrupted);
    let (sender, output) = mpsc::channel();
    if let Some(mut out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            out.read_to_end(&mut bytes).ok();
            sender
                .send(String::from_utf8_lossy(&bytes).into_owned())
                .ok();
        });
    }
    let deadline = Instant::now() + limit;
    wait_within(&mut child, deadline, limit, interrupted)?;
    // The command has exited; what it left holding the pipe has until the
    // deadline to let go of it.
    output
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| stop_or_timeout(&mut child, limit, interrupted))
}

/// Waits for `child` to exit 0, or kills it when `deadline` has passed or
/// an interrupt signal arrived.
fn wait_within(
    child: &mut Child,
    deadline: Instant,
    limit: Duration,
    interrupted: &AtomicBool,
) -> Result<(), String> {
    loop {
        if interrupted.load(Ordering::SeqCst) {
            return Err(wait_for_signal_exit(child));
        }
        let status = child
            .try_wait()
            .map_err(|_| "could not wait for it".to_string())?;
        match status {
            Some(status) => return finished(status),
            None if Instant::now() >= deadline => return Err(give_up(child, limit)),
            None => std::thread::sleep(POLL),
        }
    }
}

fn stop_or_timeout(child: &mut Child, limit: Duration, interrupted: &AtomicBool) -> String {
    if interrupted.load(Ordering::SeqCst) {
        wait_for_signal_exit(child)
    } else {
        give_up(child, limit)
    }
}

/// Gives the signal thread time to terminate `cargo-tops` with the forwarded
/// signal before returning an error, preventing a race to `exit(3)`.
fn wait_for_signal_exit(child: &mut Child) -> String {
    child.wait().ok();
    std::thread::sleep(Duration::from_millis(200));
    "was stopped by a signal".to_string()
}

fn finished(status: ExitStatus) -> Result<(), String> {
    if status.success() {
        Ok(())
    } else {
        Err(exit_words(status))
    }
}

/// Kills `child`, which has run past `limit`, with the group it leads, and says
/// so.
fn give_up(child: &mut Child, limit: Duration) -> String {
    kill_group(child);
    child.kill().ok();
    child.wait().ok();
    format!("timed out after {limit:?}")
}

/// Ends the process group `child` leads, so a hung tool does not leave its own
/// children behind.
fn kill_group(child: &Child) {
    signal_forward::kill_pgid(child.id());
}

fn exit_words(status: ExitStatus) -> String {
    status.code().map_or_else(
        || "was stopped by a signal".to_string(),
        |code| format!("exited {code}"),
    )
}

#[cfg(test)]
pub(super) use crate::scratch::Scratch;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn here() -> std::path::PathBuf {
        std::env::current_dir().expect("cwd")
    }

    #[test]
    fn a_command_that_exits_0_gives_its_stdout() {
        let out = run_probe(&here(), &["sh", "-c", "echo hi; echo err >&2"], PROBE_LIMIT);
        assert_eq!(out.as_deref(), Ok("hi\n"));
    }

    #[test]
    fn a_command_that_exits_non_zero_says_which_code() {
        let out = run_probe(&here(), &["sh", "-c", "echo hi; exit 101"], PROBE_LIMIT);
        assert_eq!(out, Err("exited 101".to_string()));
    }

    #[test]
    fn a_command_that_does_not_exist_could_not_run() {
        let out = run_probe(&here(), &["a-tool-nobody-has-installed"], PROBE_LIMIT);
        assert_eq!(out, Err("could not run".to_string()));
        assert_eq!(
            run_probe(&here(), &[], PROBE_LIMIT),
            Err("no command".to_string())
        );
    }

    #[test]
    fn a_command_that_runs_past_the_limit_is_killed_and_says_so() {
        let began = Instant::now();
        let out = run_probe(
            &here(),
            &["sh", "-c", "sleep 30"],
            Duration::from_millis(200),
        );
        assert_eq!(out, Err("timed out after 200ms".to_string()));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_command_killed_by_a_signal_says_so() {
        let out = run_probe(&here(), &["sh", "-c", "kill -9 $$"], PROBE_LIMIT);
        assert_eq!(out, Err("was stopped by a signal".to_string()));
    }

    #[test]
    fn the_limit_is_ten_seconds() {
        assert_eq!(PROBE_LIMIT, Duration::from_secs(10));
    }

    #[test]
    fn the_probe_runs_in_the_directory_it_is_given() {
        let dir = std::env::temp_dir();
        let out = probe_in(&dir)(&["pwd"]).expect("pwd");
        assert_eq!(
            std::path::Path::new(out.trim()).canonicalize().ok(),
            dir.canonicalize().ok()
        );
    }

    #[test]
    fn only_a_probe_in_a_directory_turns_toolchain_installs_off() {
        let script = &["sh", "-c", "echo \"${RUSTUP_AUTO_INSTALL-unset}\""];
        let dir = here();
        assert_eq!(probe_in(&dir)(script).as_deref(), Ok("0\n"));
        let inherited = std::env::var("RUSTUP_AUTO_INSTALL").unwrap_or("unset".to_string());
        assert_eq!(
            run_probe(&dir, script, PROBE_LIMIT),
            Ok(format!("{inherited}\n"))
        );
    }

    /// Whether the process `pid` is still there, waiting up to two seconds for
    /// a killed one to be reaped.
    fn gone(pid: &str) -> bool {
        for _ in 0..40 {
            let alive = Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if !alive {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn a_hung_command_is_killed_with_the_children_it_started() {
        let scratch = Scratch::new("tree");
        let script = "sleep 60 & echo $! > child.pid; sleep 60";
        let out = run_probe(
            &scratch.0,
            &["sh", "-c", script],
            Duration::from_millis(500),
        );
        assert_eq!(out, Err("timed out after 500ms".to_string()));
        let pid = std::fs::read_to_string(scratch.0.join("child.pid")).expect("pid file");
        assert!(gone(pid.trim()), "child outlived probe");
    }

    #[test]
    fn a_command_that_leaves_a_child_holding_its_output_is_bounded_and_the_child_ends() {
        let scratch = Scratch::new("holder");
        let script = "echo line; sleep 60 & echo $! > child.pid";
        let began = Instant::now();
        let out = run_probe(
            &scratch.0,
            &["sh", "-c", script],
            Duration::from_millis(500),
        );
        assert_eq!(out, Err("timed out after 500ms".to_string()));
        assert!(began.elapsed() < Duration::from_secs(10));
        let pid = std::fs::read_to_string(scratch.0.join("child.pid")).expect("pid file");
        assert!(gone(pid.trim()), "child outlived probe");
    }

    #[test]
    fn a_command_that_exits_having_started_nothing_is_not_held_to_the_deadline() {
        let began = Instant::now();
        let out = run_probe(&here(), &["sh", "-c", "echo line"], Duration::from_secs(30));
        assert_eq!(out.as_deref(), Ok("line\n"));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn active_probes_guard_clears_and_kills_live_groups() {
        let probes = std::sync::Mutex::new(Vec::new());
        let flag = AtomicBool::new(false);
        let sentinel_pid = u32::MAX;
        {
            let _guard = ProbeGuard::register(&probes, sentinel_pid, &flag);
            assert!(probes.lock().expect("lock").contains(&sentinel_pid));
        }
        assert!(probes.lock().expect("lock").is_empty());

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60"]);
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().expect("spawn");
        {
            let _guard = ProbeGuard::register(&probes, child.id(), &flag);
            signal_forward::kill_groups(&probes);
        }
        assert!(!child.wait().expect("wait").success());
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_flag_stops_wait_and_timeout_helpers() {
        let probes = std::sync::Mutex::new(Vec::new());
        let flag = AtomicBool::new(false);
        let interrupted = AtomicBool::new(true);
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60"]);
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().expect("spawn");
        let _guard = ProbeGuard::register(&probes, child.id(), &interrupted);
        assert!(!child.wait().expect("wait").success());

        let out = run_probe_with(
            &here(),
            &["sh", "-c", "sleep 30"],
            (Duration::from_secs(5), &[]),
            &interrupted,
        );
        assert_eq!(out, Err("was stopped by a signal".to_string()));

        let mut quick = Command::new("sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("quick");
        assert_eq!(
            stop_or_timeout(&mut quick, Duration::from_millis(50), &interrupted),
            "was stopped by a signal"
        );
        let mut slow_cmd = Command::new("sh");
        slow_cmd.args(["-c", "sleep 30"]);
        std::os::unix::process::CommandExt::process_group(&mut slow_cmd, 0);
        let mut slow = slow_cmd.spawn().expect("slow");
        assert_eq!(
            stop_or_timeout(&mut slow, Duration::from_millis(50), &flag),
            "timed out after 50ms"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_detached_setsid_grandchild_holding_stdout_is_bounded_by_deadline() {
        let scratch = Scratch::new("setsid");
        let pid_file = scratch.0.join("detached.pid");
        let grandchild_py = format!(
            "import os, pathlib, time; os.setsid(); pathlib.Path({:?}).write_text(str(os.getpid())); print('detached', flush=True); time.sleep(60)",
            pid_file.to_string_lossy()
        );
        let parent_py = format!(
            "import subprocess, sys; subprocess.Popen([sys.executable, '-c', {:?}])",
            grandchild_py
        );
        let began = Instant::now();
        let out = run_probe(
            &scratch.0,
            &["python3", "-c", &parent_py],
            Duration::from_millis(400),
        );
        let elapsed = began.elapsed();
        let pid = std::fs::read_to_string(&pid_file).expect("detached pid");
        let trimmed = pid.trim();
        Command::new("kill").args(["-9", trimmed]).status().ok();
        assert!(gone(trimmed), "detached process failed to exit");
        assert_eq!(out, Err("timed out after 400ms".to_string()));
        assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
    }

    #[test]
    fn rustup_version_parsing_and_classification_helpers() {
        assert_eq!(
            parse_rustup_semver("rustup 1.26.0 (stub)\n"),
            Some((1, 26, 0))
        );
        assert_eq!(parse_rustup_semver("rustup 1.28.1"), Some((1, 28, 1)));
        assert_eq!(parse_rustup_semver("rustup 1.29.4+dev"), Some((1, 29, 4)));
        assert_eq!(
            parse_rustup_semver("info: note\nrustup 1.29.3 (edbc831ce 2026-11-02)\n"),
            Some((1, 29, 3))
        );
        for bad in [
            "",
            "rustup",
            "info: nothing",
            "rustup 1.2",
            "rustup 1.2.x",
            "rustup 1.2.",
        ] {
            assert_eq!(parse_rustup_semver(bad), None, "{bad}");
        }
    }

    #[test]
    fn rustup_guard_flags_only_rustup_proxies() {
        for argv in [
            &["rustc", "--version"][..],
            &["cargo", "nextest", "--version"],
            &["cargo-clippy", "--version"],
            &["cargo-fmt", "--version"],
            &["rustfmt", "--version"],
            &["clippy-driver", "--version"],
            &["rustdoc", "--version"],
            &["rustup", "component", "list", "--installed"],
        ] {
            assert!(needs_rustup_guard(argv), "{argv:?}");
        }
        for argv in [
            &["sh", "-c", "true"][..],
            &["rustup", "--version"],
            &["rustup", "toolchain", "list"],
        ] {
            assert!(!needs_rustup_guard(argv), "{argv:?}");
        }
        assert!(guard_argv(Path::new("."), &["sh", "-c", "true"], &[]).is_ok());
    }

    #[test]
    fn rustup_toolchain_names_match_exact_or_a_triple_prefix() {
        for (channel, installed) in [
            ("1.80.0", "1.80.0"),
            ("1.80.0", "1.80.0-aarch64-apple-darwin"),
            ("1.80.0", "1.80.0-x86_64-unknown-linux-gnu"),
            ("custom", "custom"),
        ] {
            assert!(
                toolchain_matches(channel, installed),
                "{channel} {installed}"
            );
        }
        for (channel, installed) in [
            ("1.80", "1.80.0-x86_64-unknown-linux-gnu"),
            ("1.80.0", "1.80.00-x86_64-unknown-linux-gnu"),
            ("1.80.0", "1.80.0x"),
            ("1.80.0", "2.80.0"),
        ] {
            assert!(
                !toolchain_matches(channel, installed),
                "{channel} {installed}"
            );
        }
    }

    #[test]
    fn rustup_toolchain_list_parses_names_and_default() {
        let listed = parse_toolchains(
            "1.99.1-aarch64-apple-darwin (default)\n\n1.80.0-x86_64-unknown-linux-gnu\n   \ncustom (active)\n",
        );
        assert_eq!(
            listed.names,
            [
                "1.99.1-aarch64-apple-darwin",
                "1.80.0-x86_64-unknown-linux-gnu",
                "custom"
            ]
        );
        assert_eq!(
            listed.default.as_deref(),
            Some("1.99.1-aarch64-apple-darwin")
        );
        assert_eq!(parse_toolchains("custom (active)\n").default, None);
    }

    #[test]
    fn rustup_requested_channel_precedence() {
        let dir = Scratch::new("channel");
        let file = dir.0.join("rust-toolchain.toml");
        std::fs::write(&file, "[toolchain]\nchannel = \"1.95.0\"\n").expect("write");
        assert_eq!(
            channel_from(&dir.0, Some("1.80.0"), Some("1.90.0".into())),
            Some("1.80.0".to_string())
        );
        assert_eq!(
            channel_from(&dir.0, Some(""), Some("1.90.0".into())),
            Some("1.90.0".to_string())
        );
        assert_eq!(
            channel_from(&dir.0, None, Some("".into())),
            Some("1.95.0".to_string())
        );
        assert_eq!(channel_from(&dir.0, None, None), Some("1.95.0".to_string()));
        let empty = Scratch::new("no-channel");
        assert_eq!(channel_from(&empty.0, None, None), None);
    }

    #[cfg(unix)]
    fn fake_rustup(label: &str, body: &str) -> (Scratch, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = Scratch::new(label);
        let path = dir.0.join("rustup");
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write rustup");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod rustup");
        (dir, path)
    }

    #[cfg(unix)]
    #[test]
    fn rustup_guard_refuses_missing_toolchain_on_old_rustup() {
        let (dir, program) = fake_rustup(
            "old-rustup",
            "if [ \"$1\" = --version ]; then echo 'rustup 1.26.0 (stub)'; exit 0; fi\n\
             if [ \"$1 $2\" = 'toolchain list' ]; then echo '1.99.1-aarch64-apple-darwin (default)'; exit 0; fi\n\
             exit 1\n",
        );
        let program = program.to_str().expect("utf8 path");
        let err = guard_with(&dir.0, Some("1.80.0"), None, program).expect_err("missing");
        for want in [
            "rustup 1.26.0",
            "1.80.0",
            "rustup 1.28.1+",
            "rustup toolchain install 1.80.0",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        assert!(guard_with(&dir.0, Some("1.99.1"), None, program).is_ok());
        assert!(guard_with(&dir.0, None, None, program).is_ok());
        let file = dir.0.join("rust-toolchain.toml");
        std::fs::write(&file, "[toolchain]\nchannel = \"1.95.0\"\n").expect("write");
        let err = guard_with(&dir.0, None, None, program).expect_err("file missing");
        assert!(err.contains("1.95.0") && err.contains("1.28.1"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn rustup_guard_accepts_modern_and_absent_rustup() {
        let marker = Scratch::new("modern-marker");
        let marker_path = marker.0.join("listed");
        let (dir, program) = fake_rustup(
            "modern-rustup",
            &format!(
                "if [ \"$1\" = --version ]; then echo 'rustup 1.28.1 (stub)'; exit 0; fi\n\
                 echo listed > '{}'\nexit 0\n",
                marker_path.display()
            ),
        );
        let program = program.to_str().expect("utf8");
        assert!(guard_with(&dir.0, Some("1.80.0"), None, program).is_ok());
        assert!(!marker_path.exists(), "modern rustup must not list");
        let absent = dir.0.join("missing-rustup");
        assert!(guard_with(&dir.0, Some("1.80.0"), None, absent.to_str().expect("utf8")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rustup_guard_refuses_an_unreadable_list_or_missing_program() {
        let (dir, program) = fake_rustup(
            "unknown-rustup",
            "if [ \"$1\" = --version ]; then echo 'rustup nonsense'; exit 0; fi\n\
             if [ \"$1 $2\" = 'toolchain list' ]; then exit 1; fi\n\
             exit 1\n",
        );
        let program = program.to_str().expect("utf8");
        let err = guard_with(&dir.0, Some("1.80.0"), None, program).expect_err("unreadable list");
        assert!(err.contains("unknown") && err.contains("1.80.0"), "{err}");
        let plain = dir.0.join("plain");
        std::fs::write(&plain, "x").expect("write plain");
        let err = guard_with(&dir.0, Some("1.80.0"), None, plain.to_str().expect("utf8"))
            .expect_err("not executable");
        assert!(
            err.contains("could not run") && err.contains("1.80.0"),
            "{err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rustup_guard_refuses_an_unknown_version_with_no_default_toolchain() {
        let (dir, program) = fake_rustup(
            "failed-version",
            "if [ \"$1\" = --version ]; then exit 1; fi\n\
             if [ \"$1 $2\" = 'toolchain list' ]; then exit 0; fi\n\
             exit 1\n",
        );
        let err = guard_with(&dir.0, None, None, program.to_str().expect("utf8"))
            .expect_err("no default toolchain");
        assert!(
            err.contains("<channel>") && err.contains("unknown"),
            "{err}"
        );
    }

    #[cfg(unix)]
    fn write_exec(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write script");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
    }

    #[cfg(unix)]
    #[test]
    fn run_probe_guards_proxies_before_spawning() {
        if std::env::var_os("RT_PROBE_GUARD_CHILD").is_some() {
            probe_guard_child();
            return;
        }
        let scratch = Scratch::new("run-probe-guard");
        let bin = scratch.0.join("bin");
        std::fs::create_dir_all(&bin).expect("mkdir bin");
        write_exec(
            &bin.join("rustup"),
            "if [ \"$1\" = --version ]; then echo 'rustup 1.26.0 (stub)'; exit 0; fi\n\
             if [ \"$1 $2\" = 'toolchain list' ]; then echo '1.99.1-aarch64-apple-darwin (default)'; exit 0; fi\n\
             exit 1\n",
        );
        let spawned = scratch.0.join("spawned");
        write_exec(
            &bin.join("cargo"),
            &format!(": > '{}'\nexit 0\n", spawned.display()),
        );
        let pin = scratch.0.join("rust-toolchain.toml");
        std::fs::write(&pin, "[toolchain]\nchannel = \"1.80.0\"\n").expect("write pin");
        let search = std::env::join_paths([bin, PathBuf::from("/usr/bin"), PathBuf::from("/bin")])
            .expect("PATH");
        let status = Command::new(std::env::current_exe().expect("current exe"))
            .arg("lock::probe::tests::run_probe_guards_proxies_before_spawning")
            .arg("--exact")
            .arg("--nocapture")
            .env("PATH", search)
            .env_remove("RUSTUP_TOOLCHAIN")
            .env("RT_PROBE_GUARD_CHILD", "1")
            .env("RT_PROBE_GUARD_DIR", &scratch.0)
            .status()
            .expect("spawn child test");
        assert!(status.success(), "child probe guard test failed");
        assert!(!spawned.exists(), "cargo proxy must not run");
    }

    #[cfg(unix)]
    fn probe_guard_child() {
        let dir = PathBuf::from(std::env::var_os("RT_PROBE_GUARD_DIR").expect("child dir"));
        let err = run_probe(&dir, &["cargo", "--version"], PROBE_LIMIT).expect_err("guard refuses");
        assert!(
            err.contains("rustup 1.26.0") && err.contains("1.80.0"),
            "{err}"
        );
    }
}
