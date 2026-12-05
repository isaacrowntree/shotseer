//! `shotseer lens add-profile|profiles|remove-profile`: lens profiles the owner supplies (Adobe
//! `.lcp` files, as lens makers ship them for lenses lensfun doesn't know). Kept as Shotseer's own
//! copies in its data folder; a matching one comes before the file's own data and lensfun
//! (ADR 0016 addendum).

use crate::cli::out::{self, Code, fail, fail_hint, say};
use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::lens::lcp;
use std::path::{Path, PathBuf};

/// One lens profile in a file.
#[derive(Serialize, JsonSchema, Clone)]
pub struct ProfileOut {
    /// For people ("Viltrox 26mm F2.8 FE").
    pub name: String,
    /// The lens name photos are matched on (EXIF LensModel).
    pub lens: String,
    /// The camera it was calibrated on, if it says ("SONY ILCE-7M5"). Photos from another body of
    /// the same sensor format use it too, after any profile made on their own body.
    pub camera: Option<String>,
    /// For raw files (true), or for the camera's own JPEGs and previews (false).
    pub raw: bool,
    /// Sensor format factor (1 = full frame).
    pub crop: f64,
    /// Calibrations in it.
    pub calibrations: usize,
    /// Focal lengths calibrated, mm (min, max).
    pub focal: (f64, f64),
    /// f-numbers calibrated (vignetting).
    pub apertures: Vec<f64>,
    /// What it can correct: "distortion", "chromatic aberration", "vignetting".
    pub corrects: Vec<String>,
    /// What in it Shotseer doesn't use ("fisheye model", "tangential distortion").
    pub skipped: Vec<String>,
}

/// One profile file in Shotseer's folder.
#[derive(Serialize, JsonSchema, Clone)]
pub struct ProfileFileOut {
    /// Shotseer's copy.
    pub file: PathBuf,
    pub profiles: Vec<ProfileOut>,
}

/// `lens profiles`.
#[derive(Serialize, JsonSchema)]
pub struct ProfilesOut {
    /// In order (numbered from 1 by `profiles` and `remove-profile`).
    pub files: Vec<ProfileFileOut>,
    /// Where Shotseer keeps them.
    pub folder: PathBuf,
}

/// `lens add-profile`.
#[derive(Serialize, JsonSchema)]
pub struct AddProfileOut {
    /// The file added (in a dry run: where it would go).
    pub added: ProfileFileOut,
    /// The same file was already there: nothing copied.
    pub already: bool,
    pub dry_run: bool,
}

/// `lens remove-profile`.
#[derive(Serialize, JsonSchema)]
pub struct RemoveProfileOut {
    pub removed: ProfileFileOut,
    /// Every file left.
    pub files: Vec<ProfileFileOut>,
    pub dry_run: bool,
}

fn profile_out(p: &lcp::Profile) -> ProfileOut {
    let focals = p.entries.iter().map(|e| e.focal);
    let focal = (focals.clone().fold(f64::INFINITY, f64::min), focals.fold(0.0, f64::max));
    let mut apertures: Vec<f64> =
        p.entries.iter().filter(|e| e.vignette.is_some()).filter_map(|e| e.aperture).map(|a| (a * 10.0).round() / 10.0).collect();
    apertures.sort_by(f64::total_cmp);
    apertures.dedup();
    let mut corrects = vec![];
    if p.entries.iter().any(|e| e.dist.is_some()) {
        corrects.push("distortion".to_string());
    }
    if p.entries.iter().any(|e| e.red.is_some() && e.blue.is_some()) {
        corrects.push("chromatic aberration".to_string());
    }
    if p.entries.iter().any(|e| e.vignette.is_some()) {
        corrects.push("vignetting".to_string());
    }
    ProfileOut {
        name: p.name.clone(),
        lens: p.lens.clone(),
        camera: match (&p.make, &p.model) {
            (Some(mk), Some(md)) => Some(format!("{mk} {md}")),
            (None, Some(md)) => Some(md.clone()),
            _ => None,
        },
        raw: p.raw,
        crop: p.crop,
        calibrations: p.entries.len(),
        focal,
        apertures,
        corrects,
        skipped: p.skipped.clone(),
    }
}

