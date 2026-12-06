//! Finding camera cards and the media on them.

use crate::media::{Item, Kind};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Is `root` the top of a Sony camera card? (`DCIM/NNNMSDCF` or `M4ROOT` / `PRIVATE/M4ROOT`.)
pub fn is_sony_card(root: &Path) -> bool {
    let has_msdcf = std::fs::read_dir(root.join("DCIM"))
        .map(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().to_ascii_uppercase();
                n.len() == 8 && n.ends_with("MSDCF") && n[..3].chars().all(|c| c.is_ascii_digit())
            })
        })
        .unwrap_or(false);
    has_msdcf || root.join("M4ROOT").is_dir() || root.join("PRIVATE/M4ROOT").is_dir()
}

/// A camera's DCIM layout: DCF folders (100MSDCF, 100CANON, 100GOPRO, 100MEDIA…) or DJI's (DJI_001).
/// Stricter than "has a DCIM folder", so a fixed drive that merely holds a DCIM dump isn't a card.
pub fn has_camera_dcim(root: &Path) -> bool {
    std::fs::read_dir(root.join("DCIM"))
        .map(|rd| {
            rd.flatten().filter(|e| e.path().is_dir()).any(|e| {
                let n = e.file_name().to_string_lossy().to_ascii_uppercase();
                (n.len() == 8
                    && n[..3].chars().all(|c| c.is_ascii_digit())
                    && n[3..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                    || (n.starts_with("DJI_") && n[4..].chars().all(|c| c.is_ascii_digit()))
            })
        })
        .unwrap_or(false)
}

/// Card makers by what their DCIM folder names contain, or a folder of their own at the card's root:
/// the first row that matches names the card. Sony is told apart first by its own layout ([`is_sony_card`]).
const BRANDS: &[(&str, &[&str], &[&str])] = &[
    ("DJI", &["DJI"], &["MISC/THM"]),
    ("GoPro", &["GOPRO"], &[]),
    ("Canon", &["CANON"], &[]),
    ("Nikon", &["NIKON", "NCZ_"], &[]),
    ("iPhone", &["APPLE"], &[]),
];

/// What made this card, for labels: "Sony", "DJI", "GoPro"… or "Camera".
pub fn card_brand(root: &Path) -> &'static str {
    if is_sony_card(root) {
        return "Sony";
    }
    let names: Vec<String> = std::fs::read_dir(root.join("DCIM"))
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_ascii_uppercase()).collect())
        .unwrap_or_default();
    BRANDS
        .iter()
        .find(|(_, marks, dirs)| marks.iter().any(|m| names.iter().any(|n| n.contains(m))) || dirs.iter().any(|d| root.join(d).is_dir()))
        .map_or("Camera", |(brand, _, _)| brand)
}

/// Every camera card currently mounted (Sony, DJI, GoPro, phones in mass-storage mode…).
/// Honours `SHOTSEER_CARD_ROOTS` like [`find_sony_cards`].
pub fn find_cards() -> Vec<PathBuf> {
    let roots = match std::env::var("SHOTSEER_CARD_ROOTS") {
        Ok(v) if !v.is_empty() => v.split(';').filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        _ => candidate_roots(),
    };
    roots.into_iter().filter(|r| is_sony_card(r) || has_camera_dcim(r)).collect()
}

/// Any card-like root (has a DCIM folder) — used when a path is given explicitly.
pub fn is_camera_card(root: &Path) -> bool {
    is_sony_card(root) || root.join("DCIM").is_dir()
}

