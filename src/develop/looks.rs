//! Looks (stream UICLUB, ADR 0028): named sets of the colour and light half of an edit, applied to a
//! photo or a selection in one step, at an Amount (0…200% of the change from the photo's edit).
//!
//! - **Built-in**: Club, Club soft and Natural, made per photo from its stats and faces
//!   (`suggest::auto_styled`): an *adaptive* look.
//! - **Yours**: an edit saved with the tools chosen (the copy dialog's groups, `history::COPY_TOOLS`;
//!   never crop, straighten or spots), kept in `looks.json` beside the settings (versioned, [`VERSION`]),
//!   renamed, deleted, favoured. One that carries a subject mask following the people is adaptive too.
//!
//! Applying an adaptive look ([`make`] in [`Mode::Full`]) runs the agent's path (`suggest::finish`):
//! who the lift follows, face keep-outs found and fixed, the keep-out check and the lift check
//! (`liftcheck`); a plain look just sets its sliders. [`Mode::Quick`] skips the people, the fix and
//! the checks (a `people` mask then draws its ellipses alone, so the app's thumbnails and hover
//! preview are made in full). The owner's crop and angle are never touched.
//! The app (Edit's Looks panel, the grid's selection) and `shotseer looks` share this module.

use super::autoface::{Check, Fixed};
use super::grade::SubjectShape;
use super::history::{self, Tool};
use super::suggest::{self, Style};
use super::{Edit, SLIDERS};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The version of `looks.json`; a file of another version is read as no looks of yours (ADR 0001:
/// never migrated; it is left on disk until a look is saved).
pub const VERSION: u32 = 1;
/// The Amount's range, percent (100: the look as made).
pub const AMOUNT_MAX: f32 = 200.0;
/// The tools a saved look may carry: never crop, straighten or spots (they belong to one frame).
pub const LOOK_TOOLS: &[Tool] = &[Tool::Profile, Tool::Light, Tool::Colour, Tool::Lens, Tool::Vignette, Tool::Retouch, Tool::Mask];

/// A look of yours, as kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct SavedLook {
    pub name: String,
    /// What it carries (of [`LOOK_TOOLS`]).
    #[schemars(with = "Vec<String>")]
    pub tools: Vec<Tool>,
    /// The edit it was saved from (only `tools` are taken from it).
    #[schemars(with = "serde_json::Value")]
    pub edit: Edit,
    #[serde(default)]
    pub favourite: bool,
    /// When it was saved (seconds since 1970, UTC).
    #[serde(default)]
    pub made: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LooksFile {
    version: u32,
    looks: Vec<SavedLook>,
}

/// Which group a look is listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LookGroup {
    BuiltIn,
    Yours,
}

/// A look as listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct LookInfo {
    /// "club", "club-soft", "golden-hour", "golden-into-sun", "golden-sun-behind", "natural", or "yours:<name>".
    pub id: String,
    pub name: String,
    pub group: LookGroup,
    /// What it does, in a line.
    pub about: String,
    /// Made per photo when applied (people, keep-outs, checks), not just sliders set.
    pub adaptive: bool,
    pub favourite: bool,
    #[schemars(with = "Vec<String>")]
    pub tools: Vec<Tool>,
}

const BUILT_IN: &[(&str, &str, Style, &str)] = &[
    (
        "club",
        "Club",
        Style::Club,
        "Dark club frames: the people lifted and popped, hair lit, a black mist's glow, a warm halation round the lights, deep blacks, colour as shot",
    ),
    ("club-soft", "Club soft", Style::ClubSoft, "The club look held back: less pop, mist and halation, a gentler falloff"),
    (
        "golden-hour",
        "Golden hour",
        Style::GoldenHour,
        "Sunset through a Black Pro-Mist: into the sun or sun behind you, told per photo; no added mist, contrast and blacks given back, skin brought to natural",
    ),
    (
        "golden-into-sun",
        "Golden hour – into the sun",
        Style::GoldenBacklit,
        "Backlit at sunset: the people lifted against the sky, the sun rolled off, rim-lit hair, skin natural",
    ),
    (
        "golden-sun-behind",
        "Golden hour – sun behind you",
        Style::GoldenFrontlit,
        "Sun-lit at sunset: a gentle lift, the warm cast eased, orange skin brought back to natural",
    ),
    ("natural", "Natural", Style::Natural, "Corrects: exposure from the faces, the colour tamed, the people a little lifted"),
];

