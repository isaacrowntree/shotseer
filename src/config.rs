use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Preset for one kind of media. Every field can be overridden per import;
/// an override is remembered, so "last place used" is always the default.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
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

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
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
    /// Lightroom Classic catalog to keep in sync when shotseer moves files (Settings › Lightroom).
    pub lightroom: Option<PathBuf>,
    /// The user chose "None": never touch a Lightroom catalog, even one found on this computer.
    pub lightroom_none: bool,
    /// Main library / travel machine (see `sync`).
    pub sync: SyncSettings,
    /// Lightroom Classic: write flags and edits into XMP sidecars (see `xmp`).
    pub xmp: XmpSettings,
    /// Shots sent straight from the camera over FTP while shooting (see `tether`).
    pub tether: TetherSettings,
    /// Disk space the thumbnail cache may use, MB (least recently used thumbnails go first; see `thumbs`).
    pub thumb_cache_mb: u64,
    /// Lightroom's one-key shortcuts (P, X, 0–5, G…). Off, they need Alt/⌥ too (WCAG 2.1.4: speech
    /// input and stray key presses can't flag or rate by accident).
    pub single_key_shortcuts: bool,
    /// The window's text size in percent, 100–200 (stream F, WCAG 1.4.4: every size in the UI is relative
    /// to it; the OS's text size doesn't reach a web view on every platform).
    pub text_scale: u16,
    /// People: faces recognised and grouped into persons, as a filter (see `people`). Off until switched on.
    pub people: PeopleSettings,
    /// Publishing to Nexxara (see `publish`): where, and the last choices made in the Publish sheet.
    pub publish: PublishSettings,
    /// The map (ADR 0022): OpenStreetMap tiles under the photos, or the offline outline only.
    pub map: MapSettings,
    /// Your watermarks (Settings › Watermarks, `shotseer watermark`): set once; those that are on go on
    /// every export and publish (several to a photo: a logo bottom left, an event's bottom right).
    pub watermarks: Vec<crate::develop::export::watermark::SavedWatermark>,
    /// Exports, Publish and the Edit view develop raw photos from their sensor data (`rawdev`, ADR
    /// 0023), matched to the camera's colour; off, they start from the JPEG the camera put in the raw.
    pub develop_from_raw: bool,
    /// The phone library (ADR 0024, `mobile`): off until switched on; its Cloudflare zone and name.
    pub mobile: crate::mobile::MobileSettings,
}

/// The map's background (ADR 0022). OpenStreetMap's tiles are on by default (the owner's choice);
/// off, the map draws the bundled coastline outline and asks no server for anything.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, PartialEq)]
#[serde(default)]
pub struct MapSettings {
    /// Fetch map tiles (only those on screen; kept in a local cache).
    pub tiles: bool,
    /// The tile server, `{z}/{x}/{y}` filled in (OpenStreetMap's own unless changed; tests point at a local one).
    pub tile_url: String,
}

/// OpenStreetMap's standard tiles (https://operations.osmfoundation.org/policies/tiles/).
pub const OSM_TILES: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";

impl Default for MapSettings {
    fn default() -> Self {
        MapSettings { tiles: true, tile_url: OSM_TILES.into() }
    }
}

/// Publishing (ADR 0021 §3). The sign-in itself is in the OS keychain, never here.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, PartialEq)]
#[serde(default)]
pub struct PublishSettings {
    /// Nexxara's address (production unless changed; tests point at a local fake).
    pub nexxara_url: String,
    /// What went last time: the original or a rendered JPEG.
    pub send: crate::publish::SendAs,
    /// The metadata ticked last time (people's names are off until ticked).
    pub share: crate::publish::Share,
    /// The edition chosen last time.
    pub last_destination: Option<String>,
    /// Brackets sent to each gallery (by edition id), the last used first (at most 12; stream UICLUB):
    /// offered and preselected by the Publish sheet. The device API doesn't list a gallery's brackets.
    pub brackets: std::collections::BTreeMap<String, Vec<String>>,
}

impl PublishSettings {
    /// Remember `bracket` as the last one sent to `edition`.
    pub fn remember_bracket(&mut self, edition: &str, bracket: &str) {
        let b = bracket.trim();
        if b.is_empty() {
            return;
        }
        let list = self.brackets.entry(edition.to_string()).or_default();
        list.retain(|x| !x.eq_ignore_ascii_case(b));
        list.insert(0, b.to_string());
        list.truncate(12);
    }
}

impl Default for PublishSettings {
    fn default() -> Self {
        PublishSettings {
            nexxara_url: crate::publish::NEXXARA_URL.into(),
            send: crate::publish::SendAs::Original,
            share: crate::publish::Share::default(),
            last_destination: None,
            brackets: Default::default(),
        }
    }
}

