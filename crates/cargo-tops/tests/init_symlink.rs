//! `init` never writes through a symlink. A link at a destination, dangling
//! or not, or at a directory between `--path` and the destination, fails
//! `init` with or without `--force`, and what it points at is left as it
//! was. `--path` itself may be a link. A regular file is still skipped, or
//! rewritten with `--force`. A link that appears at a directory while
//! `init` runs is refused too, not followed.
#![cfg(unix)]
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

fn scratch(label: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("init-symlink-{label}"));
    #[expect(
        clippy::let_underscore_must_use,
        reason = "already in this crate when the strict table was turned on"
    )]
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("repo")).expect("create repo");
    root
}

/// `cargo-tops init` into `repo`. Returns success and stdout plus stderr.
fn init(repo: &Path, extra: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "linked",
            "--path",
        ])
        .arg(repo)
        .args(extra)
        .output()
        .expect("spawn cargo-tops init");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

/// `AGENTS.md` as a plain `init` writes it, links pinned: the golden.
fn written_agents() -> String {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/init/shared/AGENTS.md");
    fs::read_to_string(golden).expect("golden AGENTS.md")
}

#[test]
fn a_symlinked_destination_fails_init_with_or_without_force() {
    let root = scratch("linked");
    let repo = root.join("repo");
    let outside = root.join("outside.md");
    fs::write(&outside, "keep\n").expect("write outside");
    symlink(&outside, repo.join("AGENTS.md")).expect("symlink");

    for extra in [&[][..], &["--force"]] {
        let (ok, text) = init(&repo, extra);
        assert!(!ok, "{extra:?}: {text}");
        assert!(
            text.contains(&format!(
                "refusing to write {}: it is a symlink, and init does not follow one",
                repo.join("AGENTS.md").display()
            )),
            "{extra:?}: {text}"
        );
        assert_eq!(fs::read_to_string(&outside).expect("outside"), "keep\n");
        let meta = fs::symlink_metadata(repo.join("AGENTS.md")).expect("stat");
        assert!(
            meta.file_type().is_symlink(),
            "{extra:?}: the link was replaced"
        );
    }
}

#[test]
fn a_dangling_symlink_is_not_followed_to_create_its_target() {
    let root = scratch("dangling");
    let repo = root.join("repo");
    let target = root.join("made-by-init.toml");
    symlink(&target, repo.join("clippy.toml")).expect("symlink");

    let (ok, text) = init(&repo, &[]);
    assert!(!ok, "{text}");
    assert!(text.contains("clippy.toml: it is a symlink"), "{text}");
    assert!(!target.exists(), "init wrote through a dangling link");
}

#[test]
fn a_symlinked_skill_copy_fails_init_skills() {
    let root = scratch("skill");
    let repo = root.join("repo");
    let outside = root.join("SKILL.md");
    fs::write(&outside, "keep\n").expect("write outside");
    let skill = repo.join(".claude/skills/rust-tops-gate");
    fs::create_dir_all(&skill).expect("mkdir");
    symlink(&outside, skill.join("SKILL.md")).expect("symlink");

    let (ok, text) = init(&repo, &["--skills", "--force"]);
    assert!(!ok, "{text}");
    assert!(
        text.contains(".claude/skills/rust-tops-gate/SKILL.md: it is a symlink"),
        "{text}"
    );
    assert_eq!(fs::read_to_string(&outside).expect("outside"), "keep\n");
}

#[test]
fn a_regular_file_is_skipped_or_rewritten_with_force() {
    let root = scratch("regular");
    let repo = root.join("repo");
    fs::write(repo.join("AGENTS.md"), "mine\n").expect("write");

    let (ok, text) = init(&repo, &[]);
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!(
            "skip existing {}",
            repo.join("AGENTS.md").display()
        )),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(repo.join("AGENTS.md")).expect("read"),
        "mine\n"
    );

    let (ok, text) = init(&repo, &["--force", "--laws"]);
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!("wrote {}", repo.join("AGENTS.md").display())),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(repo.join("AGENTS.md")).expect("read"),
        written_agents()
    );
    // `--laws` turns the layer on in the instance and adds no file.
    let yaml = fs::read_to_string(repo.join("rust-tops.yaml")).expect("read");
    let doc: serde_json::Value = serde_saphyr::from_str(&yaml).expect("yaml");
    let laws = doc
        .pointer("/layers")
        .and_then(serde_json::Value::as_array)
        .and_then(|layers| {
            layers
                .iter()
                .find(|layer| layer.pointer("/id") == Some(&"laws".into()))
        })
        .expect("a laws layer");
    assert_eq!(laws.pointer("/enabled"), Some(&true.into()), "{text}");
    assert!(!repo.join("scripts").exists(), "{text}");
}

