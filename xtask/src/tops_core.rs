//! Offline verification of vendored `tops-core/`, `tops-core.lock`, and the
//! five synced `<!-- tops-core:begin <id> -->` blocks inside `PROTOCOL.md`.
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const LOCK_FILE: &str = "tops-core.lock";
const VENDOR_DIR: &str = "tops-core";
const MANIFEST_FILE: &str = "manifest.sha256";
const CORE_MD: &str = "CORE.md";
const PROTOCOL_MD: &str = "PROTOCOL.md";
const EXPECTED_MARKERS: [&str; 5] = [
    "verdicts",
    "enforcement",
    "exemptions",
    "report",
    "exit-codes",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    version: String,
    tag: String,
    commit: String,
    manifest_sha256: String,
}

/// Verify `tops-core.lock`, `tops-core/manifest.sha256`, every listed file,
/// and all five named marker blocks in `PROTOCOL.md` against `tops-core/CORE.md`.
pub(crate) fn verify(root: &Path) -> Result<Vec<String>> {
    let lock_path = root.join(LOCK_FILE);
    let vendor_dir = root.join(VENDOR_DIR);
    if !lock_path.exists() && !vendor_dir.exists() {
        return Ok(Vec::new());
    }
    let mut problems = verify_manifest(&lock_path, &vendor_dir)?;
    problems.extend(verify_markers(root, &vendor_dir)?);
    Ok(problems)
}

fn hex_nibble(n: u8) -> char {
    if n < 10 {
        char::from(b'0' + n)
    } else {
        char::from(b'a' + (n - 10))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        out.push(hex_nibble(byte >> 4));
        out.push(hex_nibble(byte & 0x0f));
    }
    out
}

fn read_regular_no_crlf(path: &Path, label: &str) -> Result<Result<Vec<u8>, String>> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(Err(format!("{label}: missing")));
    };
    if meta.file_type().is_symlink() {
        return Ok(Err(format!("{label}: symlink rejected")));
    }
    if !meta.file_type().is_file() {
        return Ok(Err(format!("{label}: not a regular file")));
    }
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    if bytes.contains(&b'\r') {
        return Ok(Err(format!("{label}: contains CRLF")));
    }
    Ok(Ok(bytes))
}

fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn verify_manifest(lock_path: &Path, vendor_dir: &Path) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let lock_raw = match read_regular_no_crlf(lock_path, LOCK_FILE)? {
        Ok(bytes) => bytes,
        Err(msg) => return Ok(vec![msg]),
    };
    let lock_str = String::from_utf8(lock_raw).context("tops-core.lock is not UTF-8")?;
    let lock: Lock = toml::from_str(&lock_str).context("parse tops-core.lock")?;
    if lock.version.is_empty() || lock.tag.is_empty() || lock.commit.is_empty() {
        problems.push("tops-core.lock: version, tag, and commit must be non-empty".to_string());
    }
    let manifest_bytes =
        match read_regular_no_crlf(&vendor_dir.join(MANIFEST_FILE), "tops-core/manifest.sha256")? {
            Ok(bytes) => bytes,
            Err(msg) => {
                problems.push(msg);
                return Ok(problems);
            }
        };
    if sha256_hex(&manifest_bytes) != lock.manifest_sha256 {
        problems
            .push("tops-core/manifest.sha256: digest disagrees with tops-core.lock".to_string());
    }
    let manifest_text =
        String::from_utf8(manifest_bytes).context("tops-core/manifest.sha256 is not UTF-8")?;
    problems.extend(verify_manifest_entries(vendor_dir, &manifest_text)?);
    Ok(problems)
}