/// People (ADR 0018): everything stays on this computer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type, PartialEq)]
#[serde(default)]
pub struct PeopleSettings {
    /// Recognise faces and group them into people. Off by default.
    pub enabled: bool,
    /// The answer to "Do you use shotseer for paid or commercial work?" (None: not asked yet).
    /// No → ArcFace (whose weights are licensed for non-commercial research use); Yes → SFace.
    pub commercial: Option<bool>,
    /// The InsightFace licence summary the user saw and accepted with their answer (its version),
    /// recorded with when: "insightface-models-2024 @ 2026-11-27T10:00:00Z".
    pub arcface_terms: Option<String>,
    /// Write person names into the XMP sidecars as Lightroom keywords (`People|Name`). Off by default.
    pub xmp_names: bool,
    /// Let sync carry faces (boxes, crops, vectors) and person names between the owner's computers
    /// (`photo_state::Carry::sync`; both computers must allow it). Off by default.
    pub sync_names: bool,
}

/// Where tethered shots come from: one source at a time (Settings › Tethering).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TetherSource {
    /// The camera's FTP transfer (Sony: Network → Transfer/Remote → FTP Transfer Func.), over Wi-Fi,
    /// LAN or USB-LAN.
    #[default]
    Ftp,
    /// A camera plugged in over USB (Windows Portable Devices, ImageCaptureCore: `tether::usb`).
    /// While chosen, shotseer holds every camera plugged in open (M17), which keeps Lightroom's or
    /// Capture One's tethering, Photos and Image Capture from it.
    Usb,
    /// A phone running Shutterdrop (iOS, Android), paired once with a code (`tether::phone`).
    Phone,
}

/// Receiving shots as they're taken, from the camera's FTP transfer, a camera on USB (Windows and
/// macOS) or a phone running Shutterdrop: [`TetherSource`].
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct TetherSettings {
    /// Run the receiver whenever shotseer is running.
    pub enabled: bool,
    /// Where shots come from.
    pub source: TetherSource,
    /// The port the camera connects to (the camera's FTP server settings: Port).
    pub port: u16,
    /// The port phones connect to (advertised over Bonjour as `_shutterdrop._tcp`: nothing to type).
    pub phone_port: u16,
    /// The user name and password to enter on the camera. The password is made up on first use.
    pub user: String,
    pub password: String,
    /// The segment new shots are filed into (`<day>/02 Portraits`, see `segments`). `None`: the
    /// day folder itself, as a card import would. Space (or Ctrl/⌘+Shift+T) starts the next one.
    pub segment: Option<crate::segments::Segment>,
    /// The day folder `segment` belongs to (library-relative): a new day starts numbering afresh.
    pub segment_day: Option<String>,
}

impl Default for TetherSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            source: TetherSource::Ftp,
            port: 2121,
            phone_port: crate::tether::phone::DEFAULT_PORT,
            user: "camera".into(),
            password: String::new(),
            segment: None,
            segment_day: None,
        }
    }
}

/// What shotseer writes into the XMP sidecars Lightroom Classic reads (ADR 0005).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct XmpSettings {
    /// Write your flags (pick/reject) and edits into each raw photo's `.xmp` sidecar as you make them.
    pub sidecars: bool,
    /// Also write the AI tags, as keywords under `shotseer` (off by default: they're suggestions).
    pub ai_tags: bool,
    /// A new sidecar for a photo the Lightroom catalog already has (J6-02): Lightroom's Read
    /// Metadata from Files would then replace work that lives only in its catalog.
    pub in_catalog: InCatalog,
}

/// What to do the first time a sidecar would be created for a photo Lightroom already has.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum InCatalog {
    /// Hold the write and ask (the default): the marks stay in Shotseer until the user chooses.
    #[default]
    Ask,
    /// Write anyway (the user has saved Lightroom's metadata to files, or doesn't mind).
    Write,
    /// Only photos Lightroom doesn't have yet get a new sidecar.
    New,
}

impl Default for XmpSettings {
    fn default() -> Self {
        Self { sidecars: true, ai_tags: false, in_catalog: InCatalog::Ask }
    }
}

/// What this computer is in a main-library + travel-machine setup.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Just this computer.
    #[default]
    Standalone,
    /// Holds the one true library; travel machines hand their shots to it on the home network.
    Main,
    /// Imports while away; sends everything to the main library when back home.
    Travel,
}

/// What a travel machine does with its copies once the main library has them (verified).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    /// Free the space (the default), after you confirm.
    #[default]
    Free,
    /// Keep the most recent `keep_days` days, free older ones.
    Recent,
    /// Keep everything (copy only).
    All,
}

