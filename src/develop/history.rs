//! A photo's edit history (step back through its edits; no named snapshots, ADR 0019), what each
//! change was in words ("Exposure +0.70", "Crop"), and copying chosen tools from one edit to others.
//!
//! The history lives in `.siftshot/edit-history.json` (library-relative path → steps, newest last,
//! at most [`MAX_STEPS`]), a registered per-photo store (ADR 0020) that follows renames and moves but
//! doesn't travel: the edit itself travels; how this computer got there is local.

use super::{Edit, SLIDERS};
use crate::photo_state::{Moves, PhotoStore, Travels};
use crate::relpath::RelPath;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Steps kept per photo.
pub const MAX_STEPS: usize = 50;

/// One saved state of a photo's edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Step {
    /// When it was saved (seconds since 1970, UTC).
    pub at: i64,
    /// What changed, in words.
    pub what: String,
    pub edit: Edit,
}

type Map = BTreeMap<String, Vec<Step>>;

fn path(lib: &Path) -> PathBuf {
    lib.join(crate::library::STATE_DIR).join("edit-history.json")
}

fn load(lib: &Path) -> Map {
    std::fs::read(path(lib)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(lib: &Path, m: &Map) -> Result<()> {
    crate::photo_state::save(&path(lib), &serde_json::to_vec(m)?)
}

/// Note a saved edit (`rel` is the shot's key). The step before it is the photo's last one, or the
/// edit it had before (`was`) when this is its first.
pub fn record(lib: &Path, rel: &str, was: &Edit, now: &Edit, at: i64) -> Result<String> {
    let mut m = load(lib);
    let steps = m.entry(rel.to_string()).or_default();
    if steps.is_empty() && !was.is_identity() {
        steps.push(Step { at, what: "Before".into(), edit: was.clone() });
    }
    // Saved again as it was (the end of a drag already saved on the way): the same step, its words.
    if let Some(last) = steps.last().filter(|s| s.edit == *now) {
        return Ok(last.what.clone());
    }
    let prev = steps.last().map(|s| s.edit.clone()).unwrap_or_else(|| was.clone());
    let what = describe(&prev, now);
    steps.push(Step { at, what: what.clone(), edit: now.clone() });
    let over = steps.len().saturating_sub(MAX_STEPS);
    steps.drain(..over);
    save(lib, &m)?;
    Ok(what)
}

/// A photo's steps, newest last.
pub fn steps(lib: &Path, rel: &str) -> Vec<Step> {
    load(lib).remove(rel).unwrap_or_default()
}

fn signed(v: f32, decimals: u8, unit: &str) -> String {
    let s = format!("{:.*}", decimals as usize, v.abs());
    let zero = s.chars().all(|c| c == '0' || c == '.');
    let sign = if zero {
        ""
    } else if v > 0.0 {
        "+"
    } else {
        "−"
    };
    format!("{sign}{s}{unit}")
}

/// What changed from `old` to `new`, in words: "Exposure +0.70", "Crop", "Exposure, Contrast",
/// "5 settings", "Reset".
pub fn describe(old: &Edit, new: &Edit) -> String {
    if new.is_identity() && !old.is_identity() {
        return "Reset".into();
    }
    let mut parts: Vec<String> = vec![];
    for s in SLIDERS {
        let (a, b) = (old.value(s.id).unwrap_or(0.0), new.value(s.id).unwrap_or(0.0));
        if (a - b).abs() > 1e-4 {
            parts.push(format!("{} {}", s.label, signed(b, s.decimals, s.unit)));
        }
    }
    if old.crop != new.crop {
        parts.push(if new.crop.is_some() { "Crop".into() } else { "Crop removed".into() });
    }
    if old.lens != new.lens {
        parts.push(format!("Lens correction {}", if new.lens == crate::lens::LensMode::Off { "off" } else { "auto" }));
    }
    if old.spots != new.spots {
        parts.push(format!("Dust spots ({})", new.spots.len()));
    }
    match parts.len() {
        0 => "No change".into(),
        1 => parts.remove(0),
        2 | 3 => parts.iter().map(|p| p.split(' ').next().unwrap_or(p).to_string()).collect::<Vec<_>>().join(", "),
        n => format!("{n} settings"),
    }
}

// ---------- copy / paste ----------

/// What a copy can carry from one edit to others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Light,
    Colour,
    Lens,
    Straighten,
    Crop,
    Dust,
}

/// The copy dialog's rows (generated into bindings.ts as `COPY_TOOLS`): crop and dust are off by
/// default (they belong to one frame).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CopyTool {
    pub tool: Tool,
    pub label: &'static str,
    pub on: bool,
}

pub const COPY_TOOLS: &[CopyTool] = &[
    CopyTool { tool: Tool::Light, label: "Light", on: true },
    CopyTool { tool: Tool::Colour, label: "Colour", on: true },
    CopyTool { tool: Tool::Lens, label: "Lens correction", on: true },
    CopyTool { tool: Tool::Straighten, label: "Straighten", on: true },
    CopyTool { tool: Tool::Crop, label: "Crop", on: false },
    CopyTool { tool: Tool::Dust, label: "Dust spots", on: false },
];

