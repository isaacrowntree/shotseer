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
    #[cfg(not(windows))]
    {
        let user = std::env::var("USER").unwrap_or_default();
        let parents = [
            "/Volumes".to_string(),
            format!("/media/{user}"),
            format!("/run/media/{user}"),
            "/media".to_string(),
            "/mnt".to_string(),
        ];
        let mut out = Vec::new();
        for p in parents {
            if let Ok(rd) = std::fs::read_dir(&p) {
                out.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
        out
    }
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
pub fn scan(root: &Path) -> Vec<Item> {
    scan_with(root, true)
}

/// Like [`scan`]; with `recursive = false` only files directly inside a
/// non-card folder are taken (so curated subfolders like `Export/` stay put).
pub fn scan_with(root: &Path, recursive: bool) -> Vec<Item> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if is_camera_card(root) {
        dirs.push(root.join("DCIM"));
        dirs.push(root.join("M4ROOT/CLIP"));
        dirs.push(root.join("PRIVATE/M4ROOT/CLIP"));
    } else {
        dirs.push(root.to_path_buf());
    }
    let mut items: Vec<Item> = dirs
        .iter()
        .filter(|d| d.is_dir())
        .flat_map(|d| WalkDir::new(d).max_depth(if recursive || is_camera_card(root) { usize::MAX } else { 1 }).into_iter().flatten())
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
    let clip = &stem[..stem.len() - 3];
    let dir = xml.parent().unwrap_or(Path::new("."));
    ["MP4", "mp4", "MOV", "mov"].iter().any(|e| dir.join(format!("{clip}.{e}")).is_file())
}
