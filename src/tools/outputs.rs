//! Which photo a tool made from which, with the tool, its version and parameters:
//! `<library>/.siftshot/tool-outputs.tsv` (output, original, tool, version, params JSON, time, and for
//! an output made from several inputs (a timeline of clips) the other originals as a JSON list).
//! Outputs needn't be photos: a clip, a timeline or a .cube is recorded against its originals too.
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
    /// The other originals of an output made from several (a timeline): relative paths.
    pub also: Vec<String>,
}

impl Link {
    /// Every original: `original`, then `also`.
    pub fn originals(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.original.as_str()).chain(self.also.iter().map(String::as_str))
    }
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
            also: c.get(6).and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default(),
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
    record_many(lib, output, std::slice::from_ref(&original.to_path_buf()), tool, version, params)
}

/// Record that `tool` made `output` from `originals` (the first is the main one; those outside
/// `lib` are left out).
pub fn record_many(
    lib: &Path,
    output: &Path,
    originals: &[PathBuf],
    tool: &str,
    version: &str,
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let o = RelPath::from_abs(lib, output);
    let srcs: Vec<RelPath> = originals.iter().filter_map(|p| RelPath::from_abs(lib, p)).collect();
    let (Some(o), Some((src, rest))) = (o, srcs.split_first()) else {
        anyhow::bail!("{} or its originals aren't in the library {}", output.display(), lib.display());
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
            also: rest.iter().map(|r| r.as_str().to_string()).collect(),
        },
    );
    save(lib, &m)
}

/// What tools made from `original` (a relative path): the links naming it as an original.
pub fn made_from(lib: &Path, original: &str) -> Vec<Link> {
    load(lib).into_values().filter(|l| l.originals().any(|o| o == original)).collect()
}

/// Follow moves in the `also` column (the other two path columns are plain and rekeyed by
/// `photo_state::ToolOutputs` directly).
pub fn rekey_also(lib: &Path, map: impl Fn(&str) -> Option<String>) -> Result<()> {
    let mut m = load(lib);
    let mut changed = false;
    for l in m.values_mut() {
        for a in &mut l.also {
            if let Some(n) = map(a) {
                *a = n;
                changed = true;
            }
        }
    }
    if changed { save(lib, &m) } else { Ok(()) }
}

pub fn save(lib: &Path, m: &BTreeMap<String, Link>) -> Result<()> {
    let mut s = String::from("# output\toriginal\ttool\tversion\tparams\ttime\t[other originals]\n");
    for l in m.values() {
        s.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}", l.output, l.original, l.tool, l.version, l.params, l.at));
        if !l.also.is_empty() {
            s.push('\t');
            s.push_str(&serde_json::to_string(&l.also).unwrap_or_default());
        }
        s.push('\n');
    }
    std::fs::create_dir_all(lib.join(STATE_DIR))?;
    crate::photo_state::save(&path(lib), s.as_bytes())
}