fn file_out(file: &Path, profiles: &[lcp::Profile]) -> ProfileFileOut {
    ProfileFileOut { file: file.to_path_buf(), profiles: profiles.iter().map(profile_out).collect() }
}

fn describe(p: &ProfileOut) -> String {
    let focal =
        if (p.focal.1 - p.focal.0).abs() < 0.05 { format!("{} mm", p.focal.0) } else { format!("{}–{} mm", p.focal.0, p.focal.1) };
    let mut s = format!(
        "{} ({} files{}), {focal}, {} calibration{}: {}",
        p.name,
        if p.raw { "raw" } else { "JPEG" },
        p.camera.as_ref().map(|c| format!(", made on a {c}")).unwrap_or_default(),
        p.calibrations,
        if p.calibrations == 1 { "" } else { "s" },
        p.corrects.join(", ")
    );
    if !p.skipped.is_empty() {
        s += &format!(" (not used: {})", p.skipped.join(", "));
    }
    s
}

fn listing(dir: &Path) -> Vec<ProfileFileOut> {
    lcp::load_dir(dir).iter().map(|s| file_out(&s.file, &s.profiles)).collect()
}

pub fn profiles() -> Result<()> {
    let dir = lcp::profiles_dir();
    let files = listing(&dir);
    if files.is_empty() {
        say!("No lens profiles of yours: `shotseer lens add-profile \"Lens.lcp\"` adds one (an Adobe .lcp from the lens maker).");
    }
    for (i, f) in files.iter().enumerate() {
        say!("{}. {}", i + 1, f.file.file_name().unwrap_or_default().to_string_lossy());
        for p in &f.profiles {
            say!("    {}", describe(p));
        }
    }
    if out::json() {
        out::emit("lens profiles", &ProfilesOut { files, folder: dir })?;
    }
    Ok(())
}

pub fn add_profile(file: &Path, dry_run: bool) -> Result<()> {
    if !file.is_file() {
        return Err(fail(Code::NotFound, format!("{} isn't there", file.display())));
    }
    let dir = lcp::profiles_dir();
    let a = lcp::add(file, &dir, dry_run).map_err(|e| fail(Code::Usage, format!("{}: {e}", file.display())))?;
    let added = file_out(&a.file, &a.profiles);
    let names = added.profiles.iter().map(describe).collect::<Vec<_>>().join("; ");
    if a.already {
        say!("Already added: {names}.");
    } else if dry_run {
        say!("Would add {names}. Nothing changed.");
    } else {
        say!("Added {names}.");
    }
    if out::json() {
        out::emit("lens add-profile", &AddProfileOut { added, already: a.already, dry_run })?;
    }
    Ok(())
}

pub fn remove_profile(which: &str, dry_run: bool, yes: bool) -> Result<()> {
    let dir = lcp::profiles_dir();
    let stored = lcp::load_dir(&dir);
    let s = lcp::find_stored(&stored, which).ok_or_else(|| {
        fail_hint(Code::NotFound, format!("No lens profile file is called or numbered {which:?}."), "`shotseer lens profiles` lists them.")
    })?;
    let removed = file_out(&s.file, &s.profiles);
    let name = s.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if dry_run {
        say!("Would remove the lens profile {name}. Nothing changed.");
    } else {
        out::confirm(&format!("Remove the lens profile {name}?"), yes)?;
        std::fs::remove_file(&s.file)?;
        say!("Removed the lens profile {name}.");
    }
    if out::json() {
        out::emit("lens remove-profile", &RemoveProfileOut { removed, files: listing(&dir), dry_run })?;
    }
    Ok(())
}