fn style_of(id: &str) -> Option<Style> {
    BUILT_IN.iter().find(|b| b.0 == id).map(|b| b.2)
}

/// `looks.json` beside the settings.
pub fn path() -> PathBuf {
    crate::config::Settings::path().with_file_name("looks.json")
}

fn read(p: &Path) -> Vec<SavedLook> {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice::<LooksFile>(&b).ok())
        .filter(|f| f.version == VERSION)
        .map(|f| f.looks)
        .unwrap_or_default()
}

fn write(p: &Path, looks: Vec<SavedLook>) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::records::write_atomic(p, &serde_json::to_vec_pretty(&LooksFile { version: VERSION, looks })?)
}

/// Your looks, as saved.
pub fn saved() -> Vec<SavedLook> {
    read(&path())
}

/// Does a look of yours follow the people (a subject mask in `people` mode it carries)?
fn adaptive(s: &SavedLook) -> bool {
    s.tools.contains(&Tool::Mask) && s.edit.mask.as_ref().is_some_and(|m| m.subject == SubjectShape::People)
}

fn info_of(s: &SavedLook) -> LookInfo {
    let names: Vec<&str> = history::COPY_TOOLS.iter().filter(|t| s.tools.contains(&t.tool)).map(|t| t.label).collect();
    LookInfo {
        id: format!("yours:{}", s.name),
        name: s.name.clone(),
        group: LookGroup::Yours,
        about: format!("Yours: {}", names.join(", ")),
        adaptive: adaptive(s),
        favourite: s.favourite,
        tools: s.tools.clone(),
    }
}

/// Every look: built-in first, then yours (favourites first, then by name).
pub fn list() -> Vec<LookInfo> {
    list_in(&path())
}

fn list_in(p: &Path) -> Vec<LookInfo> {
    let mut out: Vec<LookInfo> = BUILT_IN
        .iter()
        .map(|(id, name, _, about)| LookInfo {
            id: (*id).into(),
            name: (*name).into(),
            group: LookGroup::BuiltIn,
            about: (*about).into(),
            adaptive: true,
            favourite: false,
            tools: vec![Tool::Light, Tool::Colour, Tool::Mask],
        })
        .collect();
    let mut yours = read(p);
    yours.sort_by(|a, b| b.favourite.cmp(&a.favourite).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out.extend(yours.iter().map(info_of));
    out
}

/// A look by its id or name (a built-in's or yours, any case).
pub fn find(id_or_name: &str) -> Option<LookInfo> {
    find_in(&path(), id_or_name)
}

fn find_in(p: &Path, q: &str) -> Option<LookInfo> {
    let q = q.trim().to_lowercase();
    list_in(p).into_iter().find(|i| i.id.to_lowercase() == q || i.name.to_lowercase() == q)
}

fn clean_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 || n.chars().any(char::is_control) {
        bail!("a look's name is 1 to 60 characters");
    }
    if BUILT_IN.iter().any(|b| b.0.eq_ignore_ascii_case(n) || b.1.eq_ignore_ascii_case(n)) {
        bail!("\"{n}\" is a built-in look's name");
    }
    Ok(n.to_string())
}

/// Save `from` (an edit) as a look of yours carrying `tools` (of [`LOOK_TOOLS`]); a look of that name
/// is replaced.
pub fn save(name: &str, from: &Edit, tools: &[Tool]) -> Result<LookInfo> {
    save_in(&path(), name, from, tools)
}