/// Mounted volumes that could be cards, per platform.
pub fn candidate_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        // SAFETY: GetLogicalDrives takes no arguments.
        let mask = unsafe { GetLogicalDrives() };
        (2..26u32) // skip A:/B:
            .filter(|i| mask & (1 << i) != 0)
            .filter_map(|i| {
                let letter = (b'A' + i as u8) as char;
                let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
                // SAFETY: `root` is a NUL-terminated UTF-16 path alive for the call.
                let ty = unsafe { GetDriveTypeW(root.as_ptr()) };
                // 2 = removable, 3 = fixed (many USB readers report fixed). Skip network/cd/ram.
                (ty == 2 || ty == 3).then(|| PathBuf::from(format!("{letter}:\\")))
            })
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        mac_volumes()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let user = std::env::var("USER").unwrap_or_default();
        let parents =
            ["/Volumes".to_string(), format!("/media/{user}"), format!("/run/media/{user}"), "/media".to_string(), "/mnt".to_string()];
        let mut out = Vec::new();
        for p in parents {
            if let Ok(rd) = std::fs::read_dir(&p) {
                // Not the startup disk (/Volumes/Macintosh HD is a link to /), hidden mounts, or
                // network shares (a sleeping server would stall every card check).
                out.extend(
                    rd.flatten()
                        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                        .map(|e| e.path())
                        .filter(|p| local_removable_candidate(p)),
                );
            }
        }
        out
    }
}

/// macOS: local volumes mounted under /Volumes, from the kernel's mount table. `MNT_NOWAIT`
/// returns the cached table without asking any file system (a sleeping network share can't
/// stall it), and network shares are dropped before anything touches them.
#[cfg(target_os = "macos")]
fn mac_volumes() -> Vec<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;
    let mut buf: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: getmntinfo points `buf` at a table of `n` entries it owns (valid until the next call
    // on this thread); we only read it, straight away.
    let n = unsafe { libc::getmntinfo(&mut buf, libc::MNT_NOWAIT) };
    if n <= 0 || buf.is_null() {
        return vec![];
    }
    // SAFETY: getmntinfo returned `n` statfs records at `buf` (checked non-null), valid until the next call on this thread.
    let mounts = unsafe { std::slice::from_raw_parts(buf, n as usize) };
    let mut out = Vec::new();
    for m in mounts {
        if m.f_flags & libc::MNT_LOCAL as u32 == 0 {
            continue; // network share
        }
        // SAFETY: f_mntonname is a NUL-terminated C string inside the record.
        let on = unsafe { CStr::from_ptr(m.f_mntonname.as_ptr()) }.to_bytes();
        let p = PathBuf::from(std::ffi::OsStr::from_bytes(on));
        // Not the startup disk ("/"), only direct children of /Volumes, no hidden mounts.
        if p == Path::new("/") || p.parent() != Some(Path::new("/Volumes")) {
            continue;
        }
        if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            continue;
        }
        out.push(p);
    }
    out.sort();
    out.dedup();
    out
}

/// A mounted volume worth checking for a camera card: not the startup disk.
#[cfg(not(any(windows, target_os = "macos")))]
fn local_removable_candidate(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let root_dev = std::fs::metadata("/").map(|m| m.dev()).ok();
    // The system disk itself (or a plain folder on it).
    std::fs::metadata(p).map(|m| m.dev()).ok() != root_dev
}

/// All Sony cards currently mounted.
///
/// `SHOTSEER_CARD_ROOTS` (paths separated by `;`) limits detection to those
/// roots, which keeps tests away from real cards that happen to be inserted.
pub fn find_sony_cards() -> Vec<PathBuf> {
    let roots = match std::env::var("SHOTSEER_CARD_ROOTS") {
        Ok(v) if !v.is_empty() => v.split(';').filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        _ => candidate_roots(),
    };
    roots.into_iter().filter(|r| is_sony_card(r)).collect()
}

/// Every photo and video under a source.
///
/// For a card root this looks in `DCIM/` and `[PRIVATE/]M4ROOT/CLIP/`; for any
/// other folder it walks everything below it.
///
/// On a card, files are grouped into shots by their place on the card (`dcim/100msdcf/dsc00001`),
/// not the card's mount point, so two cards scanned together (a Sony body writing RAW to slot 1
/// and JPEG to slot 2) still pair each RAW with its JPEG.
pub fn scan(root: &Path) -> Vec<Item> {
    let mut items = scan_with(root, true);
    if is_camera_card(root) {
        for i in &mut items {
            let stem = i.group.rsplit('/').next().unwrap_or_default().to_string();
            let dir = i
                .path
                .parent()
                .and_then(|d| d.strip_prefix(root).ok())
                .map(|d| d.to_string_lossy().replace('\\', "/").to_ascii_lowercase());
            if let Some(dir) = dir {
                let dir = dir.strip_prefix("private/").unwrap_or(&dir);
                i.group = format!("{dir}/{stem}");
            }
        }
    }
    items
}

