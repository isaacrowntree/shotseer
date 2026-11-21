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

/// What made this card, for labels: "Sony", "DJI", "GoPro"… or "Camera".
pub fn card_brand(root: &Path) -> &'static str {
    if is_sony_card(root) {
        return "Sony";
    }
    let names: Vec<String> = std::fs::read_dir(root.join("DCIM"))
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_ascii_uppercase()).collect())
        .unwrap_or_default();
    let has = |s: &str| names.iter().any(|n| n.contains(s));
    if has("DJI") || root.join("MISC").join("THM").is_dir() {
        "DJI"
    } else if has("GOPRO") {
        "GoPro"
    } else if has("CANON") {
        "Canon"
    } else if has("NIKON") || has("NCZ_") {
        "Nikon"
    } else if has("APPLE") {
        "iPhone"
    } else {
        "Camera"
    }
}

/// Every camera card currently mounted (Sony, DJI, GoPro, phones in mass-storage mode…).
/// Honours `SIFTSHOT_CARD_ROOTS` like [`find_sony_cards`].
pub fn find_cards() -> Vec<PathBuf> {
    let roots = match std::env::var("SIFTSHOT_CARD_ROOTS") {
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
        let mask = unsafe { GetLogicalDrives() };
        (2..26u32) // skip A:/B:
            .filter(|i| mask & (1 << i) != 0)
            .filter_map(|i| {
                let letter = (b'A' + i as u8) as char;
                let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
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
    let mounts = unsafe { std::slice::from_raw_parts(buf, n as usize) };
    let mut out = Vec::new();
    for m in mounts {
        if m.f_flags & libc::MNT_LOCAL as u32 == 0 {
            continue; // network share
        }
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
/// `SIFTSHOT_CARD_ROOTS` (paths separated by `;`) limits detection to those
/// roots, which keeps tests away from real cards that happen to be inserted.
pub fn find_sony_cards() -> Vec<PathBuf> {
    let roots = match std::env::var("SIFTSHOT_CARD_ROOTS") {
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