fn verify_manifest_entries(vendor_dir: &Path, manifest_text: &str) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let mut count = 0usize;
    for line in manifest_text.lines() {
        let Some((digest, rel)) = line.split_once("  ") else {
            problems.push(format!(
                "tops-core/manifest.sha256: malformed line {line:?}"
            ));
            continue;
        };
        if !safe_rel(rel) {
            problems.push(format!("tops-core/manifest.sha256: unsafe path {rel:?}"));
            continue;
        }
        count += 1;
        let path: PathBuf = vendor_dir.join(rel);
        let label = format!("tops-core/{rel}");
        match read_regular_no_crlf(&path, &label)? {
            Ok(bytes) if sha256_hex(&bytes) != digest => {
                problems.push(format!("{label}: sha256 mismatch"));
            }
            Ok(_) => {}
            Err(msg) => problems.push(msg),
        }
    }
    if count == 0 {
        problems.push("tops-core/manifest.sha256: empty manifest".to_string());
    }
    Ok(problems)
}

fn parse_marker(line: &str, prefix: &str) -> Option<String> {
    let id = line.strip_prefix(prefix)?.strip_suffix(" -->")?;
    let valid = !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    valid.then(|| id.to_string())
}

fn handle_marker_line(
    line: &str,
    where_: &str,
    blocks: &mut BTreeMap<String, String>,
    active: &mut Option<(String, String)>,
) -> Result<()> {
    let trimmed = line.trim();
    if (trimmed.contains("tops-core:begin") || trimmed.contains("tops-core:end")) && line != trimmed
    {
        bail!("{where_}: tops-core marker must start at column 0");
    }
    if let Some(id) = parse_marker(line, "<!-- tops-core:begin ") {
        if let Some((open, _)) = active.as_ref() {
            bail!("{where_}: nested tops-core marker {id} inside {open}");
        }
        if blocks.contains_key(&id) {
            bail!("{where_}: duplicate tops-core marker {id}");
        }
        *active = Some((id, String::new()));
        return Ok(());
    }
    if let Some(id) = parse_marker(line, "<!-- tops-core:end ") {
        let Some((open, body)) = active.take() else {
            bail!("{where_}: unmatched end marker {id}");
        };
        if open != id {
            bail!("{where_}: mismatched end marker {id} (expected {open})");
        }
        blocks.insert(open, body);
        return Ok(());
    }
    if let Some((_, body)) = active.as_mut() {
        body.push_str(line);
        body.push('\n');
    }
    Ok(())
}

fn extract_blocks(text: &str, label: &str) -> Result<BTreeMap<String, String>> {
    let mut blocks = BTreeMap::new();
    let mut active = None;
    for (idx, line) in text.lines().enumerate() {
        let where_ = format!("{label}:{}", idx + 1);
        handle_marker_line(line, &where_, &mut blocks, &mut active)?;
    }
    if let Some((open, _)) = active {
        bail!("{label}: unterminated tops-core marker {open}");
    }
    Ok(blocks)
}

fn read_text(path: &Path, label: &str) -> Result<Result<String, String>> {
    let bytes = match read_regular_no_crlf(path, label)? {
        Ok(b) => b,
        Err(msg) => return Ok(Err(msg)),
    };
    Ok(Ok(
        String::from_utf8(bytes).with_context(|| format!("{label} is not UTF-8"))?
    ))
}