/// Like [`scan`]; with `recursive = false` only files directly inside a
/// non-card folder are taken (so curated subfolders like `Export/` stay put).
pub fn scan_with(root: &Path, recursive: bool) -> Vec<Item> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if is_camera_card(root) {
        dirs.push(root.join("DCIM"));
        dirs.push(root.join("M4ROOT/CLIP"));
        dirs.push(root.join("PRIVATE/M4ROOT/CLIP"));
        dirs.push(root.join("PRIVATE/AVCHD/BDMV/STREAM")); // older Sony / Panasonic AVCHD clips (.MTS)
    } else {
        dirs.push(root.to_path_buf());
    }
    let mut items: Vec<Item> = dirs
        .iter()
        .filter(|d| d.is_dir())
        .flat_map(|d| {
            WalkDir::new(d)
                .max_depth(if recursive || is_camera_card(root) { usize::MAX } else { 1 })
                .into_iter()
                .filter_entry(|e| !crate::library::skip_dir(e))
                .flatten()
        })
        .filter(|e| e.file_type().is_file())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| Item::from_path(e.path()))
        // An XML only counts as a sidecar when its clip is present.
        .filter(|i| i.kind != Kind::Sidecar || is_clip_sidecar(&i.path))
        .collect();
    unify_group_times(&mut items);
    items.sort_by(|a, b| a.taken.cmp(&b.taken).then(a.name.cmp(&b.name)));
    items
}

/// A RAW and its JPEG must land in the same folder: give the whole group the
/// best-known shot time (EXIF beats mtime; RAW beats JPEG).
fn unify_group_times(items: &mut [Item]) {
    use std::collections::HashMap;
    let mut best: HashMap<String, (u8, chrono::NaiveDateTime)> = HashMap::new();
    for i in items.iter() {
        let rank = (i.taken_exact as u8) * 2 + (i.kind == Kind::Raw) as u8;
        let e = best.entry(i.group.clone()).or_insert((rank, i.taken));
        if rank > e.0 {
            *e = (rank, i.taken);
        }
    }
    for i in items.iter_mut() {
        i.taken = best[&i.group].1;
    }
}

fn is_clip_sidecar(xml: &Path) -> bool {
    let Some(stem) = xml.file_stem().map(|s| s.to_string_lossy().to_string()) else { return false };
    if stem.len() < 4 {
        return false;
    }
    // "C0001M01" → "C0001" (by characters: a non-ASCII name must not split a character).
    let Some(clip) = stem.char_indices().rev().nth(2).map(|(i, _)| &stem[..i]) else { return false };
    let dir = xml.parent().unwrap_or(Path::new("."));
    ["MP4", "mp4", "MOV", "mov"].iter().any(|e| dir.join(format!("{clip}.{e}")).is_file())
}

// ---------- which card is this (stream SAFE-CARD, J2-01) ----------

/// A card's identity, whatever path it mounts at: the volume's own id (DiskArbitration's volume
/// UUID on a Mac, the volume serial number on Windows, the file system UUID on Linux) plus the
/// root folder's own id (inode; on Windows its creation time). A card taken out and put back is the
/// same card; card B in the same reader (same drive letter, `/Volumes/Untitled` again) is not.
/// The second part tells folders apart that stand in for cards on one disk (tests, `subst`).
pub fn volume_id(root: &Path) -> Option<String> {
    let md = std::fs::metadata(root).ok().filter(|m| m.is_dir())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        #[cfg(target_os = "macos")]
        let vol = crate::apple::volumes::volume_uuid(root);
        #[cfg(not(target_os = "macos"))]
        let vol = fs_uuid(md.dev());
        Some(format!("{}:{}", vol.unwrap_or_else(|| format!("dev{}", md.dev())), md.ino()))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
        let drive: Vec<u16> = volume_root(root).as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
        let mut serial = 0u32;
        // SAFETY: a NUL-terminated path; the other out-parameters may be null.
        let ok = unsafe {
            GetVolumeInformationW(
                drive.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        } != 0;
        let created = md.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
        ok.then(|| format!("{serial:08X}:{created}"))
    }
}