#[test]
fn a_symlinked_directory_below_the_root_fails_init_with_or_without_force() {
    let root = scratch("linked-dir");
    let repo = root.join("repo");
    // `.github` points outside, at a directory that does not hold a
    // workflow yet; `.claude` points at an empty directory.
    let github = root.join("outside-github");
    let claude = root.join("outside-claude");
    fs::create_dir_all(&github).expect("mkdir");
    fs::create_dir_all(&claude).expect("mkdir");
    symlink(&github, repo.join(".github")).expect("symlink");

    for extra in [&[][..], &["--force"]] {
        let (ok, text) = init(&repo, extra);
        assert!(!ok, "{extra:?}: {text}");
        assert!(
            text.contains(&format!(
                "refusing to write {}: {} is a symlink or not a directory, and init does not follow one",
                repo.join(".github/workflows/rust-tops.yml").display(),
                repo.join(".github").display()
            )),
            "{extra:?}: {text}"
        );
        assert_eq!(
            fs::read_dir(&github).expect("read outside").count(),
            0,
            "{extra:?}: init wrote through the .github link"
        );
    }

    fs::remove_file(repo.join(".github")).expect("unlink .github");
    symlink(&claude, repo.join(".claude")).expect("symlink");
    let (ok, text) = init(&repo, &["--skills", "--force"]);
    assert!(!ok, "{text}");
    assert!(
        text.contains(&format!(
            "{} is a symlink or not a directory, and init does not follow one",
            repo.join(".claude").display()
        )),
        "{text}"
    );
    assert_eq!(
        fs::read_dir(&claude).expect("read outside").count(),
        0,
        "init wrote through the .claude link"
    );
}

#[test]
fn a_regular_file_where_init_needs_a_directory_fails_init_with_or_without_force() {
    let root = scratch("file-dir");
    let repo = root.join("repo");
    fs::write(repo.join(".github"), "keep\n").expect("write .github");
    let want = format!(
        "{} is a symlink or not a directory, and init does not follow one",
        repo.join(".github").display()
    );
    for extra in [&[][..], &["--force"][..]] {
        let (ok, text) = init(&repo, extra);
        assert!(!ok, "{text}");
        assert!(text.contains(&want), "{text}");
    }
    assert_eq!(
        fs::read_to_string(repo.join(".github")).expect("read"),
        "keep\n"
    );
}

#[test]
fn a_root_that_is_a_link_is_written_through_as_the_path_named() {
    let root = scratch("linked-root");
    let real = root.join("repo");
    let link = root.join("link");
    symlink(&real, &link).expect("symlink");

    let (ok, text) = init(&link, &[]);
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!("wrote {}", link.join("AGENTS.md").display())),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(real.join("AGENTS.md")).expect("read"),
        written_agents()
    );
}

/// Makes a link at `at` to `to` and removes it, over and over, until `stop`.
/// It never removes a real directory, so once one is made at `at` the link
/// cannot come back.
fn flicker(at: PathBuf, to: PathBuf, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "already in this crate when the strict table was turned on"
            )]
            let _ = symlink(&to, &at);
            #[expect(
                clippy::let_underscore_must_use,
                reason = "already in this crate when the strict table was turned on"
            )]
            let _ = fs::remove_file(&at);
        }
    })
}

#[test]
fn a_directory_link_that_appears_while_init_runs_is_never_followed() {
    let root = scratch("flicker");
    let outside = root.join("outside-github");
    fs::create_dir_all(&outside).expect("mkdir");
    for round in 0..40 {
        let repo = root.join(format!("repo-{round}"));
        fs::create_dir_all(&repo).expect("create repo");
        let stop = Arc::new(AtomicBool::new(false));
        let links = flicker(repo.join(".github"), outside.clone(), Arc::clone(&stop));
        let (ok, text) = init(&repo, &[]);
        stop.store(true, Ordering::Relaxed);
        links.join().expect("flicker thread");
        assert!(
            ok || text.contains("is a symlink or not a directory, and init does not follow one"),
            "round {round}: {text}"
        );
        assert_eq!(
            fs::read_dir(&outside).expect("read outside").count(),
            0,
            "round {round}: init wrote through a link that appeared while it ran: {text}"
        );
    }
}
