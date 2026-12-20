//! `cargo tops laws list [--class CLASS]` and `laws explain <H-NN|name>`.
//!
//! This reads only the embedded law metadata, profile required sets and verdict
//! table: no `rust-tops.yaml`, git repository, network or Lean tool is needed.

use std::process::ExitCode;

use anyhow::{anyhow, Result};

use crate::cli::{LawsArgs, LawsCommand};
use crate::laws::meta;
use crate::profile_data;

type Required = Vec<(&'static str, Vec<String>)>;

/// Run the `laws` subcommand.
pub(crate) fn command(args: &LawsArgs) -> Result<ExitCode> {
    match &args.command {
        LawsCommand::List { class } => list(class.as_deref())?,
        LawsCommand::Explain { law } => explain(law)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn required_lists() -> Result<Required> {
    let mut lists = Vec::new();
    for class in profile_data::classes() {
        let names = profile_data::required_laws(class).map_err(|err| anyhow!(err))?;
        lists.push((class, names));
    }
    Ok(lists)
}

fn selected_laws(class: Option<&str>) -> Result<Option<Vec<String>>> {
    let Some(class) = class else {
        return Ok(None);
    };
    let names = profile_data::required_laws(class)
        .map_err(|err| anyhow!("laws list --class {class}: {err}"))?;
    Ok(Some(names))
}

fn classes_for(name: &str, lists: &[(&'static str, Vec<String>)]) -> Vec<&'static str> {
    lists
        .iter()
        .filter(|(_, names)| names.iter().any(|required| required == name))
        .map(|(class, _)| *class)
        .collect()
}

fn class_text(classes: &[&str]) -> String {
    if classes.is_empty() {
        "-".to_string()
    } else {
        classes.join(", ")
    }
}

fn list(class: Option<&str>) -> Result<()> {
    let selected = selected_laws(class)?;
    let catalog = meta::all().map_err(|err| anyhow!(err))?;
    let lists = required_lists()?;
    for law in catalog {
        if selected
            .as_ref()
            .is_some_and(|names| !names.contains(&law.name))
        {
            continue;
        }
        let classes = classes_for(&law.name, &lists);
        println!(
            "{}  {:<40} {:<6} {:<8} {}",
            law.id,
            law.name,
            law.severity.as_str(),
            law.reader.as_str(),
            class_text(&classes)
        );
    }
    Ok(())
}

fn explain(query: &str) -> Result<()> {
    let law = meta::find(query)
        .map_err(|err| anyhow!(err))?
        .ok_or_else(|| anyhow!("laws explain: no law {query:?}; run `cargo tops laws list`"))?;
    let lists = required_lists()?;
    let classes = classes_for(&law.name, &lists);
    let table = crate::laws::table()?;
    let row = table
        .laws
        .iter()
        .find(|row| row.law == law.name)
        .ok_or_else(|| {
            anyhow!(
                "laws explain: the embedded table has no row for {}",
                law.name
            )
        })?;
    println!("id: {}", law.id);
    println!("name: {}", law.name);
    println!("severity: {}", law.severity.as_str());
    println!("reader: {}", law.reader.as_str());
    println!("required_by: {}", class_text(&classes));
    println!("verdict_function: {}", row.fun);
    for case in &row.cases {
        println!(
            "case: {} -> {}",
            case.args.join(", "),
            case.verdict.status()
        );
    }
    println!("rationale: {}", law.rationale);
    println!("fix: {}", law.fix);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{class_text, classes_for, selected_laws};
    use crate::profile_data;

    #[test]
    fn classes_for_a_law_are_derived_from_profile_required_sets() {
        let lists = profile_data::classes()
            .into_iter()
            .map(|class| {
                (
                    class,
                    profile_data::required_laws(class).expect("required laws"),
                )
            })
            .collect::<Vec<_>>();
        let required = classes_for("ci_matrix_matches_class", &lists);
        assert_eq!(required, profile_data::classes());
        assert!(classes_for("evidence_not_self_served", &lists).is_empty());
        assert_eq!(class_text(&required), profile_data::classes().join(", "));
        assert_eq!(class_text(&[]), "-");
    }

    #[test]
    fn a_class_filter_is_checked_against_the_embedded_profiles() {
        assert_eq!(selected_laws(None).expect("none"), None);
        let selected = selected_laws(Some("binary-cli"))
            .expect("class")
            .expect("selected");
        assert!(selected.contains(&"ci_matrix_matches_class".to_string()));
        let err = selected_laws(Some("bogus")).expect_err("unknown class");
        assert!(err.to_string().contains("bogus"), "{err}");
    }
}