fn verify_markers(root: &Path, vendor_dir: &Path) -> Result<Vec<String>> {
    let core_text = match read_text(&vendor_dir.join(CORE_MD), "tops-core/CORE.md")? {
        Ok(t) => t,
        Err(msg) => return Ok(vec![msg]),
    };
    let proto_text = match read_text(&root.join(PROTOCOL_MD), PROTOCOL_MD)? {
        Ok(t) => t,
        Err(msg) => return Ok(vec![msg]),
    };
    let core_blocks = extract_blocks(&core_text, "tops-core/CORE.md")?;
    let proto_blocks = extract_blocks(&proto_text, PROTOCOL_MD)?;
    let mut problems = Vec::new();
    for id in EXPECTED_MARKERS {
        match (core_blocks.get(id), proto_blocks.get(id)) {
            (None, _) => problems.push(format!("tops-core/CORE.md: missing marker {id}")),
            (_, None) => problems.push(format!("PROTOCOL.md: missing marker {id}")),
            (Some(want), Some(got)) if want != got => {
                problems.push(format!(
                    "PROTOCOL.md: marker block {id} differs from tops-core/CORE.md"
                ));
            }
            (Some(_), Some(_)) => {}
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-tc-{name}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn five_blocks(body: &str) -> String {
        let mut out = String::new();
        for id in EXPECTED_MARKERS {
            out.push_str(&format!(
                "<!-- tops-core:begin {id} -->\n{body} {id}\n<!-- tops-core:end {id} -->\n"
            ));
        }
        out
    }

    fn seed_valid(root: &Path) {
        let tc = root.join(VENDOR_DIR);
        fs::create_dir_all(&tc).expect("mkdir tc");
        let core = five_blocks("line");
        fs::write(tc.join(CORE_MD), &core).expect("write core");
        fs::write(root.join(PROTOCOL_MD), &core).expect("write proto");
        let manifest = format!("{}  CORE.md\n", sha256_hex(core.as_bytes()));
        fs::write(tc.join(MANIFEST_FILE), &manifest).expect("write manifest");
        let lock = format!(
            "version = \"1.0.0\"\ntag = \"v1.0.0\"\ncommit = \"abc\"\nmanifest_sha256 = \"{}\"\n",
            sha256_hex(manifest.as_bytes())
        );
        fs::write(root.join(LOCK_FILE), lock).expect("write lock");
    }

    #[test]
    fn committed_repo_root_verifies_cleanly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("root");
        let problems = verify(root).expect("verify");
        assert!(problems.is_empty(), "unexpected problems: {problems:?}");
    }

    #[test]
    fn absent_lock_and_vendor_is_skipped() {
        let dir = temp_dir("absent");
        assert!(verify(&dir).expect("verify").is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn manifest_and_lock_errors_are_reported() {
        let dir = temp_dir("manifest-errs");
        seed_valid(&dir);
        assert!(verify(&dir).expect("ok").is_empty());

        fs::write(
            dir.join(LOCK_FILE),
            "version = \"\"\ntag = \"v1\"\ncommit = \"a\"\nmanifest_sha256 = \"bad\"\n",
        )
        .expect("lock");
        let p = verify(&dir).expect("empty fields");
        assert!(p.iter().any(|m| m.contains("non-empty")));
        assert!(p.iter().any(|m| m.contains("disagrees")));

        for bad_lock in [
            "version = \"1\"\ntag = \"\"\ncommit = \"a\"\nmanifest_sha256 = \"bad\"\n",
            "version = \"1\"\ntag = \"v1\"\ncommit = \"\"\nmanifest_sha256 = \"bad\"\n",
        ] {
            fs::write(dir.join(LOCK_FILE), bad_lock).expect("bad lock");
            assert!(verify(&dir)
                .expect("bad")
                .iter()
                .any(|m| m.contains("non-empty")));
        }

        fs::write(dir.join(VENDOR_DIR).join(MANIFEST_FILE), "badline\n").expect("malformed");
        let p = verify(&dir).expect("malformed");
        assert!(p.iter().any(|m| m.contains("malformed")));
        assert!(p.iter().any(|m| m.contains("empty manifest")));

        fs::write(
            dir.join(VENDOR_DIR).join(MANIFEST_FILE),
            "00  ../escape\n00  /abs\n00  a\\b\n",
        )
        .expect("unsafe");
        let p = verify(&dir).expect("unsafe");
        assert_eq!(p.iter().filter(|m| m.contains("unsafe path")).count(), 3);

        fs::write(dir.join(VENDOR_DIR).join(MANIFEST_FILE), "0000  CORE.md\n").expect("mismatch");
        let p = verify(&dir).expect("mismatch");
        assert!(p.iter().any(|m| m.contains("sha256 mismatch")));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn manifest_file_kind_and_crlf_errors_are_reported() {
        let dir = temp_dir("file-errs");
        seed_valid(&dir);
        fs::write(dir.join(VENDOR_DIR).join(CORE_MD), "a\r\nb\n").expect("crlf");
        let p = verify(&dir).expect("crlf");
        assert!(p.iter().any(|m| m.contains("CRLF")));

        fs::remove_file(dir.join(VENDOR_DIR).join(MANIFEST_FILE)).expect("rm");
        assert!(verify(&dir)
            .expect("missing")
            .iter()
            .any(|m| m.contains("missing")));

        fs::create_dir(dir.join(VENDOR_DIR).join(MANIFEST_FILE)).expect("dir");
        assert!(verify(&dir)
            .expect("notfile")
            .iter()
            .any(|m| m.contains("not a regular file")));

        #[cfg(unix)]
        {
            fs::remove_dir(dir.join(VENDOR_DIR).join(MANIFEST_FILE)).expect("rmdir");
            std::os::unix::fs::symlink(
                dir.join(LOCK_FILE),
                dir.join(VENDOR_DIR).join(MANIFEST_FILE),
            )
            .expect("symlink");
            assert!(verify(&dir)
                .expect("sym")
                .iter()
                .any(|m| m.contains("symlink rejected")));
        }

        fs::remove_file(dir.join(LOCK_FILE)).expect("rm lock");
        assert!(verify(&dir)
            .expect("missing lock")
            .iter()
            .any(|m| m.contains("tops-core.lock: missing")));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn marker_drift_missing_and_syntax_errors_are_detected() {
        let dir = temp_dir("markers");
        seed_valid(&dir);
        let drifted = five_blocks("other");
        fs::write(dir.join(PROTOCOL_MD), drifted).expect("drift");
        let p = verify(&dir).expect("drift");
        assert!(p.iter().any(|m| m.contains("differs")));

        fs::write(dir.join(PROTOCOL_MD), "").expect("empty proto");
        let p = verify(&dir).expect("missing proto marker");
        assert!(p.iter().any(|m| m.contains("PROTOCOL.md: missing marker")));

        fs::write(dir.join(VENDOR_DIR).join(CORE_MD), "").expect("empty core");
        let p = verify(&dir).expect("missing core marker");
        assert!(p.iter().any(|m| m.contains("CORE.md: missing marker")));

        fs::remove_file(dir.join(PROTOCOL_MD)).expect("rm proto");
        assert!(verify(&dir)
            .expect("rm proto")
            .iter()
            .any(|m| m.contains("PROTOCOL.md: missing")));

        let bad_cases = [
            "  <!-- tops-core:begin verdicts -->\n",
            "<!-- tops-core:begin verdicts -->\n<!-- tops-core:begin enforcement -->\n",
            "<!-- tops-core:begin verdicts -->\n<!-- tops-core:end verdicts -->\n<!-- tops-core:begin verdicts -->\n<!-- tops-core:end verdicts -->\n",
            "<!-- tops-core:end verdicts -->\n",
            "<!-- tops-core:begin verdicts -->\n<!-- tops-core:end report -->\n",
            "<!-- tops-core:begin verdicts -->\n",
        ];
        for bad in bad_cases {
            assert!(extract_blocks(bad, "test").is_err(), "should fail: {bad:?}");
        }
        assert!(parse_marker("<!-- tops-core:begin Bad -->", "<!-- tops-core:begin ").is_none());
        assert!(parse_marker("<!-- tops-core:begin  -->", "<!-- tops-core:begin ").is_none());
        assert!(parse_marker("<!-- tops-core:begin ok -->", "<!-- tops-core:begin ").is_some());
        fs::remove_dir_all(&dir).ok();
    }
}