/// A paired computer.
#[derive(Debug, Clone, Serialize, Deserialize, Default, specta::Type)]
#[serde(default)]
pub struct Peer {
    pub id: String,
    pub name: String,
    /// Shared secret agreed at pairing (SPAKE2). Never sent over the network: it keys the signatures
    /// on every request and answer.
    pub token: String,
    /// Last address it was reached at ("192.168.1.20:47821"); refreshed by Bonjour.
    pub addr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct SyncSettings {
    pub role: Role,
    /// This computer's display name (its id is [`device_id`], kept beside the settings).
    pub device_name: String,
    /// Travel: the main library it sends to. Main: the travel machines allowed to send.
    pub peers: Vec<Peer>,
    pub keep: Keep,
    pub keep_days: u32,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self { role: Role::Standalone, device_name: hostname(), peers: vec![], keep: Keep::Free, keep_days: 30 }
    }
}

/// A stable random id for this computer, created on first use next to the settings file.
pub fn device_id() -> String {
    let p = Settings::path().with_file_name("device-id");
    if let Ok(s) = std::fs::read_to_string(&p) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(&p, &id);
    id
}

/// This computer's friendly name ("Studio MacBook Pro", "STUDIO-PC").
pub fn hostname() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(o) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output() {
        let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !n.is_empty() {
            return n;
        }
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()))
        .unwrap_or_else(|| "This computer".into())
}

/// The Lightroom Classic catalog to keep in step (renames, tidy-ups, read-back): the one saved in
/// Settings, else the only one found on this computer. `None`: don't touch Lightroom.
pub fn lightroom_catalog(s: &Settings) -> Option<PathBuf> {
    if s.lightroom_none {
        return None;
    }
    if let Some(c) = &s.lightroom {
        return c.is_file().then(|| c.clone());
    }
    // A test instance never goes looking for (and so never touches) a real catalog.
    if std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() || std::env::var_os("SHOTSEER_DUMP_ROOTS").is_some() {
        return None;
    }
    let found = find_lightroom_catalogs();
    (found.len() == 1).then(|| found[0].clone())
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
                if n.ends_with(".lrcat") && !n.contains("before-shotseer") {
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
            lightroom_none: false,
            sync: SyncSettings::default(),
            xmp: XmpSettings::default(),
            tether: TetherSettings::default(),
            thumb_cache_mb: crate::thumbs::DEFAULT_CAP_MB,
            single_key_shortcuts: true,
            text_scale: 100,
            people: PeopleSettings::default(),
            publish: PublishSettings::default(),
            map: MapSettings::default(),
            watermarks: vec![],
            develop_from_raw: true,
            mobile: crate::mobile::MobileSettings::default(),
        }
    }
}

impl Settings {
    /// `SHOTSEER_CONFIG` overrides the location (used by tests and for portable installs).
    pub fn path() -> PathBuf {
        if let Some(p) = std::env::var_os("SHOTSEER_CONFIG") {
            return PathBuf::from(p);
        }
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("shotseer").join("settings.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&Self::path())
    }

    pub fn load_from(p: &std::path::Path) -> Self {
        std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save_to(&self, p: &std::path::Path) -> anyhow::Result<()> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        // Write then rename: a reader (the sync server re-reads settings per request) never sees half a file.
        let tmp = p.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, p)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stream F (J13-04): the text size is 100% unless chosen, and a chosen size is kept.
    #[test]
    fn text_scale_defaults_to_100_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        assert_eq!(Settings::default().text_scale, 100);
        Settings { text_scale: 175, ..Settings::default() }.save_to(&p).unwrap();
        assert_eq!(Settings::load_from(&p).text_scale, 175);
    }

    /// WCAG 2.1.4: single-key shortcuts are on unless switched off, also for a settings file written
    /// before the switch existed; switched off, they stay off.
    #[test]
    fn single_key_shortcuts_default_on_and_round_trip() {
        let old: Settings = serde_json::from_str(r#"{"confirm": false}"#).unwrap();
        assert!(old.single_key_shortcuts);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        Settings { single_key_shortcuts: false, ..Settings::default() }.save_to(&p).unwrap();
        assert!(!Settings::load_from(&p).single_key_shortcuts);
    }

    /// Your watermarks survive a save and a load as they were set (none until set).
    #[test]
    fn watermarks_round_trip() {
        use crate::develop::export::{Corner, watermark::SavedWatermark};
        assert!(Settings::default().watermarks.is_empty());
        let old: Settings = serde_json::from_str(r#"{"confirm": false}"#).unwrap();
        assert!(old.watermarks.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        let list = vec![
            SavedWatermark {
                name: "logo".into(),
                image: dir.path().join("watermarks/ab.png").display().to_string(),
                text: None,
                corner: Corner::BottomLeft,
                size: 0.12,
                opacity: 0.85,
                shadow: true,
                on: true,
            },
            SavedWatermark { name: "Festival".into(), text: Some("Festival".into()), on: false, ..Default::default() },
        ];
        Settings { watermarks: list.clone(), ..Settings::default() }.save_to(&p).unwrap();
        assert_eq!(Settings::load_from(&p).watermarks, list);
    }
}
