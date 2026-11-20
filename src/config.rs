use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Preset for one kind of media. Every field can be overridden per import;
/// an override is remembered, so "last place used" is always the default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    /// Import this kind at all.
    pub enabled: bool,
    /// Where it goes. `None` until first chosen (the tray asks).
    pub dest: Option<PathBuf>,
    /// Folder template under dest. Tokens: {year} {month} {day} {date} (= YYYY-MM-DD).
    /// You may rename the last folder (e.g. "2026-11-08 Fiesta del Sol"):
    /// later imports for that day find and reuse it.
    pub layout: String,
    /// Photos: keep the camera JPEG/HEIF next to its RAW (lone JPEGs are always kept).
    /// Videos: keep Sony XML sidecars (metadata used by Catalyst / Resolve / Premiere).
    pub keep_companions: bool,
    /// Optional second copy: a mirror of the same day folders on another drive.
    pub backup: Option<PathBuf>,
}

impl Default for Preset {
    fn default() -> Self {
        Self { enabled: true, dest: None, layout: "{year}/{date}".into(), keep_companions: true, backup: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub photos: Preset,
    pub videos: Preset,
    /// Shots before this hour count as the previous day, so a night shoot that
    /// runs past midnight stays in one folder.
    pub day_starts_at_hour: u32,
    /// Ask "are you sure?" before every import.
    pub confirm: bool,
    /// Re-read every copy (and backup) and compare checksums with the card.
    pub verify: bool,
    /// Eject the card after an import that copied and verified cleanly.
    pub eject: bool,
    /// Where exports live (beside the library). Default: <library>/../Exports.
    pub exports: Option<PathBuf>,
    /// Lightroom Classic catalog to keep in sync when siftshot moves files.
    pub lightroom: Option<PathBuf>,
}

/// Likely Lightroom Classic catalogs: `<drive>:\Lightroom\*.lrcat` and `Pictures\Lightroom\*.lrcat`.
pub fn find_lightroom_catalogs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![];
    if let Some(p) = dirs::picture_dir() {
        dirs.push(p.join("Lightroom"));
    }
    #[cfg(windows)]
    for l in b'C'..=b'Z' {
        dirs.push(PathBuf::from(format!("{}:\\Lightroom", l as char)));
    }
    let mut out = vec![];
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                if n.ends_with(".lrcat") && !n.contains("before-siftshot") {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            photos: Preset::default(),
            videos: Preset::default(),
            day_starts_at_hour: 5,
            confirm: true,
            verify: true,
            eject: false,
            exports: None,
            lightroom: None,
        }
    }
}

impl Settings {
    /// `SIFTSHOT_CONFIG` overrides the location (used by tests and for portable installs).
    pub fn path() -> PathBuf {
        if let Some(p) = std::env::var_os("SIFTSHOT_CONFIG") {
            return PathBuf::from(p);
        }
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("siftshot").join("settings.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
