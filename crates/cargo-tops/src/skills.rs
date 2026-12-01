//! Portable agent skills written by `cargo tops init --skills`.
//!
//! `.agents/skills/<name>/` is the canonical tree. `.claude/skills/<name>/`,
//! `.cursor/skills/<name>/`, and `.grok/skills/<name>/` are the same bytes,
//! written as ordinary files.
//! A symlink is not enough: Windows and some packaging drop it. The drift
//! test compares every copy. `CLAUDE.md` is one line that imports `AGENTS.md`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;

use anyhow::Result;

use crate::{write_file, Report};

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

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "already in this crate when the strict table was turned on"
)]
pub(crate) fn emit(dir: &Path, force: bool) -> Result<()> {
    for skill in SKILLS {
        write_skill(dir, skill, force)?;
    }
    write_file(dir, "CLAUDE.md", CLAUDE_MD, force, Report::Named)?;
    write_file(dir, "docs/REVIEW.md", REVIEW_MD, force, Report::Named)?;
    Ok(())
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "already in this crate when the strict table was turned on"
)]
fn write_skill(dir: &Path, skill: &Skill, force: bool) -> Result<()> {
    let script = format!("{}.nu", skill.name);
    for root in SKILL_ROOTS {
        let skill_dir = Path::new(root).join(skill.name);
        write_file(
            dir,
            skill_dir.join("SKILL.md"),
            skill.skill_md,
            force,
            Report::Named,
        )?;
        write_file(
            dir,
            skill_dir.join(&script),
            skill.script,
            force,
            Report::Named,
        )?;
        for (name, body) in skill.data {
            write_file(dir, skill_dir.join(name), body, force, Report::Named)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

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