/// `onto` with `tools` taken from `from`. Tone values mean what they meant in `from`'s process
/// version, so pasting light or colour carries that version too.
pub fn paste(onto: &Edit, from: &Edit, tools: &[Tool]) -> Edit {
    let mut e = onto.clone();
    let group = |g: &str, e: &mut Edit| {
        for s in SLIDERS.iter().filter(|s| s.group == g) {
            if let (Some(v), Some(d)) = (from.value(s.id), e.value_mut(s.id)) {
                *d = v;
            }
        }
    };
    for t in tools {
        match t {
            Tool::Light => group("Light", &mut e),
            Tool::Colour => group("Colour", &mut e),
            Tool::Straighten => e.angle = from.angle,
            Tool::Crop => e.crop = from.crop,
            Tool::Lens => e.lens = from.lens,
            Tool::Dust => e.spots = from.spots.clone(),
        }
    }
    if tools.iter().any(|t| matches!(t, Tool::Light | Tool::Colour)) {
        e.process = from.process;
    }
    e.sanitize()
}

// ---------- the store ----------

/// `edit-history.json` in the registry (ADR 0020).
pub struct History;

impl PhotoStore for History {
    fn name(&self) -> &'static str {
        "edit-history"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["edit-history.json"]
    }
    fn user_state(&self) -> bool {
        false // the edit (records) is the user's work; this is how it got there
    }
    fn travels(&self) -> Travels {
        Travels::Never("how this computer reached an edit; the edit itself travels")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        load(lib).keys().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let m = load(lib);
        if m.is_empty() {
            return Ok(());
        }
        let mut changed = false;
        let mut out = Map::new();
        for (k, v) in m {
            let k = match moves.map_str(&k) {
                Some(n) => {
                    changed = true;
                    n
                }
                None => k,
            };
            out.insert(k, v);
        }
        if changed { save(lib, &out) } else { Ok(()) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        let mut m = load(lib);
        let n = m.len();
        for r in rels {
            m.remove(r.as_str());
        }
        if m.len() != n { save(lib, &m) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_changes_in_words() {
        let z = Edit::default();
        assert_eq!(describe(&z, &Edit { exposure: 0.7, ..z.clone() }), "Exposure +0.70 EV");
        assert_eq!(describe(&z, &Edit { angle: -3.0, ..z.clone() }), "Angle −3.0°");
        assert_eq!(describe(&z, &Edit { contrast: 12.0, ..z.clone() }), "Contrast +12");
        assert_eq!(describe(&z, &Edit { crop: Some([0.1, 0.1, 0.5, 0.5]), ..z.clone() }), "Crop");
        assert_eq!(describe(&z, &Edit { exposure: 0.5, contrast: 3.0, ..z.clone() }), "Exposure, Contrast");
        assert_eq!(describe(&Edit { exposure: 0.5, ..z.clone() }, &z), "Reset");
        assert_eq!(describe(&z, &Edit { exposure: 1.0, contrast: 1.0, shadows: 1.0, temp: 1.0, ..z.clone() }), "4 settings");
    }

    #[test]
    fn paste_takes_only_the_chosen_tools() {
        let from = Edit {
            exposure: 1.0,
            temp: 20.0,
            angle: 2.0,
            crop: Some([0.0, 0.0, 0.5, 0.5]),
            lens: crate::lens::LensMode::Off,
            ..Default::default()
        };
        let onto = Edit { contrast: 30.0, angle: -1.0, crop: Some([0.1, 0.1, 0.8, 0.8]), process: 1, ..Default::default() };
        let p = paste(&onto, &from, &[Tool::Light, Tool::Lens]);
        assert_eq!((p.exposure, p.contrast, p.temp, p.angle, p.crop, p.lens), (1.0, 0.0, 0.0, -1.0, onto.crop, crate::lens::LensMode::Off));
        assert_eq!(p.process, from.process, "tone values carry their process version");
        let g = paste(&onto, &from, &[Tool::Straighten, Tool::Crop]);
        assert_eq!((g.angle, g.crop, g.contrast, g.process), (2.0, from.crop, 30.0, 1));
    }

    #[test]
    fn history_records_steps_and_follows_moves() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path();
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        let z = Edit::default();
        let a = Edit { exposure: 0.5, ..z.clone() };
        let b = Edit { exposure: 0.5, crop: Some([0.0, 0.0, 0.5, 0.5]), ..z.clone() };
        assert_eq!(record(lib, "d/1.ARW", &z, &a, 1).unwrap(), "Exposure +0.50 EV");
        record(lib, "d/1.ARW", &a, &b, 2).unwrap();
        assert_eq!(record(lib, "d/1.ARW", &b, &b, 3).unwrap(), "Crop", "same again: no step, the same words");
        let s = steps(lib, "d/1.ARW");
        assert_eq!(s.iter().map(|s| s.what.as_str()).collect::<Vec<_>>(), ["Exposure +0.50 EV", "Crop"]);
        for i in 0..60 {
            record(lib, "d/1.ARW", &z, &Edit { contrast: i as f32, ..z.clone() }, 10 + i).unwrap();
        }
        assert_eq!(steps(lib, "d/1.ARW").len(), MAX_STEPS);
        History.rekey(lib, &Moves::folder(RelPath::parse("d").unwrap(), RelPath::parse("e").unwrap())).unwrap();
        assert!(steps(lib, "d/1.ARW").is_empty() && steps(lib, "e/1.ARW").len() == MAX_STEPS);
        History.forget(lib, &[RelPath::parse("e/1.ARW").unwrap()]).unwrap();
        assert!(History.keys(lib).is_empty());
    }
}