fn save_in(p: &Path, name: &str, from: &Edit, tools: &[Tool]) -> Result<LookInfo> {
    let name = clean_name(name)?;
    let tools: Vec<Tool> = LOOK_TOOLS.iter().copied().filter(|t| tools.contains(t)).collect();
    if tools.is_empty() {
        bail!("choose at least one of profile, light, colour, lens correction or subject mask");
    }
    // Only what it carries is kept; the frame's own geometry and spots never are.
    let mut edit = history::paste(&Edit::default(), from, &tools);
    if let Some(m) = edit.mask.as_mut() {
        // Who was lifted and the faces kept out belong to that photo: found again on each one.
        m.people.clear();
        m.keepouts.clear();
        m.faces.clear();
    }
    let mut looks = read(p);
    let favourite = looks.iter().find(|l| l.name.eq_ignore_ascii_case(&name)).is_some_and(|l| l.favourite);
    looks.retain(|l| !l.name.eq_ignore_ascii_case(&name));
    let s = SavedLook { name, tools, edit, favourite, made: chrono::Utc::now().timestamp() };
    let info = info_of(&s);
    looks.push(s);
    write(p, looks)?;
    Ok(info)
}

/// Rename a look of yours.
pub fn rename(name: &str, to: &str) -> Result<LookInfo> {
    rename_in(&path(), name, to)
}

fn rename_in(p: &Path, name: &str, to: &str) -> Result<LookInfo> {
    let to = clean_name(to)?;
    let mut looks = read(p);
    if !to.eq_ignore_ascii_case(name) && looks.iter().any(|l| l.name.eq_ignore_ascii_case(&to)) {
        bail!("you have a look called \"{to}\" already");
    }
    let l = looks.iter_mut().find(|l| l.name.eq_ignore_ascii_case(name)).with_context(|| format!("no look of yours called \"{name}\""))?;
    l.name = to;
    let info = info_of(l);
    write(p, looks)?;
    Ok(info)
}

/// Delete a look of yours; returns it (for Undo).
pub fn delete(name: &str) -> Result<SavedLook> {
    delete_in(&path(), name)
}

fn delete_in(p: &Path, name: &str) -> Result<SavedLook> {
    let mut looks = read(p);
    let i = looks.iter().position(|l| l.name.eq_ignore_ascii_case(name)).with_context(|| format!("no look of yours called \"{name}\""))?;
    let gone = looks.remove(i);
    write(p, looks)?;
    Ok(gone)
}

/// Put a deleted look back (Undo).
pub fn restore(s: &SavedLook) -> Result<()> {
    let p = path();
    let mut looks = read(&p);
    looks.retain(|l| !l.name.eq_ignore_ascii_case(&s.name));
    looks.push(s.clone());
    write(&p, looks)
}

/// Mark a look of yours a favourite (listed first), or not.
pub fn favourite(name: &str, on: bool) -> Result<LookInfo> {
    favourite_in(&path(), name, on)
}

fn favourite_in(p: &Path, name: &str, on: bool) -> Result<LookInfo> {
    let mut looks = read(p);
    let l = looks.iter_mut().find(|l| l.name.eq_ignore_ascii_case(name)).with_context(|| format!("no look of yours called \"{name}\""))?;
    l.favourite = on;
    let info = info_of(l);
    write(p, looks)?;
    Ok(info)
}

// ---------- making a look on a photo ----------

/// How much of a look's work [`make`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The look's values on the photo (a built-in made from its stats and faces), without who the
    /// lift follows, the fix or the checks.
    Quick,
    /// Everything: who the lift follows, keep-outs found and fixed, the keep-out and lift checks.
    Full,
}

/// A look made on a photo.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct LookMade {
    pub id: String,
    pub name: String,
    pub file: PathBuf,
    /// The photo's edit before (the Amount's 0%, and Undo).
    pub before: Edit,
    /// The edit with the look at 100%.
    pub edit: Edit,
    /// What the look did here, in words.
    pub reason: String,
    /// The keep-out check with the lift check (adaptive looks in `Full`; None otherwise or when no
    /// engine could look).
    pub check: Option<Check>,
    /// Keep-outs the fix added or grew.
    pub fixed: Vec<Fixed>,
}

