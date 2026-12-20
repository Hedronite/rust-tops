//! Portable agent skills written by `cargo tops init --skills`.
//!
//! `.agents/skills/<name>/` is the canonical tree. `.claude/skills/<name>/`,
//! `.cursor/skills/<name>/`, and `.grok/skills/<name>/` are the same bytes,
//! written as ordinary files.
//! A symlink is not enough: Windows and some packaging drop it. The drift
//! test compares every copy. `CLAUDE.md` is one line that imports `AGENTS.md`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;

/// Skill roots `init --skills` fills with the same files.
const SKILL_ROOTS: &[&str] = &[
    ".agents/skills",
    ".claude/skills",
    ".cursor/skills",
    ".grok/skills",
];

pub(crate) const CLAUDE_MD: &str = include_str!("../templates/CLAUDE.md");
pub(crate) const REVIEW_MD: &str = include_str!("../templates/docs/REVIEW.md");

struct Skill {
    name: &'static str,
    skill_md: &'static str,
    script: &'static str,
    /// Extra files the script reads beside itself: (file name, contents).
    data: &'static [(&'static str, &'static str)],
}

const SKILLS: &[Skill] = &[
    Skill {
        name: "rust-tops-adopt",
        skill_md: include_str!("../templates/skills/rust-tops-adopt/SKILL.md"),
        script: include_str!("../templates/skills/rust-tops-adopt/rust-tops-adopt.nu"),
        data: &[],
    },
    Skill {
        name: "rust-tops-gate",
        skill_md: include_str!("../templates/skills/rust-tops-gate/SKILL.md"),
        script: include_str!("../templates/skills/rust-tops-gate/rust-tops-gate.nu"),
        data: &[],
    },
    Skill {
        name: "rust-tops-review",
        skill_md: include_str!("../templates/skills/rust-tops-review/SKILL.md"),
        script: include_str!("../templates/skills/rust-tops-review/rust-tops-review.nu"),
        data: &[],
    },
    Skill {
        name: "rust-tops-style",
        skill_md: include_str!("../templates/skills/rust-tops-style/SKILL.md"),
        script: include_str!("../templates/skills/rust-tops-style/rust-tops-style.nu"),
        data: &[(
            "rules.toml",
            include_str!("../templates/skills/rust-tops-style/rules.toml"),
        )],
    },
    Skill {
        name: "rust-tops-port",
        skill_md: include_str!("../templates/skills/rust-tops-port/SKILL.md"),
        script: include_str!("../templates/skills/rust-tops-port/rust-tops-port.nu"),
        data: &[],
    },
];

/// One skill's files under `root`, in the order `init --skills` writes them.
fn push_skill(files: &mut Vec<(String, String)>, root: &str, skill: &Skill) {
    let script = format!("{}.nu", skill.name);
    let skill_dir = Path::new(root).join(skill.name);
    files.push((
        skill_dir.join("SKILL.md").display().to_string(),
        skill.skill_md.to_string(),
    ));
    files.push((
        skill_dir.join(&script).display().to_string(),
        skill.script.to_string(),
    ));
    for (name, body) in skill.data {
        files.push((
            skill_dir.join(name).display().to_string(),
            (*body).to_string(),
        ));
    }
}

/// Every skill's files under one root, in skill-table order, with their bytes.
fn root_plan(root: &str) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for skill in SKILLS {
        push_skill(&mut files, root, skill);
    }
    files
}

/// Every file `init --skills` writes, with its contents. Nothing is written
/// here: the run stages these with the protocol files and the manifest, so all
/// of it lands together or none of it does.
pub(crate) fn plan() -> Vec<(String, String)> {
    let mut files = Vec::new();
    for skill in SKILLS {
        for root in SKILL_ROOTS {
            push_skill(&mut files, root, skill);
        }
    }
    files.push(("CLAUDE.md".to_string(), CLAUDE_MD.to_string()));
    files.push(("docs/REVIEW.md".to_string(), REVIEW_MD.to_string()));
    files
}

/// The 11 managed skill files `cargo tops adopt` mounts under
/// `.agents/skills/`, with the same pinned protocol links `init --skills`
/// writes.
pub(crate) fn mount_plan() -> Vec<(String, String)> {
    root_plan(".agents/skills")
        .into_iter()
        .map(|(rel, contents)| (rel, crate::profiles::pinned_protocol_links(&contents)))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn mount_plan_is_the_eleven_agents_skill_files() {
        let plan = mount_plan();
        assert_eq!(plan.len(), 11);
        assert!(plan
            .iter()
            .all(|(rel, _)| rel.starts_with(".agents/skills/rust-tops-")));
        let mut names: Vec<&str> = plan.iter().map(|(rel, _)| rel.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 11);
        assert!(!plan
            .iter()
            .any(|(rel, _)| rel == "CLAUDE.md" || rel == "docs/REVIEW.md"));
    }

    #[test]
    fn init_plan_keeps_all_four_roots_and_the_shared_files() {
        let plan = plan();
        assert_eq!(plan.len(), 46);
        for root in SKILL_ROOTS {
            assert!(plan
                .iter()
                .any(|(rel, _)| rel.starts_with(&format!("{root}/rust-tops-"))));
        }
        assert!(plan.iter().any(|(rel, _)| rel == "CLAUDE.md"));
        assert!(plan.iter().any(|(rel, _)| rel == "docs/REVIEW.md"));
        let names: Vec<&str> = plan.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(
            names.first().copied(),
            Some(".agents/skills/rust-tops-adopt/SKILL.md")
        );
        assert_eq!(
            names.get(2).copied(),
            Some(".claude/skills/rust-tops-adopt/SKILL.md")
        );
    }

    #[test]
    fn claude_md_imports_agents_md() {
        assert_eq!(CLAUDE_MD, "@AGENTS.md\n");
    }

    #[test]
    fn review_doc_matches_the_workspace_copy() {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("docs/REVIEW.md");
        if !source.is_file() {
            eprintln!(
                "review drift check skipped; {} is outside the package",
                source.display()
            );
            return;
        }
        let body = std::fs::read_to_string(&source).expect("read docs/REVIEW.md");
        assert_eq!(REVIEW_MD, body);
    }
}