/// Windows: the drive a path is on (`S:\`).
#[cfg(windows)]
fn volume_root(p: &Path) -> PathBuf {
    p.ancestors().last().map(Path::to_path_buf).unwrap_or_else(|| p.to_path_buf())
}

/// Linux: the UUID of the file system on device `dev` (`/dev/disk/by-uuid`), if udev lists it.
#[cfg(all(unix, not(target_os = "macos")))]
fn fs_uuid(dev: u64) -> Option<String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    std::fs::read_dir("/dev/disk/by-uuid").ok()?.flatten().find_map(|e| {
        let md = std::fs::metadata(e.path()).ok()?; // follows the link to /dev/sdX1
        (md.file_type().is_block_device() && md.rdev() == dev).then(|| e.file_name().to_string_lossy().into_owned())
    })
}

/// What the system calls the volume a card is on: `S:` on Windows, the volume's name elsewhere
/// (`Untitled`, `SONY`), for labels like "Sony card (Untitled)" (D10, M10).
pub fn volume_name(root: &Path) -> String {
    let s = root.display().to_string();
    let t = s.trim_end_matches(['\\', '/']);
    if cfg!(windows) || (t.len() == 2 && t.ends_with(':')) {
        return t.to_string();
    }
    Path::new(t).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| t.to_string())
}

// ---------- everything else on the card (J2-04, J11-10) ----------

/// A file on a card that an import doesn't bring in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    pub size: u64,
    /// Which group it's listed under: "proxy", "audio", "unreadable", or "ext:<EXT>".
    pub group: String,
}

/// Is this (lowercased, `/`-separated, relative to the card) a file the camera or the computer
/// keeps for itself: thumbnails, databases, indexes, Spotlight/Trash folders? Those are never
/// listed. Anything not known here is listed: a format that loses nothing to an extra line.
fn system_file(rel: &str) -> bool {
    let rel = rel.strip_prefix("private/").unwrap_or(rel);
    let parts: Vec<&str> = rel.split('/').collect();
    let name = parts.last().copied().unwrap_or_default();
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
    if parts.iter().any(|p| p.starts_with('.')) || name.eq_ignore_ascii_case("thumbs.db") || name == "desktop.ini" {
        return true; // hidden: .Spotlight-V100, .fseventsd, .Trashes, ._ files, .DS_Store
    }
    let top = parts[0];
    if matches!(top, "system volume information" | "$recycle.bin" | "misc" | "avf_info" | "sony" | "avchd")
        && !(top == "avchd" && rel.starts_with("avchd/bdmv/stream/"))
    {
        return true; // Windows' own; DJI/Canon MISC (thumbnails, indexes, logs); Sony's databases; AVCHD indexes
    }
    if top == "m4root" {
        let second = parts.get(1).copied().unwrap_or_default();
        // MEDIAPRO.XML, STATUS.BIN, CUEUP.XML… (files right in M4ROOT), thumbnails, settings.
        return (parts.len() == 2 && !ext.is_empty()) || matches!(second, "thmbnl" | "general" | "take");
    }
    if top == "dcim" {
        // Camera thumbnails and catalogues beside the photos (GoPro/Canon .THM, Canon .CTG, Nikon .DSC).
        return matches!(ext, "thm" | "ctg" | "dsc" | "bdm" | "cpi" | "mpl" | "ind");
    }
    parts.len() == 1 && matches!(ext, "dsc" | "ind" | "bin" | "inf") // NIKON001.DSC, index files at the top
}