/// Make look `id` (a built-in's id, or "yours:<name>") on `file` (see [`Mode`]). The photo's edit
/// now is the starting point: its crop, angle, spots and lens choice are kept.
pub fn make(file: &Path, id: &str, mode: Mode, engine: Option<&crate::faces::Engine>) -> Result<LookMade> {
    let file = super::edit_key(file);
    let info = find(id).with_context(|| format!("no look called \"{id}\""))?;
    let before = super::effective_edit(&file);
    let full = mode == Mode::Full;
    let (edit, reason, check, fixed) = if let Some(style) = style_of(&info.id) {
        let (fc, all) = suggest::faces_of(std::slice::from_ref(&file), engine).pop().unwrap_or_default();
        let (look, why) =
            suggest::auto_styled(&file, &fc, &all, style, engine).with_context(|| format!("couldn't render {}", file.display()))?;
        if full {
            let f = suggest::finish(&file, &before, &look, None, &all, true, true, engine);
            (f.edit, why, f.check, f.fixed)
        } else {
            (look.onto(&before), why, None, vec![])
        }
    } else {
        let s = saved().into_iter().find(|s| format!("yours:{}", s.name) == info.id).context("that look is gone")?;
        let mut e = history::paste(&before, &s.edit, &s.tools);
        let why = format!("{}: {}", s.name, info.about.trim_start_matches("Yours: "));
        if adaptive(&s) && full {
            // The faces this photo has kept out, then the agent's path: who the lift follows, the
            // fix and the checks.
            let (_, all) = suggest::faces_of(std::slice::from_ref(&file), engine).pop().unwrap_or_default();
            if let (Some(d), Some(m)) = (super::autoface::detect(&file, &e, &all, engine), e.mask.as_mut()) {
                m.keepouts = d.keepouts;
            }
            let f = suggest::finish(&file, &before, &suggest::Look::of(&e), None, &all, true, true, engine);
            // `finish` sets the look's half; the profile and lens the look carries stay.
            let edit = super::Edit { profile: e.profile, lens: e.lens, ..f.edit };
            (edit, why, f.check, f.fixed)
        } else {
            if let Some(m) = e.mask.as_mut().filter(|_| s.tools.contains(&Tool::Mask)) {
                m.people.clear();
            }
            e = e.sanitize();
            (e, why, None, vec![])
        }
    };
    Ok(LookMade { id: info.id, name: info.name, file, before, edit, reason, check, fixed })
}

/// `made` at `amount` percent (0…[`AMOUNT_MAX`]) of its change from `before`: each slider moved that
/// share of the way (past the look up to twice its change), held in its range; the subject mask's
/// lift scaled the same way; the profile and lens the look's from any amount above 0.
pub fn amount(before: &Edit, made: &Edit, amount: f32) -> Edit {
    let k = amount.clamp(0.0, AMOUNT_MAX) / 100.0;
    if (k - 1.0).abs() < 1e-6 {
        return made.clone();
    }
    if k < 1e-6 {
        return before.clone();
    }
    let mut out = made.clone();
    for s in SLIDERS {
        if let (Some(a), Some(b), Some(d)) = (before.value(s.id), made.value(s.id), out.value_mut(s.id)) {
            *d = (a + (b - a) * k).clamp(s.min as f32, s.max as f32);
        }
    }
    if let Some(m) = out.mask.as_mut() {
        let from = before.mask.as_ref().map_or(0.0, |b| b.ev);
        m.ev = (from + (made.mask.as_ref().map_or(0.0, |x| x.ev) - from) * k).clamp(0.0, 4.0);
    }
    out.sanitize()
}

/// What [`apply`] did to a photo.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct Applied {
    pub file: PathBuf,
    pub before: Edit,
    pub after: Edit,
    /// What changed, in words (the edit history's step).
    pub what: String,
    pub check: Option<Check>,
    pub fixed: Vec<Fixed>,
}

