//! `cargo tops init`: write an instance and its atomic-write engine.

use anyhow::{anyhow, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::InitArgs;
use crate::config::TopsConfig;
use crate::{facts, init_meta, parse_config, profiles, skills, steps};

#[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
pub(crate) fn init(args: &InitArgs) -> Result<()> {
    let (dir, class, name) = (
        args.path.as_path(),
        args.class.as_str(),
        args.name.as_deref(),
    );
    let fallback = dir_name(dir).unwrap_or_else(|| "unnamed".to_string());
    let rustc = lock_rustc(dir)?;
    let plan = init_meta::plan(&init_meta::Request {
        dir,
        name_flag: name,
        dir_name: &fallback,
        lock_rustc: &rustc,
        laws: args.laws,
    })?;
    let crate_name = plan.name.as_str();
    let msrv = plan.settings.msrv.as_deref().unwrap_or(&rustc);
    // An unknown class fails here, before any directory or file is written.
    let yaml = with_init_exemptions(&profiles::profile_yaml_with(
        class,
        crate_name,
        &plan.settings,
    )?);

    // The strict-table merge and every file's contents are computed and
    // validated first: a manifest that cannot be merged into, or a template
    // that cannot be rendered, leaves the directory exactly as it was.
    let merge = init_meta::plan_merge(dir, class)?;
    let cfg = parse_config(Path::new("rust-tops.yaml"), &yaml)?;
    let merge_notes = merge.report().notes.clone();
    let mut targets: Vec<Target> = init_files(class, &yaml, msrv, &plan, &agents_for(args))?
        .into_iter()
        .map(|(rel, contents)| Target::announced(rel, contents))
        .collect();
    if let Some((_, merged)) = merge.into_write() {
        targets.push(Target::quiet("Cargo.toml", merged));
    }
    if args.skills {
        targets.extend(skills::plan().into_iter().map(|(rel, contents)| {
            Target::announced(&rel, profiles::pinned_protocol_links(&contents))
        }));
    }
    // Every target, the skills tree included, is staged beside itself first
    // and renamed into place after, so a write that fails anywhere leaves the
    // directory as it was.
    write_all_or_nothing(dir, &targets, args)?;
    if args.skills {
        println!("{}", crate::SKILLS_NOTE);
    }
    print_notes(dir, &cfg, &plan, &yaml, &merge_notes);

    println!(
        "initialized rust-tops for {crate_name} ({class}) in {}",
        dir.display()
    );
    println!("next: cargo tops check && cargo tops gate");
    Ok(())
}

/// What the run has to say: the values it chose, the merge's notes, and the
/// rows the floor will still fail.
fn print_notes(
    dir: &Path,
    cfg: &TopsConfig,
    plan: &init_meta::Plan,
    yaml: &str,
    merge_notes: &[String],
) {
    print_init_notes(plan, yaml);
    for note in merge_notes {
        println!("{note}");
    }
    for note in init_meta::floor_notes(dir, cfg) {
        println!("{note}");
    }
}

/// `AGENTS.md` for this run: `--skills` writes `docs/REVIEW.md` beside it.
fn agents_for(args: &InitArgs) -> String {
    let also: &[&str] = if args.skills {
        &["docs/REVIEW.md"]
    } else {
        &[]
    };
    profiles::agents_md(also)
}

/// Every file `init` writes, with its contents, computed before the first of
/// them is: a template that cannot be rendered leaves the directory alone.
fn init_files(
    class: &str,
    yaml: &str,
    msrv: &str,
    plan: &init_meta::Plan,
    agents: &str,
) -> Result<Vec<(&'static str, String)>> {
    let mut files: Vec<(&'static str, String)> = vec![
        ("rust-tops.yaml", yaml.to_string()),
        ("rust-tops.lock", profiles::LOCK_TEMPLATE.to_string()),
    ];
    if plan.write_toolchain {
        files.push(("rust-toolchain.toml", profiles::rust_toolchain_toml(msrv)));
    }
    files.extend([
        ("AGENTS.md", agents.to_string()),
        ("RUST-TOPS.md", profiles::adoption_record(yaml)),
        ("clippy.toml", profiles::clippy_toml(class)?),
        (".config/nextest.toml", profiles::NEXTEST_TOML.to_string()),
        (".cargo/mutants.toml", profiles::MUTANTS_TOML.to_string()),
        (".cargo-crap.toml", profiles::CARGO_CRAP_TOML.to_string()),
        ("deny.toml", profiles::DENY_TOML.to_string()),
        (
            ".github/workflows/rust-tops.yml",
            profiles::workflow_yml(class),
        ),
    ]);
    Ok(files)
}

/// One target of an atomic write: where the bytes go, what they are, whether
/// the run names the file on stdout as it lands, and whether it replaces an
/// existing file without `--force` (the merged manifest).
pub(crate) struct Target {
    pub(crate) rel: String,
    pub(crate) contents: String,
    pub(crate) announce: bool,
    pub(crate) replace: bool,
}

impl Target {
    fn announced(rel: &str, contents: String) -> Target {
        Target {
            rel: rel.to_string(),
            contents,
            announce: true,
            replace: false,
        }
    }

    /// The manifest, replaced in place and written without a line of its own.
    fn quiet(rel: &str, contents: String) -> Target {
        Target {
            rel: rel.to_string(),
            contents,
            announce: false,
            replace: true,
        }
    }
}

/// What this run made, so a rollback removes exactly that and nothing else:
/// the temp files it created, and the directories it created, in the order it
/// created them.
#[derive(Default)]
struct Created {
    dirs: Vec<PathBuf>,
    temps: Vec<PathBuf>,
}

impl Created {
    /// Removes this run's temps and then its directories, deepest first. A
    /// directory that was there before the run is not in the list, so no
    /// rollback can remove it.
    fn discard(&mut self) {
        for temp in self.temps.drain(..) {
            drop(fs::remove_file(temp));
        }
        for dir in self.dirs.drain(..).rev() {
            drop(fs::remove_dir(dir));
        }
    }
}

/// A file staged beside its target, waiting for the commit.
struct Staged {
    temp: PathBuf,
    target: PathBuf,
    announce: bool,
}

/// What a target held before the commit.
struct Original {
    bytes: Vec<u8>,
    #[cfg(unix)]
    mode: u32,
}

/// Writes every target or none of them: each target's bytes go to a fresh temp
/// beside it first, then each temp is renamed into place. A failure at any
/// step removes this run's temps and directories and puts back every target it
/// had already replaced.
pub(crate) fn write_all_or_nothing(dir: &Path, targets: &[Target], args: &InitArgs) -> Result<()> {
    write_all_or_nothing_with(dir, targets, args, rename_into_place)
}

/// [`write_all_or_nothing`], with the rename as a parameter: the tests fail it
/// at a chosen target.
fn write_all_or_nothing_with(
    dir: &Path,
    targets: &[Target],
    args: &InitArgs,
    rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let mut created = Created::default();
    let mut staged: Vec<Staged> = Vec::new();
    for target in targets {
        match stage_target(dir, target, args, &mut created) {
            Ok(Some(file)) => staged.push(file),
            Ok(None) => {}
            Err(err) => {
                created.discard();
                return Err(err);
            }
        }
    }
    commit_staged(&staged, &mut created, rename)
}

/// Renames a staged temp over its target.
fn rename_into_place(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

/// One target: a link at it is refused, an existing file is kept unless the
/// run may replace it, a read-only file is refused, and the bytes go to a
/// fresh temp beside it.
fn stage_target(
    dir: &Path,
    target: &Target,
    args: &InitArgs,
    created: &mut Created,
) -> Result<Option<Staged>> {
    let path = dir.join(&target.rel);
    let at_target = fs::symlink_metadata(&path).ok();
    if !clear_to_write(&path, at_target.as_ref(), target, args)? {
        return Ok(None);
    }
    let parent_rel = Path::new(&target.rel)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    ensure_dirs(dir, &parent_rel, &path, created)?;
    let (temp, mut file) = create_temp(dir, Path::new(&target.rel), &path, created)?;
    std::io::Write::write_all(&mut file, target.contents.as_bytes())
        .with_context(|| format!("write {}", path.display()))?;
    drop(file);
    set_mode(&temp, at_target.as_ref())?;
    Ok(Some(Staged {
        temp,
        target: path,
        announce: target.announce,
    }))
}

/// Whether this target may be written now, and whether it is skipped: a link
/// or a directory at it is refused, an existing file is kept unless the run
/// may replace it, and a read-only file is refused.
fn clear_to_write(
    path: &Path,
    at_target: Option<&fs::Metadata>,
    target: &Target,
    args: &InitArgs,
) -> Result<bool> {
    refuse_link(path, at_target)?;
    refuse_dir(path, at_target)?;
    if at_target.is_some() && !may_replace(target, args) {
        println!("skip existing {}", path.display());
        return Ok(false);
    }
    refuse_read_only(path)?;
    Ok(true)
}

/// A link at a target is refused: the write would land wherever it points.
fn refuse_link(path: &Path, at_target: Option<&fs::Metadata>) -> Result<()> {
    match at_target.is_some_and(|meta| meta.file_type().is_symlink()) {
        true => Err(anyhow!(
            "refusing to write {}: it is a symlink, and init does not follow one",
            path.display()
        )),
        false => Ok(()),
    }
}

/// A directory at a target is refused: a rename cannot replace one.
fn refuse_dir(path: &Path, at_target: Option<&fs::Metadata>) -> Result<()> {
    match at_target.is_some_and(fs::Metadata::is_dir) {
        true => Err(anyhow!(
            "refusing to write {}: it is a directory",
            path.display()
        )),
        false => Ok(()),
    }
}

/// A read-only file the run would replace is refused before it is staged.
fn refuse_read_only(path: &Path) -> Result<()> {
    #[cfg(unix)]
    match is_read_only(path) {
        true => Err(anyhow!(
            "refusing to write {}: it is read-only",
            path.display()
        )),
        false => Ok(()),
    }
    #[cfg(not(unix))]
    Ok(())
}

/// Whether an existing file may be replaced: by `--force`, or because the
/// merge edits a file the crate already has.
fn may_replace(target: &Target, args: &InitArgs) -> bool {
    args.force || target.replace
}

/// Makes each directory on the way to a target, recording the ones this run
/// created. A link or a file where a directory belongs is refused, as before.
fn ensure_dirs(dir: &Path, parent_rel: &Path, target: &Path, created: &mut Created) -> Result<()> {
    ensure_dirs_with(dir, parent_rel, target, created, |at| fs::create_dir(at))
}

/// [`ensure_dirs`], with `mkdir` as a parameter: the tests take the name away
/// between one attempt and the next.
fn ensure_dirs_with(
    dir: &Path,
    parent_rel: &Path,
    target: &Path,
    created: &mut Created,
    mkdir: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<()> {
    let mut at = dir.to_path_buf();
    for part in parent_rel.components() {
        at.push(part);
        ensure_dir(&at, target, created, &mkdir)?;
    }
    Ok(())
}

/// Makes one directory, recording it when this run created it. A link, a file,
/// or a name that will not stay put where a directory belongs is refused: init
/// does not follow one.
fn ensure_dir(
    at: &Path,
    target: &Path,
    created: &mut Created,
    mkdir: &impl Fn(&Path) -> std::io::Result<()>,
) -> Result<()> {
    for _ in 0..64 {
        if try_make(at, target, created, mkdir)? {
            return Ok(());
        }
    }
    Err(refused(target, at))
}

/// One attempt: makes the directory and records it, or settles for one that
/// already holds the name. `false` means the name moved while the run looked
/// at it, and the next attempt is worth making.
fn try_make(
    at: &Path,
    target: &Path,
    created: &mut Created,
    mkdir: &impl Fn(&Path) -> std::io::Result<()>,
) -> Result<bool> {
    match mkdir(at) {
        Ok(()) => {
            created.dirs.push(at.to_path_buf());
            Ok(true)
        }
        Err(err) => match settle(at, target, &err)? {
            Settle::Held => Ok(true),
            Settle::Moving => Ok(false),
        },
    }
}

/// What a failed `mkdir` means for the name: a directory holds it, it is gone
/// again, or it cannot be made at all.
enum Settle {
    Held,
    Moving,
}

fn settle(at: &Path, target: &Path, err: &std::io::Error) -> Result<Settle> {
    match err.kind() {
        std::io::ErrorKind::AlreadyExists => held_or_gone(at, target),
        std::io::ErrorKind::NotFound => Ok(Settle::Moving),
        _ => Err(anyhow!("create {}: {err}", at.display())),
    }
}

/// The name is taken: by a directory, or by something this run refuses, or by
/// nothing at all.
fn held_or_gone(at: &Path, target: &Path) -> Result<Settle> {
    match fs::symlink_metadata(at) {
        Ok(meta) => settle_meta(&meta, at, target),
        Err(_) => Ok(Settle::Moving),
    }
}

fn settle_meta(meta: &fs::Metadata, at: &Path, target: &Path) -> Result<Settle> {
    match meta.file_type().is_symlink() || !meta.is_dir() {
        true => Err(refused(target, at)),
        false => Ok(Settle::Held),
    }
}

/// Creates a fresh temp file beside the target, exclusively, so a file that
/// already holds that name is never touched. The name carries the process id
/// and an attempt number, and a collision simply tries the next one.
fn create_temp(
    dir: &Path,
    rel: &Path,
    target: &Path,
    created: &mut Created,
) -> Result<(PathBuf, std::fs::File)> {
    let parent = Parent::open(dir, rel, target)?;
    for attempt in 0..64 {
        let name = temp_name(target, attempt);
        let path = dir.join(rel).with_file_name(&name);
        match parent.create_new(&name) {
            Ok(file) => {
                created.temps.push(path.clone());
                return Ok((path, file));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(anyhow!("create {}: {err}", path.display())),
        }
    }
    Err(anyhow!(
        "refusing to write {}: the run found no free temp name",
        target.display()
    ))
}

/// The name of a target's temp file: the target's own name, an attempt
/// number, and a suffix that says who made it.
fn temp_name(target: &Path, attempt: u32) -> std::ffi::OsString {
    let stem = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    std::ffi::OsString::from(format!("{stem}.rust-tops-init-{attempt}.tmp"))
}

/// Whether a file exists and none of its permission bits allow a write.
#[cfg(unix)]
fn is_read_only(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o222 == 0,
        Err(_) => false,
    }
}

/// The temp takes the mode of the file it replaces, so a replace keeps that
/// file's permission bits; a file the run creates gets the default.
fn set_mode(temp: &Path, at_target: Option<&fs::Metadata>) -> Result<()> {
    #[cfg(unix)]
    if let Some(meta) = at_target {
        fs::set_permissions(temp, meta.permissions())
            .with_context(|| format!("set the mode of {}", temp.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (temp, at_target);
    }
    Ok(())
}

/// Renames every temp into place. On a failure the targets already renamed get
/// their bytes and modes back, the remaining temps go, and so do the
/// directories this run made: the tree ends as it started.
fn commit_staged(
    staged: &[Staged],
    created: &mut Created,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    let originals: Vec<Option<Original>> = staged
        .iter()
        .map(|file| read_original(&file.target))
        .collect();
    for (index, file) in staged.iter().enumerate() {
        if let Err(err) = rename(&file.temp, &file.target) {
            // A rename that fails may still have landed, so the target it was
            // for is restored too: adding back a file that was there, or
            // removing one that was not.
            for (done, original) in staged.iter().zip(&originals).take(index + 1).rev() {
                restore(&done.target, original);
            }
            created.discard();
            return Err(anyhow!("write {}: {err}", file.target.display()));
        }
        if file.announce {
            println!("wrote {}", file.target.display());
        }
    }
    Ok(())
}

fn read_original(target: &Path) -> Option<Original> {
    let bytes = fs::read(target).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(target).ok()?.permissions().mode();
        Some(Original { bytes, mode })
    }
    #[cfg(not(unix))]
    {
        Some(Original { bytes })
    }
}

fn restore(target: &Path, original: &Option<Original>) {
    match original {
        Some(original) => {
            drop(fs::write(target, &original.bytes));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                drop(fs::set_permissions(
                    target,
                    fs::Permissions::from_mode(original.mode),
                ));
            }
        }
        None => drop(fs::remove_file(target)),
    }
}

/// The `rustc` pin that stands in for an absent `rust-version`: the lock
/// already in `dir`, else the template `init` writes.
fn lock_rustc(dir: &Path) -> Result<String> {
    let there = fs::read_to_string(dir.join("rust-tops.lock")).ok();
    there
        .as_deref()
        .and_then(init_meta::lock_rustc)
        .or_else(|| init_meta::lock_rustc(profiles::LOCK_TEMPLATE))
        .ok_or_else(|| anyhow!("rust-tops.lock has no [tools] rustc"))
}

/// One line for each value `init` chose without the crate saying it.
fn print_init_notes(plan: &init_meta::Plan, yaml: &str) {
    for note in &plan.notes {
        println!("{note}");
    }
    let policy = facts::parse_yaml(yaml)
        .ok()
        .and_then(|doc| {
            doc.pointer("/crate/unsafe_policy")?
                .as_str()
                .map(str::to_string)
        })
        .unwrap_or_default();
    if let Some(note) = init_meta::unsafe_note(&plan.settings, &policy) {
        println!("{note}");
    }
    if !plan.write_toolchain {
        println!("note: rust-toolchain.toml not written; the crate or a directory above it, up to the workspace, git or filesystem root, already pins a toolchain");
    }
}

/// The last path component of `dir`, which need not exist yet.
fn dir_name(dir: &Path) -> Option<String> {
    let full = dir
        .canonicalize()
        .or_else(|_| std::path::absolute(dir))
        .ok()?;
    full.file_name().map(|s| s.to_string_lossy().into_owned())
}

/// What is at a name in a [`Parent`], without following a link there.
#[cfg(test)]
enum Entry {
    Absent,
    Symlink,
    Other,
}

fn refused(path: &Path, dir: &Path) -> anyhow::Error {
    anyhow!(
        "refusing to write {}: {} is a symlink or not a directory, and init does not follow one",
        path.display(),
        dir.display()
    )
}

/// The directory a [`write_file`] writes into, held open on Unix.
#[cfg(unix)]
struct Parent(std::os::fd::OwnedFd);

#[cfg(unix)]
impl Parent {
    /// Opens `root`, then each directory between it and `rel`'s file.
    ///
    /// The directories are made and recorded by [`ensure_dirs`] first; here
    /// `root` is opened by path, so a link at `root` itself is followed.
    /// Below it nothing is looked up by path again: each directory is opened
    /// with `O_NOFOLLOW` relative to the one above, and the file is made
    /// relative to the last. A link at any of those names, there before the
    /// walk or swapped in during it, fails the open and the write is
    /// refused. So does a name that is gone again by the time it is opened.
    fn open(root: &Path, rel: &Path, path: &Path) -> Result<Self> {
        use rustix::fs::{openat, Mode, OFlags, CWD};
        use rustix::io::Errno;
        // `union`, not `|`: on disjoint bits a mutated `^` is the same set,
        // a mutant no test can catch.
        let flags = OFlags::RDONLY
            .union(OFlags::DIRECTORY)
            .union(OFlags::CLOEXEC);
        let mut fd = openat(CWD, root, flags, Mode::empty())
            .with_context(|| format!("open {}", root.display()))?;
        let mut dir = root.to_path_buf();
        for part in rel.parent().map(Path::components).into_iter().flatten() {
            let name = part.as_os_str();
            dir.push(name);
            fd = match openat(&fd, name, flags.union(OFlags::NOFOLLOW), Mode::empty()) {
                Ok(next) => next,
                Err(Errno::LOOP | Errno::NOTDIR | Errno::NOENT) => return Err(refused(path, &dir)),
                Err(err) => return Err(err).with_context(|| format!("open {}", dir.display())),
            };
        }
        Ok(Self(fd))
    }

    #[cfg(test)]
    fn entry(&self, name: &std::ffi::OsStr) -> Entry {
        use rustix::fs::{statat, AtFlags, FileType};
        match statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink => {
                Entry::Symlink
            }
            Ok(_) => Entry::Other,
            Err(_) => Entry::Absent,
        }
    }

    fn create_new(&self, name: &std::ffi::OsStr) -> std::io::Result<fs::File> {
        use rustix::fs::{openat, Mode, OFlags};
        let flags = OFlags::WRONLY
            .union(OFlags::CREATE)
            .union(OFlags::EXCL)
            .union(OFlags::NOFOLLOW)
            .union(OFlags::CLOEXEC);
        let fd = openat(&self.0, name, flags, Mode::from_raw_mode(0o666))?;
        Ok(fs::File::from(fd))
    }
}

/// The YAML block for [`steps::init_exemptions`], which is empty.
fn exemption_block() -> String {
    let entries = steps::init_exemptions();
    if entries.is_empty() {
        return "exemptions: []\n".to_string();
    }
    let mut block = String::from("exemptions:\n");
    for entry in entries {
        block.push_str(&format!(
            "  - {{ layer: {}, expires: \"{}\" }}\n",
            entry.layer, entry.expires
        ));
    }
    block
}

fn is_inside_block(line: &str) -> bool {
    line.trim().is_empty() || line.starts_with([' ', '\t', '-'])
}

fn is_exemptions_key(line: &str) -> bool {
    line.split('#').next().map(str::trim_end) == Some("exemptions:")
}

/// Replace the `exemptions:` block with `block`, in place when the key is
/// there, else appended at the end.
fn splice_block(yaml: &str, block: &str) -> (String, bool) {
    let mut out = String::new();
    let mut skipping = false;
    let mut placed = false;
    for line in yaml.lines() {
        if skipping && is_inside_block(line) {
            continue;
        }
        skipping = is_exemptions_key(line);
        if skipping {
            out.push_str(block);
            placed = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    (out, placed)
}

/// The profile YAML with its `exemptions:` block replaced by
/// [`steps::init_exemptions`], which is empty. An exemption is a dated choice
/// the adopter makes, never one `init` makes for them.
pub(crate) fn with_init_exemptions(yaml: &str) -> String {
    let block = exemption_block();
    let (out, placed) = splice_block(yaml, &block);
    if placed {
        out
    } else {
        format!("{out}{block}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flags a test run of the write path needs: nothing forced but the
    /// staging itself.
    fn staging_args(dir: &Path) -> InitArgs {
        InitArgs {
            class: "library-core".to_string(),
            path: dir.to_path_buf(),
            name: None,
            force: true,
            skills: false,
            laws: false,
        }
    }
    /// The same flags with the skills tree on.
    fn staging_args_with_skills(dir: &Path) -> InitArgs {
        InitArgs {
            skills: true,
            ..staging_args(dir)
        }
    }
    /// The bits `path` carries, or 0 where there is none or no modes.
    #[cfg(unix)]
    fn unix_mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o777)
            .unwrap_or(0)
    }
    #[cfg(not(unix))]
    fn unix_mode(_path: &Path) -> u32 {
        0
    }
    #[cfg(unix)]
    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    }
    #[cfg(not(unix))]
    fn chmod(_path: &Path, _mode: u32) {}
    fn test_dir(tag: &str) -> crate::scratch::Scratch {
        crate::scratch::Scratch::temp(&format!("cargo-tops-{tag}")).expect("scratch")
    }
    /// The targets an init run writes: protocol files at the root and below
    /// it, one two directories down, the merge's manifest, and the skills
    /// tree when asked.
    fn init_like_targets() -> Vec<Target> {
        vec![
            Target::announced("rust-tops.yaml", "id: rust-tops\n".to_string()),
            Target::announced(".github/workflows/rust-tops.yml", "on: push\n".to_string()),
            Target::announced(".config/tops/rules.txt", "rules\n".to_string()),
            Target::announced("scripts/ci/note.txt", "note\n".to_string()),
            Target::quiet("Cargo.toml", "[package]\nname = \"x\"\n".to_string()),
        ]
    }
    /// The same targets with the skills tree, which `init --skills` stages too.
    fn init_like_targets_with_skills() -> Vec<Target> {
        let mut targets = init_like_targets();
        targets.extend(
            skills::plan()
                .into_iter()
                .map(|(rel, contents)| Target::announced(&rel, contents)),
        );
        targets
    }
    /// A rename that fails at the first, a middle or the last target puts
    /// every file, every directory and every mode back, with and without the
    /// skills tree, and a user's file at a temp name is never touched.
    /// Fails a rename at the first, a middle and the last target, and the
    /// last two cases let the rename land before the error; every file, every
    /// directory and every mode must come back.
    fn faults_leave_the_tree_alone(
        dir: &Path,
        targets: &[Target],
        args: &InitArgs,
        before: &Snapshot,
    ) {
        let last = targets.len();
        let faults = [
            (1, false),
            (last / 2, false),
            (last, false),
            (last / 2, true),
            (last, true),
        ];
        for (fault_at, lands_first) in faults {
            let mut calls = 0;
            let error = write_all_or_nothing_with(dir, targets, args, |from, to| {
                calls += 1;
                if calls != fault_at {
                    return fs::rename(from, to);
                }
                if lands_first {
                    fs::rename(from, to)?;
                }
                Err(std::io::Error::from(std::io::ErrorKind::Other))
            })
            .expect_err("a rename fails");
            assert!(
                format!("{error}").contains("write "),
                "the error names the path: {error}"
            );
            assert_eq!(
                snapshot_tree(dir),
                *before,
                "fault {fault_at} of {last}, landed {lands_first}: files, dirs and modes are back"
            );
        }
    }

    #[test]
    fn a_failed_rename_at_any_position_leaves_the_tree_as_it_was() {
        let dir = test_dir("atomic-seam");
        fs::create_dir_all(dir.join(".config/tops")).expect("pre-existing dirs");
        fs::create_dir_all(dir.join(".github")).expect("github");
        fs::create_dir_all(dir.join("docs")).expect("docs");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"old\"\n").expect("manifest");
        chmod(&dir.join("Cargo.toml"), 0o600);
        let user_temp = dir.join(temp_name(Path::new("rust-tops.yaml"), 0));
        fs::write(&user_temp, "user bytes").expect("user temp");
        let before = snapshot_tree(&dir);
        for (targets, args) in [
            (init_like_targets(), staging_args(&dir)),
            (
                init_like_targets_with_skills(),
                staging_args_with_skills(&dir),
            ),
        ] {
            faults_leave_the_tree_alone(&dir, &targets, &args, &before);
        }
        drop(fs::remove_dir_all(&dir));
    }
    /// A name that is gone again when the run looks at it is tried again,
    /// and the directory that finally lands is recorded as this run's.
    #[test]
    fn a_directory_that_vanishes_while_it_is_made_is_tried_again() {
        let dir = test_dir("atomic-vanish");
        let mut created = Created::default();
        let calls = std::cell::Cell::new(0_u32);
        let target = dir.join("deep/one/x");
        ensure_dirs_with(&dir, Path::new("deep/one"), &target, &mut created, |at| {
            calls.set(calls.get() + 1);
            match calls.get() {
                1 => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
                _ => fs::create_dir(at),
            }
        })
        .expect("the vanished attempt is tried again");
        assert!(dir.join("deep/one").is_dir());
        assert!(
            created.dirs.iter().any(|at| at.ends_with("one")),
            "the directory this run made is recorded: {:?}",
            created.dirs
        );
        drop(fs::remove_dir_all(&dir));
    }

    /// A read-only target file is refused at the stage: nothing lands.
    #[test]
    fn a_read_only_target_file_is_refused_and_nothing_lands() {
        let dir = test_dir("atomic-rofile");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"old\"\n").expect("manifest");
        chmod(&dir.join("Cargo.toml"), 0o444);
        let before = snapshot_tree(&dir);
        let error = write_all_or_nothing(&dir, &init_like_targets(), &staging_args(&dir))
            .expect_err("a read-only manifest fails the write");
        assert!(format!("{error}").contains("is read-only"), "{error}");
        assert_eq!(snapshot_tree(&dir), before);
        chmod(&dir.join("Cargo.toml"), 0o644);
        drop(fs::remove_dir_all(&dir));
    }

    /// A directory at a target is refused in staging: nothing is written and
    /// nothing this run would have made is left behind.
    #[test]
    fn a_directory_at_a_target_is_refused_before_any_write() {
        let dir = test_dir("atomic-targetdir");
        fs::create_dir(dir.join("rust-tops.yaml")).expect("target dir");
        let before = snapshot_tree(&dir);
        let error = write_all_or_nothing(&dir, &init_like_targets(), &staging_args(&dir))
            .expect_err("a directory at a target fails the write");
        assert!(format!("{error}").contains("is a directory"), "{error}");
        assert_eq!(snapshot_tree(&dir), before);
        drop(fs::remove_dir_all(&dir));
    }
    /// A read-only skills root stops the run before any of it lands.
    #[test]
    fn a_read_only_skills_root_fails_the_whole_write() {
        for root in [".claude", "docs"] {
            let dir = test_dir(&format!("atomic-ro-{}", root.trim_start_matches('.')));
            fs::create_dir(dir.join(root)).expect("root");
            chmod(&dir.join(root), 0o555);
            let before = snapshot_tree(&dir);
            let error = write_all_or_nothing(
                &dir,
                &init_like_targets_with_skills(),
                &staging_args_with_skills(&dir),
            )
            .expect_err("a read-only root fails the write");
            let text = format!("{error}");
            assert!(text.contains(root), "{text}");
            assert!(
                text.contains("Permission denied"),
                "the refusal names the cause: {text}"
            );
            assert_eq!(
                snapshot_tree(&dir),
                before,
                "{root}: nothing landed, nothing stayed"
            );
            chmod(&dir.join(root), 0o755);
            drop(fs::remove_dir_all(&dir));
        }
    }
    /// A replaced file keeps its permission bits, a new file is not
    /// executable, and a user's file at a temp name survives the write.
    #[test]
    fn a_replace_keeps_its_mode_and_a_new_file_is_plain() {
        let dir = test_dir("atomic-modes");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"old\"\n").expect("manifest");
        chmod(&dir.join("Cargo.toml"), 0o600);
        let user_temp = dir.join(temp_name(Path::new("rust-tops.yaml"), 0));
        fs::write(&user_temp, "user bytes").expect("user temp");
        write_all_or_nothing(&dir, &init_like_targets(), &staging_args(&dir)).expect("write");
        assert_eq!(
            fs::read_to_string(dir.join("Cargo.toml")).expect("read"),
            "[package]\nname = \"x\"\n"
        );
        assert_eq!(unix_mode(&dir.join("Cargo.toml")), 0o600, "the mode stays");
        assert_eq!(
            unix_mode(&dir.join("rust-tops.yaml")) & 0o111,
            0,
            "a plain file the run creates is not executable"
        );
        assert_eq!(
            fs::read_to_string(&user_temp).expect("read"),
            "user bytes",
            "a user's file at a temp name is left alone"
        );
        drop(fs::remove_dir_all(&dir));
    }
    /// A tree's files and directories, each with its bytes (none for a
    /// directory) and its mode.
    type Snapshot = Vec<(String, Vec<u8>, u32)>;

    /// Every file's bytes and mode, and every directory's name and mode,
    /// under `root`, sorted.
    fn snapshot_tree(root: &Path) -> Snapshot {
        fn walk(root: &Path, at: &Path, out: &mut Snapshot) {
            let Ok(entries) = fs::read_dir(at) else {
                return;
            };
            for entry in entries {
                let entry = entry.expect("entry");
                let path = entry.path();
                let rel = path
                    .strip_prefix(root)
                    .expect("under root")
                    .display()
                    .to_string();
                match path.is_dir() {
                    true => {
                        out.push((format!("{rel}/"), Vec::new(), unix_mode(&path)));
                        walk(root, &path, out);
                    }
                    false => out.push((rel, fs::read(&path).expect("read"), unix_mode(&path))),
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    /// Every file in `profiles/`.
    const PROFILE_CLASSES: [&str; 8] = [
        "library-core",
        "parser-codec",
        "no-std-embedded",
        "unsafe-kernel",
        "binary-cli",
        "library-util",
        "ffi-bridge",
        "workspace-root",
    ];

    fn init_yaml(class: &str) -> String {
        with_init_exemptions(&profiles::profile_yaml(class, "x").expect("profile merges"))
    }

    #[test]
    fn init_turns_acceptance_and_laws_off_and_keeps_kani_at_tier_4() {
        for class in PROFILE_CLASSES {
            let yaml = init_yaml(class);
            let doc = facts::parse_yaml(&yaml).expect("init yaml parses");
            let layer = |id: &str| {
                #[expect(
                    clippy::indexing_slicing,
                    reason = "already in this crate when the strict table was turned on"
                )]
                doc["layers"]
                    .as_array()
                    .and_then(|layers| layers.iter().find(|l| l["id"] == id))
                    .cloned()
                    .unwrap_or_else(|| panic!("{class}: no {id} layer"))
            };
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let tops_idx_1593_24 = layer("acceptance")["enabled"].clone();
            assert_eq!(tops_idx_1593_24, false, "{class}");
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let tops_idx_1598_24 = layer("formal-kani")["tier"].clone();
            assert_eq!(tops_idx_1598_24, 4, "{class}");
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let tops_idx_1603_24 = layer("laws")["enabled"].clone();
            assert_eq!(tops_idx_1603_24, false, "{class}");
        }
    }

    #[test]
    fn init_yaml_has_no_exemption_for_every_class() {
        for class in PROFILE_CLASSES {
            let yaml = init_yaml(class);
            let doc = facts::parse_yaml(&yaml).expect("init yaml parses");
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let tops_idx_1641_24 = doc["exemptions"].clone();
            assert_eq!(tops_idx_1641_24, serde_json::json!([]), "{class}");
            assert!(!yaml.contains("generated protobuf"), "{class}");
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let tops_idx_1647_21 = doc["layers"].clone();
            assert!(tops_idx_1647_21.as_array().is_some_and(|l| !l.is_empty()));
        }
    }

    #[test]
    fn the_exemptions_block_is_replaced_in_place() {
        let yaml = "a: 1\nexemptions:\n  - layer: crap\n    expires: \"2027-01-01\"\nb: 2\n";
        assert_eq!(with_init_exemptions(yaml), "a: 1\nexemptions: []\nb: 2\n");
        assert_eq!(with_init_exemptions("a: 1\n"), "a: 1\nexemptions: []\n");
    }

    /// The directories are held open, so a directory swapped for a link
    /// after the walk is not where the file goes: it lands in the real
    /// directory, wherever that now is, and nothing goes behind the link.
    #[cfg(unix)]
    #[test]
    fn a_directory_swapped_for_a_link_after_the_walk_is_not_followed() {
        let root = crate::scratch::Scratch::temp("cargo-tops-parent-swap").expect("scratch");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let outside = root.join("outside");
        fs::create_dir_all(outside.join("workflows")).expect("mkdir outside");
        fs::create_dir_all(repo.join(".github/workflows")).expect("mkdir repo");
        let rel = Path::new(".github/workflows/rust-tops.yml");
        let parent = Parent::open(&repo, rel, &repo.join(rel)).expect("walk");
        fs::rename(repo.join(".github"), repo.join("github-aside")).expect("move aside");
        std::os::unix::fs::symlink(&outside, repo.join(".github")).expect("link");
        let name = std::ffi::OsStr::new("rust-tops.yml");
        assert!(matches!(parent.entry(name), Entry::Absent));
        drop(parent.create_new(name).expect("create"));
        assert!(repo.join("github-aside/workflows/rust-tops.yml").is_file());
        assert_eq!(
            fs::read_dir(outside.join("workflows"))
                .expect("read outside")
                .count(),
            0
        );
        // A walk that starts now meets the link and refuses it.
        let err = Parent::open(&repo, rel, &repo.join(rel))
            .err()
            .expect("refused");
        assert!(
            err.to_string()
                .contains("is a symlink or not a directory, and init does not follow one"),
            "{err}"
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    /// `create_new` makes a file and nothing else. A name taken by a file,
    /// a link or a dangling link fails it, and what a link points at is left
    /// as it was.
    #[cfg(unix)]
    fn taken_names_fail(
        dir: &Path,
        outside: &Path,
        create: impl Fn(&std::ffi::OsStr) -> std::io::Result<fs::File>,
    ) {
        fs::write(dir.join("file.md"), "old\n").expect("write file");
        std::os::unix::fs::symlink(outside, dir.join("link.md")).expect("link");
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("dangling.md")).expect("link");
        for name in ["file.md", "link.md", "dangling.md"] {
            assert!(create(std::ffi::OsStr::new(name)).is_err(), "{name}");
        }
        assert_eq!(
            fs::read_to_string(dir.join("file.md")).expect("read"),
            "old\n"
        );
        assert_eq!(fs::read_to_string(outside).expect("read"), "keep\n");
        assert!(!dir.join("gone").exists());
        drop(create(std::ffi::OsStr::new("new.md")).expect("create"));
        assert!(dir.join("new.md").is_file());
    }

    /// `write_file` removes an old file before `create_new`, so only a name
    /// taken in between reaches it.
    #[cfg(unix)]
    #[test]
    fn create_new_refuses_a_name_that_is_taken() {
        let root = crate::scratch::Scratch::temp("cargo-tops-create-new").expect("scratch");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        let outside = root.join("outside.md");
        fs::write(&outside, "keep\n").expect("write outside");
        let rel = Path::new("docs/a.md");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let dir = repo.join("docs");
        fs::create_dir_all(&dir).expect("mkdir docs");
        let parent = Parent::open(&repo, rel, &repo.join(rel)).expect("walk");
        taken_names_fail(&dir, &outside, |name| parent.create_new(name));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    /// A link or a regular file where a directory should be is refused by
    /// the held walk, and nothing is made behind it.
    #[cfg(unix)]
    #[test]
    fn a_link_or_a_file_where_a_directory_should_be_is_refused() {
        let root = crate::scratch::Scratch::temp("cargo-tops-walk-refuse").expect("scratch");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let outside = root.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::create_dir_all(&repo).expect("mkdir repo");
        std::os::unix::fs::symlink(&outside, repo.join("linked")).expect("link");
        fs::write(repo.join("file"), "keep\n").expect("write file");
        for (at, dir) in [("linked/sub/a.md", "linked"), ("file/sub/a.md", "file")] {
            let (rel, path) = (Path::new(at), repo.join(at));
            let want = format!(
                "refusing to write {}: {} is a symlink or not a directory, and init does not follow one",
                path.display(),
                repo.join(dir).display()
            );
            let held = Parent::open(&repo, rel, &path)
                .err()
                .expect("held walk refused");
            assert_eq!(held.to_string(), want);
        }
        assert_eq!(fs::read_dir(&outside).expect("read outside").count(), 0);
        assert_eq!(
            fs::read_to_string(repo.join("file")).expect("read"),
            "keep\n"
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    /// The held walk reads what is at a name without following a link: it
    /// tells an absent name, a file and a link apart.
    #[cfg(unix)]
    #[test]
    fn the_held_walk_reads_what_is_at_a_name() {
        let root = crate::scratch::Scratch::temp("cargo-tops-parent-walk").expect("scratch");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("a/b")).expect("mkdir repo");
        let rel = Path::new("a/b/f.md");
        let parent = Parent::open(&repo, rel, &repo.join(rel)).expect("walk");
        let again = Parent::open(&repo, rel, &repo.join(rel)).expect("walk real dirs again");
        let name = std::ffi::OsStr::new("f.md");
        assert!(matches!(parent.entry(name), Entry::Absent));
        drop(parent.create_new(name).expect("create"));
        assert!(matches!(again.entry(name), Entry::Other));
        fs::remove_file(repo.join(rel)).expect("remove");
        assert!(!repo.join(rel).exists());
        assert!(matches!(parent.entry(name), Entry::Absent));
        std::os::unix::fs::symlink(root.join("gone"), repo.join("a/b/l.md")).expect("link");
        assert!(matches!(
            parent.entry(std::ffi::OsStr::new("l.md")),
            Entry::Symlink
        ));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }
}