/// Which group a leftover file is listed under.
fn leftover_group(rel: &str) -> String {
    let rel = rel.strip_prefix("private/").unwrap_or(rel);
    let ext = Path::new(rel).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if rel.starts_with("m4root/sub/") || matches!(ext.as_str(), "lrf" | "lrv") {
        "proxy".into() // Sony's proxy clips, DJI's .LRF and GoPro's .LRV low-res copies
    } else if matches!(ext.as_str(), "wav" | "mp3" | "m4a" | "aac" | "bwf") {
        "audio".into() // voice memos, mic tracks
    } else {
        format!("ext:{}", ext.to_ascii_uppercase())
    }
}

/// Everything on a camera card that an import of `imported` (the files [`scan`] found) leaves
/// behind, except the camera's and the computer's own housekeeping: other formats (WAV, MXF,
/// BRAW, GPR…), proxies, files outside the folders Shotseer imports from, and files or folders
/// that can't be read. A card that isn't a camera card (any folder) has none: formatting it
/// isn't the question there.
pub fn leftovers(root: &Path, imported: &std::collections::HashSet<PathBuf>) -> Vec<Leftover> {
    if !is_camera_card(root) {
        return vec![];
    }
    let rel_of = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let mut out = vec![];
    // Housekeeping folders aren't walked at all (macOS's .Trashes can't even be read), except the
    // way down to AVCHD's clips.
    let walk = WalkDir::new(root).min_depth(1).into_iter().filter_entry(|e| {
        let rel = rel_of(e.path());
        let way_to_clips = e.file_type().is_dir() && "avchd/bdmv/stream".starts_with(rel.strip_prefix("private/").unwrap_or(&rel));
        !system_file(&rel) || way_to_clips
    });
    for e in walk {
        let e = match e {
            Ok(e) => e,
            Err(err) => {
                // A folder (or file) that can't be read: whatever is in it is only on the card.
                let p = err.path().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf());
                out.push(Leftover { path: p, size: 0, group: "unreadable".into() });
                continue;
            }
        };
        if e.file_type().is_dir() {
            continue;
        }
        let p = e.path();
        let rel = rel_of(p);
        if system_file(&rel) || imported.contains(p) {
            continue;
        }
        let size = e.metadata().map(|m| m.len()).ok();
        let readable = size.is_some() && std::fs::File::open(p).is_ok();
        let group = if readable { leftover_group(&rel) } else { "unreadable".into() };
        out.push(Leftover { path: p.to_path_buf(), size: size.unwrap_or(0), group });
    }
    out.sort_by(|a, b| a.group.cmp(&b.group).then(a.path.cmp(&b.path)));
    out
}

