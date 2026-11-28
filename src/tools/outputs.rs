//! Which photo a tool made from which, with the tool, its version and parameters:
//! `<library>/.siftshot/tool-outputs.tsv` (output, original, tool, version, params JSON, time).
//! A per-photo store (ADR 0020, `photo_state::ToolOutputs`): both paths follow renames, Tidy and
//! photos moved in Finder/Explorer. Until stacks exist, the library shows an output right after its
//! original with the tool's name on it. The tool also writes the same facts into the output's own
//! XMP (`xmp:CreatorTool`, `siftshot:Tool`), so they travel with the file.

use crate::library::STATE_DIR;
use crate::relpath::RelPath;
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE: &str = "tool-outputs.tsv";

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename = "ToolLink")]
pub struct Link {
    pub output: String,
    pub original: String,
    pub tool: String,
    pub version: String,
    /// The parameters as JSON.
    pub params: String,
    pub at: String,
}

pub fn path(lib: &Path) -> PathBuf {
    lib.join(STATE_DIR).join(FILE)
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// Every link, by output path (relative to the library).
pub fn load(lib: &Path) -> BTreeMap<String, Link> {
    let mut m = BTreeMap::new();
    for line in std::fs::read_to_string(path(lib)).unwrap_or_default().lines() {
        if line.starts_with('#') {
            continue;
        }
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() < 6 {
            continue;
        }
        let l = Link {
            output: c[0].into(),
            original: c[1].into(),
            tool: c[2].into(),
            version: c[3].into(),
            params: c[4].into(),
            at: c[5].into(),
        };
        m.insert(l.output.clone(), l);
    }
    m
}

/// Record that `tool` made `output` from `original` (both inside `lib`). A later run that writes the
/// same output path replaces its line.
pub fn record(
    lib: &Path,
    output: &Path,
    original: &Path,
    tool: &str,
    version: &str,
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let (Some(o), Some(src)) = (RelPath::from_abs(lib, output), RelPath::from_abs(lib, original)) else {
        anyhow::bail!("{} or {} isn't in the library {}", output.display(), original.display(), lib.display());
    };
    let mut m = load(lib);
    m.insert(
        o.as_str().to_string(),
        Link {
            output: o.as_str().to_string(),
            original: src.as_str().to_string(),
            tool: clean(tool),
            version: clean(version),
            params: clean(&serde_json::Value::Object(params.clone()).to_string()),
            at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        },
    );
    save(lib, &m)
}

pub fn save(lib: &Path, m: &BTreeMap<String, Link>) -> Result<()> {
    let mut s = String::from("# output\toriginal\ttool\tversion\tparams\ttime\n");
    for l in m.values() {
        s.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\n", l.output, l.original, l.tool, l.version, l.params, l.at));
    }
    std::fs::create_dir_all(lib.join(STATE_DIR))?;
    crate::photo_state::save(&path(lib), s.as_bytes())
}
