//! A photo's edit history (step back through its edits; no named snapshots, ADR 0019), what each
//! change was in words ("Exposure +0.70", "Crop"), and copying chosen tools from one edit to others.
//!
//! The history lives in `.shotseer/edit-history.json` (library-relative path → steps, newest last,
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
    if old.quarter % 4 != new.quarter % 4 {
        let d = (new.quarter + 4 - old.quarter % 4) % 4;
        parts.push(match d {
            1 => "Rotate right".into(),
            3 => "Rotate left".into(),
            _ => "Rotate 180°".into(),
        });
    }
    if old.crop != new.crop {
        parts.push(if new.crop.is_some() { "Crop".into() } else { "Crop removed".into() });
    }
    if old.mask != new.mask {
        // Only the face keep-outs (found, moved into the upright photo): said as such.
        let bare = |m: &Option<super::grade::Mask>| m.clone().map(|m| super::grade::Mask { faces: vec![], keepouts: vec![], ..m });
        parts.push(if new.mask.is_some() && bare(&old.mask) == bare(&new.mask) {
            "Face keep-outs".into()
        } else if new.mask.is_some() {
            "Subject mask".into()
        } else {
            "Subject mask removed".into()
        });
    }
    if old.profile != new.profile {
        parts.push(format!("Profile: {}", new.profile.label()));
    }
    if old.lens != new.lens {
        parts.push(format!("Lens correction {}", if new.lens == crate::lens::LensMode::Off { "off" } else { "auto" }));
    }
    if old.spots != new.spots {
        // "Remove dust"'s spots and the ones placed by hand are said apart (J5-11).
        let (ah, nh) = (old.hand_spots().collect::<Vec<_>>(), new.hand_spots().collect::<Vec<_>>());
        if old.auto_spots().ne(new.auto_spots()) {
            parts.push(format!("Dust spots ({})", new.auto_spots().count()));
        }
        if ah != nh {
            parts.push(spot_words(&ah, &nh));
        }
    }
    match parts.len() {
        0 => "No change".into(),
        1 => parts.remove(0),
        2 | 3 => parts.iter().map(|p| p.split(' ').next().unwrap_or(p).to_string()).collect::<Vec<_>>().join(", "),
        n => format!("{n} settings"),
    }
}

/// What changed among the spots placed by hand: "Spot added", "Spot moved", "Spot resized",
/// "Spot source moved", "Spot removed", "3 spots removed", "Spots (4)".
fn spot_words(old: &[&crate::dust::Spot], new: &[&crate::dust::Spot]) -> String {
    use std::cmp::Ordering::*;
    let n = |k: usize, w: &str| if k == 1 { format!("Spot {w}") } else { format!("{k} spots {w}") };
    match new.len().cmp(&old.len()) {
        Greater if old.iter().all(|s| new.contains(s)) => n(new.len() - old.len(), "added"),
        Less if new.iter().all(|s| old.contains(s)) => n(old.len() - new.len(), "removed"),
        Equal => {
            let changed: Vec<(&&crate::dust::Spot, &&crate::dust::Spot)> = old.iter().zip(new).filter(|(a, b)| a != b).collect();
            match changed.as_slice() {
                [(a, b)] if (a.x, a.y) != (b.x, b.y) => "Spot moved".into(),
                [(a, b)] if a.r != b.r => "Spot resized".into(),
                [_] => "Spot source moved".into(),
                _ => format!("Spots ({})", new.len()),
            }
        }
        _ => format!("Spots ({})", new.len()),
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
    /// The spots "Remove dust" placed.
    Dust,
    /// The spots placed by hand with the Spot tool (J5-11).
    Spots,
    /// The base rendering (stream UICLUB, `develop::Profile`).
    Profile,
    /// The subject mask (stream AIEDIT): placed for one frame's people.
    Mask,
    /// The Vignette section (`develop::vignette`).
    Vignette,
    /// The Face retouch section (`develop::retouch`, ADR 0032): Wrinkles, Under-eyes.
    Retouch,
}

/// The copy dialog's rows (generated into bindings.ts as `COPY_TOOLS`): crop, dust and hand spots
/// are off by default (they belong to one frame).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CopyTool {
    pub tool: Tool,
    pub label: &'static str,
    pub on: bool,
}