#[cfg(test)]
mod safe_card_tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_card_is_named_by_its_folders() {
        let t = tempfile::tempdir().unwrap();
        let card = |name: &str, dirs: &[&str]| {
            let root = t.path().join(name);
            for d in dirs {
                std::fs::create_dir_all(root.join(d)).unwrap();
            }
            card_brand(&root)
        };
        assert_eq!(card("a", &["DCIM/DJI_001"]), "DJI");
        assert_eq!(card("b", &["DCIM/100MEDIA", "MISC/THM"]), "DJI");
        assert_eq!(card("c", &["DCIM/100GOPRO"]), "GoPro");
        assert_eq!(card("d", &["DCIM/100CANON"]), "Canon");
        assert_eq!(card("e", &["DCIM/100NCZ_6"]), "Nikon");
        assert_eq!(card("f", &["DCIM/100APPLE"]), "iPhone");
        assert_eq!(card("g", &["DCIM/100MEDIA"]), "Camera");
    }

    #[test]
    fn a_card_is_known_by_its_volume_not_its_path() {
        let t = tempfile::tempdir().unwrap();
        let slot = t.path().join("SONY");
        crate::testkit::Card::new(&slot).shot("DSC00001", "2026:11:08 12:00:00", true, "a");
        let a = volume_id(&slot).expect("an id for card A");
        // Taken out and put back (the same card): the same id.
        std::fs::rename(&slot, t.path().join("out")).unwrap();
        assert_eq!(volume_id(&slot), None, "no card, no id");
        std::fs::rename(t.path().join("out"), &slot).unwrap();
        assert_eq!(volume_id(&slot).as_deref(), Some(a.as_str()), "card A again");
        // Card B in the same slot: a different id at the same path.
        std::fs::rename(&slot, t.path().join("card-a")).unwrap();
        crate::testkit::Card::new(&slot).shot("DSC00001", "2026:11:08 12:00:00", true, "b");
        assert_ne!(volume_id(&slot).unwrap(), a, "card B isn't card A");
        // A Mac or Linux card is named by its mount folder; Windows names a card by its drive letter
        // (a folder like this test's is shown whole there).
        if !cfg!(windows) {
            assert_eq!(volume_name(&slot), "SONY");
        }
    }

    #[test]
    fn every_file_on_the_card_is_accounted_for() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("card");
        let c = crate::testkit::Card::new(&root);
        c.shot("DSC00001", "2026:11:08 12:00:00", true, "a").clip("C0001", "2026-11-08T13:00:00+10:00", "v");
        let w = |rel: &str, bytes: &[u8]| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        // Housekeeping that's never listed.
        w("M4ROOT/MEDIAPRO.XML", b"<x/>");
        w("M4ROOT/STATUS.BIN", b"0");
        w(".Spotlight-V100/Store-V2/x", b"0");
        w("MISC/THM/100/DJI_0001.THM", b"0");
        w("DCIM/100GOPRO/GOPR0001.THM", b"0");
        // What formatting would lose.
        w("PRIVATE/M4ROOT/SUB/C0001S03.MP4", &[0; 300]); // a Sony proxy
        w("DCIM/100MEDIA/DJI_0001.LRF", &[0; 200]); // a DJI low-res copy
        w("DCIM/100MSDCF/DSC00001.WAV", &[0; 1000]); // a voice memo
        w("XDROOT/Clip/0001.MXF", &[0; 4000]);
        w("Blackmagic/A001.braw", &[0; 5000]);
        let imported: HashSet<PathBuf> = scan(&root).into_iter().map(|i| i.path).collect();
        assert_eq!(imported.len(), 4, "ARW, JPG, MP4, XML");
        let left = leftovers(&root, &imported);
        let got: Vec<(String, String, u64)> = left
            .iter()
            .map(|l| (l.group.clone(), l.path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"), l.size))
            .collect();
        assert_eq!(
            got,
            vec![
                ("audio".into(), "DCIM/100MSDCF/DSC00001.WAV".into(), 1000),
                ("ext:BRAW".into(), "Blackmagic/A001.braw".into(), 5000),
                ("ext:MXF".into(), "XDROOT/Clip/0001.MXF".into(), 4000),
                ("proxy".into(), "DCIM/100MEDIA/DJI_0001.LRF".into(), 200),
                ("proxy".into(), "PRIVATE/M4ROOT/SUB/C0001S03.MP4".into(), 300),
            ]
        );
        // A folder that can't be read is listed, not skipped.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = root.join("DCIM/101MSDCF");
            std::fs::create_dir_all(&locked).unwrap();
            std::fs::write(locked.join("DSC00099.ARW"), b"x").unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            let readable_anyway = std::fs::read_dir(&locked).is_ok(); // running as root
            let left = leftovers(&root, &imported);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            if readable_anyway {
                assert!(left.iter().any(|l| l.path.ends_with("DSC00099.ARW")), "a readable folder's file is listed: {left:?}");
            } else {
                assert!(left.iter().any(|l| l.group == "unreadable" && l.path == locked), "{left:?}");
            }
        }
        // Not a camera card (any folder): nothing to format, nothing listed.
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("notes.txt"), b"x").unwrap();
        assert!(leftovers(&folder, &HashSet::new()).is_empty());
    }
}