/// Make look `id` on `file` in full and save it at `pct` percent (one saved change). Writes the
/// library's edit.
pub fn apply(file: &Path, id: &str, pct: f32, engine: Option<&crate::faces::Engine>) -> Result<Applied> {
    let m = make(file, id, Mode::Full, engine)?;
    let after = amount(&m.before, &m.edit, pct);
    let what = super::save_edit(&m.file, &after)?;
    Ok(Applied { file: m.file, before: m.before, after, what, check: m.check, fixed: m.fixed })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Your looks: saved with only the tools chosen (never crop or angle, nor the photo's people or
    /// keep-outs), listed after the built-in ones with favourites first, renamed and deleted; a
    /// built-in's name is refused; a file of another version reads as none.
    #[test]
    fn yours_are_saved_listed_renamed_and_deleted() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("looks.json");
        let mut e = Edit { exposure: 0.8, temp: 12.0, crop: Some([0.1, 0.1, 0.8, 0.8]), angle: 3.0, pop: 30.0, ..Edit::default() };
        e.mask = Some(super::super::grade::Mask {
            subject: SubjectShape::People,
            people: vec![super::super::people::PersonRole { at: [0.5, 0.5], role: super::super::people::LiftRole::Subject }],
            ev: 1.5,
            ellipses: vec![super::super::grade::Ellipse { cx: 0.5, cy: 0.5, rx: 0.3, ry: 0.3, feather: 0.4, angle: 0.0 }],
            ..Default::default()
        });
        let a = save_in(&p, "Warm", &e, &[Tool::Light, Tool::Crop, Tool::Straighten]).unwrap();
        assert_eq!(a.id, "yours:Warm");
        assert!(!a.adaptive);
        let s = read(&p).pop().unwrap();
        assert_eq!((s.edit.exposure, s.edit.pop, s.edit.temp), (0.8, 30.0, 0.0), "light only");
        assert!(s.edit.crop.is_none() && s.edit.angle == 0.0, "never the frame's geometry");
        assert_eq!(s.tools, vec![Tool::Light]);
        let b = save_in(&p, "Lift", &e, &[Tool::Mask, Tool::Colour]).unwrap();
        assert!(b.adaptive);
        assert!(read(&p).iter().find(|l| l.name == "Lift").unwrap().edit.mask.as_ref().unwrap().people.is_empty());
        assert!(save_in(&p, "club", &e, &[Tool::Light]).is_err());
        favourite_in(&p, "Lift", true).unwrap();
        let names: Vec<String> = list_in(&p).into_iter().map(|i| i.name).collect();
        assert_eq!(
            names,
            ["Club", "Club soft", "Golden hour", "Golden hour – into the sun", "Golden hour – sun behind you", "Natural", "Lift", "Warm"]
        );
        rename_in(&p, "warm", "Golden").unwrap();
        assert!(find_in(&p, "golden").is_some() && find_in(&p, "Warm").is_none());
        assert!(rename_in(&p, "Golden", "lift").is_err(), "taken");
        delete_in(&p, "Golden").unwrap();
        assert_eq!(read(&p).len(), 1);
        std::fs::write(&p, br#"{"version":99,"looks":[]}"#).unwrap();
        assert!(read(&p).is_empty());
    }

    /// The Amount: 0% is the edit before, 100% the look, 50% half of each change, 200% twice it held
    /// in range; the lift scales with it.
    #[test]
    fn amount_scales_the_change() {
        let before = Edit { exposure: 0.5, blacks: -10.0, ..Edit::default() };
        let mut made = Edit { exposure: 1.0, blacks: -70.0, mist: 40.0, ..Edit::default() };
        let ring = super::super::grade::Ellipse { cx: 0.5, cy: 0.5, rx: 0.3, ry: 0.3, feather: 0.4, angle: 0.0 };
        made.mask = Some(super::super::grade::Mask { ev: 2.0, ellipses: vec![ring], ..Default::default() });
        assert_eq!(amount(&before, &made, 0.0), before);
        assert_eq!(amount(&before, &made, 100.0), made);
        let half = amount(&before, &made, 50.0);
        assert!((half.exposure - 0.75).abs() < 1e-5 && (half.blacks + 40.0).abs() < 1e-4 && (half.mist - 20.0).abs() < 1e-4, "{half:?}");
        assert!((half.mask.as_ref().unwrap().ev - 1.0).abs() < 1e-5);
        let twice = amount(&before, &made, 200.0);
        assert!((twice.blacks + 100.0).abs() < 1e-4, "held in range: {}", twice.blacks);
        assert!((twice.exposure - 1.5).abs() < 1e-5);
    }
}