pub const COPY_TOOLS: &[CopyTool] = &[
    CopyTool { tool: Tool::Profile, label: "Profile", on: true },
    CopyTool { tool: Tool::Light, label: "Light", on: true },
    CopyTool { tool: Tool::Colour, label: "Colour", on: true },
    CopyTool { tool: Tool::Lens, label: "Lens correction", on: true },
    CopyTool { tool: Tool::Vignette, label: "Vignette", on: true },
    CopyTool { tool: Tool::Retouch, label: "Face retouch", on: true },
    CopyTool { tool: Tool::Straighten, label: "Straighten", on: true },
    CopyTool { tool: Tool::Crop, label: "Crop", on: false },
    CopyTool { tool: Tool::Dust, label: "Dust spots", on: false },
    CopyTool { tool: Tool::Spots, label: "Spots by hand", on: false },
    CopyTool { tool: Tool::Mask, label: "Subject mask", on: false },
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
            // Pop and Sheen (the Presence section) go with the light.
            Tool::Light => {
                group("Light", &mut e);
                group("Presence", &mut e);
            }
            Tool::Colour => group("Colour", &mut e),
            Tool::Vignette => group("Vignette", &mut e),
            Tool::Retouch => group("Face retouch", &mut e),
            Tool::Straighten => e.angle = from.angle,
            // The crop is a share of the turned frame, so the turn goes with it.
            Tool::Crop => {
                e.crop = from.crop;
                e.quarter = from.quarter;
            }
            Tool::Lens => e.lens = from.lens,
            Tool::Profile => e.profile = from.profile,
            // "Remove dust"'s spots and the hand ones are copied apart; the other kind stays the photo's own.
            Tool::Dust => e.spots = from.auto_spots().chain(e.hand_spots()).copied().collect(),
            Tool::Spots => e.spots = e.auto_spots().chain(from.hand_spots()).copied().collect(),
            Tool::Mask => e.mask = from.mask.clone(),
        }
    }
    if tools.iter().any(|t| matches!(t, Tool::Light | Tool::Colour | Tool::Mask)) {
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

    /// J5-11: every action on a hand spot is its own step with its own words, said apart from
    /// "Remove dust"'s spots.
    #[test]
    fn hand_spot_steps_have_their_own_words() {
        use crate::dust::{Heal, Spot};
        let z = Edit::default();
        let a = Spot { heal: Some(Heal { dx: 0.02, reach: 0.6, ..Default::default() }), ..Spot::hand(0.2, 0.3, 0.01) };
        let b = Spot { heal: Some(Heal { dx: -0.02, reach: 0.6, ..Default::default() }), ..Spot::hand(0.6, 0.3, 0.01) };
        let auto = Spot { auto: true, depth: 0.3, ..Spot::hand(0.5, 0.5, 0.004) };
        let with = |s: &[Spot]| Edit { spots: s.to_vec(), ..z.clone() };
        assert_eq!(describe(&z, &with(&[a])), "Spot added");
        assert_eq!(describe(&with(&[a]), &with(&[a, b])), "Spot added");
        assert_eq!(describe(&with(&[auto, a]), &with(&[auto, a, b])), "Spot added", "Remove dust's spots aren't counted");
        assert_eq!(describe(&with(&[a, b]), &with(&[b])), "Spot removed");
        assert_eq!(describe(&with(&[a, b]), &with(&[])), "Reset", "nothing left is no edit");
        assert_eq!(describe(&with(&[auto, a, b]), &with(&[auto])), "2 spots removed");
        assert_eq!(describe(&with(&[a, b]), &with(&[Spot { x: 0.25, ..a }, b])), "Spot moved");
        assert_eq!(describe(&with(&[a]), &with(&[Spot { r: 0.02, ..a }])), "Spot resized");
        let src = Spot { heal: Some(Heal { dx: 0.05, reach: 0.6, fixed: true, ..Default::default() }), ..a };
        assert_eq!(describe(&with(&[a]), &with(&[src])), "Spot source moved");
        assert_eq!(describe(&with(&[a]), &with(&[auto, a])), "Dust spots (1)");
        assert_eq!(describe(&with(&[a]), &Edit { exposure: 0.5, spots: vec![a, b], ..z.clone() }), "Exposure, Spot");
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

    /// J5-11: hand spots and "Remove dust"'s are copied apart; the kind not chosen stays the photo's own.
    #[test]
    fn hand_spots_paste_apart_from_dust_spots() {
        use crate::dust::Spot;
        let auto = |x: f32| Spot { auto: true, depth: 0.2, ..Spot::hand(x, 0.5, 0.004) };
        let from = Edit { spots: vec![auto(0.1), Spot::hand(0.2, 0.2, 0.01)], ..Default::default() };
        let onto = Edit { spots: vec![auto(0.7), Spot::hand(0.8, 0.8, 0.02)], ..Default::default() };
        let xs = |e: &Edit| e.spots.iter().map(|s| (s.x * 10.0).round() as i32).collect::<Vec<_>>();
        assert_eq!(xs(&paste(&onto, &from, &[Tool::Spots])), [7, 2]);
        assert_eq!(xs(&paste(&onto, &from, &[Tool::Dust])), [1, 8]);
        assert_eq!(xs(&paste(&onto, &from, &[Tool::Dust, Tool::Spots])), [1, 2]);
        assert_eq!(xs(&paste(&onto, &from, &[Tool::Light])), [7, 8]);
        assert!(!COPY_TOOLS.iter().find(|t| t.tool == Tool::Spots).unwrap().on, "off by default: they belong to one frame");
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
