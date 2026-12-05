//! What each member is held to once adopted: its layers, its ledger and its
//! exemptions, read from the files on disk.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use crate::config::TopsConfig;
use crate::{baseline, lock};

/// The ledger sections counted, each by its path in the file.
const SECTIONS: [(&str, &str); 4] = [
    ("functions", "/functions"),
    ("files under a coverage floor", "/coverage/files"),
    ("lint counts", "/lints"),
    ("suppression counts", "/suppressions"),
];

/// Three lines for the member in `dir`.
pub(super) fn held(name: &str, dir: &Path) -> Result<String> {
    let cfg = crate::load_config(dir)?;
    let layers: Vec<&str> = lock::layers_in_range(&cfg, 1).collect();
    Ok(format!(
        "{name}:\n  layers: {}\n  ledger: {}\n  exemptions: {}",
        layers.join(", "),
        ledger(dir, &cfg),
        exemptions(&cfg)
    ))
}

fn ledger(dir: &Path, cfg: &TopsConfig) -> String {
    let path = baseline::path(dir, cfg);
    let Some(doc) = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return "none yet".to_string();
    };
    SECTIONS
        .iter()
        .map(|(what, pointer)| {
            let count = doc
                .pointer(pointer)
                .and_then(Value::as_object)
                .map_or(0, serde_json::Map::len);
            format!("{count} {what}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn exemptions(cfg: &TopsConfig) -> usize {
    cfg.exemptions
        .as_ref()
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}
