//! Adopting a folder that already holds photos as the library (first run, J1-02): what's in it, how
//! its day folders are laid out (so new imports follow the same scheme), camera dumps Tidy can sort
//! later, and the photo folders an existing Lightroom Classic catalog points at.

use crate::media::{Kind, classify};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// What's in a folder someone wants to use as their library.
#[derive(Debug, Clone, Default, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename = "LibraryFound")]
pub struct Found {
    /// Photos (a RAW and its JPEG count once) and clips.
    pub photos: usize,
    pub clips: usize,
    /// Folders that directly hold photos or clips.
    pub folders: usize,
    /// The years seen in dated folder names, oldest and newest.
    pub first_year: Option<String>,
    pub last_year: Option<String>,
    /// The layout new imports should follow (`{year}/{date}`), when most folders agree on one.
    pub layout: Option<String>,
    /// That layout in words ("Year / Date", "Year / Month / Day").
    pub layout_words: Option<String>,
    /// Camera folders (`100MSDCF`, `DCIM`) Tidy up › Old imports can file by day later.
    pub camera_folders: usize,
    /// Already a Shotseer library (it has `.shotseer`): flags, edits and the AI index come with it.
    pub shotseer: bool,
}

/// How deep [`scan`] looks (the library home lists folders 3 deep; one more finds deeper layouts).
const DEPTH: usize = 5;

/// What a folder name is, for working out the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Year,
    /// 01–12 (a month, or a day when it follows one).
    Two,
    /// 2026-11
    YearMonth,
    /// 2026-11-08, optionally named ("2026-11-08 Fiesta").
    Date,
    Other,
}

fn part(name: &str) -> Part {
    let b = name.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    if b.len() == 4 && digits(0..4) && (b[0] == b'1' || b[0] == b'2') {
        Part::Year
    } else if b.len() == 2 && digits(0..2) {
        Part::Two
    } else if b.len() == 7 && digits(0..4) && b[4] == b'-' && digits(5..7) {
        Part::YearMonth
    } else if b.len() >= 10 && digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10) {
        Part::Date
    } else {
        Part::Other
    }
}

/// A day folder's path (relative to the library) as a layout template, if it's a dated one.
fn template(rel: &Path) -> Option<(&'static str, &'static str)> {
    let parts: Vec<Part> = rel.components().map(|c| part(&c.as_os_str().to_string_lossy())).collect();
    use Part::*;
    Some(match parts.as_slice() {
        [Year, Date] => ("{year}/{date}", "Year / Date"),
        [Date] => ("{date}", "Date"),
        [Year, Two, Two] => ("{year}/{month}/{day}", "Year / Month / Day"),
        [Year, Two, Date] => ("{year}/{month}/{date}", "Year / Month / Date"),
        [Year, YearMonth, Date] => ("{year}/{year}-{month}/{date}", "Year / Year-Month / Date"),
        [YearMonth, Date] => ("{year}-{month}/{date}", "Year-Month / Date"),
        _ => return None,
    })
}

/// Look through `root` (a few levels deep, never into Photos libraries or Lightroom previews).
pub fn scan(root: &Path) -> Found {
    let mut f = Found { shotseer: root.join(crate::library::STATE_DIR).is_dir(), ..Default::default() };
    let mut photos: HashSet<(PathBuf, String)> = HashSet::new();
    let mut media_dirs: HashSet<PathBuf> = HashSet::new();
    let walk = WalkDir::new(root).max_depth(DEPTH).into_iter().filter_entry(|e| {
        let n = e.file_name().to_string_lossy();
        e.depth() == 0 || (!n.starts_with('.') && !crate::library::skip_dir(e))
    });
    for e in walk.flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path();
        match classify(p) {
            Some(Kind::Raw | Kind::Jpeg) => {
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                photos.insert((p.parent().unwrap_or(root).to_path_buf(), stem));
            }
            Some(Kind::Video) => f.clips += 1,
            _ => continue,
        }
        if let Some(d) = p.parent() {
            media_dirs.insert(d.to_path_buf());
        }
    }
    f.photos = photos.len();
    f.folders = media_dirs.len();
    let mut years: Vec<String> = vec![];
    let mut votes: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut dated = 0;
    for d in &media_dirs {
        let Ok(rel) = d.strip_prefix(root) else { continue };
        for c in rel.components() {
            let n = c.as_os_str().to_string_lossy();
            if matches!(part(&n), Part::Year | Part::YearMonth | Part::Date) {
                years.push(n[..4].to_string());
                break;
            }
        }
        if let Some(t) = template(rel) {
            *votes.entry(t).or_default() += 1;
            dated += 1;
        }
    }
    years.sort();
    f.first_year = years.first().cloned();
    f.last_year = years.last().cloned();
    // The layout most dated folders use, when it's most of them (a mixed folder keeps the default).
    if let Some((t, n)) = votes.iter().max_by_key(|(_, n)| **n)
        && *n * 10 >= dated * 6
    {
        f.layout = Some(t.0.to_string());
        f.layout_words = Some(t.1.to_string());
    }
    f.camera_folders = crate::merge::find_dumps(&[root.to_path_buf()], &[]).len();
    f
}

/// A Lightroom Classic catalog and the top folders of the photos it holds.
#[derive(Debug, Clone, Serialize, specta::Type, PartialEq, Eq)]
pub struct LightroomLibrary {
    pub catalog: String,
    /// The catalog's name ("Lightroom Catalog").
    pub name: String,
    /// Its photo folders (Lightroom's root folders), most photos first: (folder, photos).
    pub folders: Vec<(String, usize)>,
}

/// The root folders a catalog points at, most files first. Read-only; works while Lightroom has it open.
pub fn lightroom_folders(catalog: &Path) -> anyhow::Result<Vec<(PathBuf, usize)>> {
    let c = rusqlite::Connection::open_with_flags(catalog, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut st = c.prepare(
        "SELECT r.absolutePath, count(f.id_local) FROM AgLibraryRootFolder r
         LEFT JOIN AgLibraryFolder fo ON fo.rootFolder = r.id_local
         LEFT JOIN AgLibraryFile f ON f.folder = fo.id_local
         GROUP BY r.id_local ORDER BY count(f.id_local) DESC, r.absolutePath",
    )?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = vec![];
    for r in rows {
        let (p, n) = r?;
        // Lightroom stores folders with forward slashes and a trailing one ("C:/Photos/").
        let p = p.trim_end_matches('/');
        let p = if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() };
        out.push((PathBuf::from(if p.is_empty() { "/".to_string() } else { p }), n.max(0) as usize));
    }
    Ok(out)
}

/// Every Lightroom Classic catalog found in the usual places, with its photo folders.
pub fn lightroom_libraries() -> Vec<LightroomLibrary> {
    lightroom_libraries_in(crate::config::find_lightroom_catalogs())
}

fn lightroom_libraries_in(catalogs: Vec<PathBuf>) -> Vec<LightroomLibrary> {
    let mut seen: HashMap<PathBuf, ()> = HashMap::new();
    catalogs
        .into_iter()
        .filter(|c| seen.insert(c.clone(), ()).is_none())
        .filter_map(|c| {
            let folders = lightroom_folders(&c).ok()?;
            Some(LightroomLibrary {
                name: c.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                catalog: c.display().to_string(),
                folders: folders.into_iter().map(|(p, n)| (p.display().to_string(), n)).collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn layouts_are_recognised() {
        assert_eq!(template(Path::new("2025/2025-06-14")).unwrap().0, "{year}/{date}");
        assert_eq!(template(Path::new("2025/2025-06-14 Wedding")).unwrap().0, "{year}/{date}");
        assert_eq!(template(Path::new("2025/06/14")).unwrap().0, "{year}/{month}/{day}");
        assert_eq!(template(Path::new("2025/2025-06/2025-06-14")).unwrap().0, "{year}/{year}-{month}/{date}");
        assert_eq!(template(Path::new("2025-06-14")).unwrap().0, "{date}");
        assert_eq!(template(Path::new("Screenshots")), None);
    }

    /// A folder of old shoots: counted by shot (RAW + JPEG once), years, its layout, camera folders.
    #[test]
    fn an_existing_library_is_described() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        for day in ["2019/06/14", "2023/11/02", "2025/01/30"] {
            touch(&r.join(day).join("DSC0001.ARW"));
            touch(&r.join(day).join("DSC0001.JPG"));
            touch(&r.join(day).join("DSC0002.JPG"));
        }
        touch(&r.join("2025/01/30/C0001.MP4"));
        touch(&r.join("Card dump/DCIM/100MSDCF/DSC0100.ARW"));
        touch(&r.join("Screenshots/notes.txt"));
        let f = scan(r);
        assert_eq!((f.photos, f.clips), (7, 1));
        assert_eq!((f.first_year.as_deref(), f.last_year.as_deref()), (Some("2019"), Some("2025")));
        assert_eq!(f.layout.as_deref(), Some("{year}/{month}/{day}"));
        assert_eq!(f.layout_words.as_deref(), Some("Year / Month / Day"));
        assert_eq!(f.camera_folders, 1);
        assert!(!f.shotseer);
        std::fs::create_dir_all(r.join(".shotseer")).unwrap();
        assert!(scan(r).shotseer, "an existing Shotseer library is recognised");
    }

    #[test]
    fn a_mixed_folder_keeps_the_default_layout() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(&r.join("2025/2025-01-01/a.JPG"));
        touch(&r.join("2025/02/03/b.JPG"));
        touch(&r.join("Holiday/c.JPG"));
        assert_eq!(scan(r).layout, None);
    }

    /// The catalog's photo folders, most photos first, from Lightroom's own tables.
    #[test]
    fn lightroom_catalog_folders() {
        let d = tempfile::tempdir().unwrap();
        let cat = d.path().join("Lightroom Catalog.lrcat");
        let c = rusqlite::Connection::open(&cat).unwrap();
        c.execute_batch(
            "CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, absolutePath UNIQUE NOT NULL DEFAULT '', name NOT NULL DEFAULT '', relativePathFromCatalog);
             CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, parentId INTEGER, pathFromRoot NOT NULL DEFAULT '', rootFolder INTEGER NOT NULL DEFAULT 0, visibility INTEGER);
             CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, folder INTEGER NOT NULL DEFAULT 0);
             INSERT INTO AgLibraryRootFolder VALUES (1, 'a', '/Volumes/Photos/Small/', 'Small', NULL), (2, 'b', '/Volumes/Photos/Lightroom/', 'Lightroom', NULL);
             INSERT INTO AgLibraryFolder VALUES (10, 'f1', NULL, '', 1, NULL), (20, 'f2', NULL, '2025/', 2, NULL);
             INSERT INTO AgLibraryFile VALUES (100, 'x1', 10), (200, 'x2', 20), (201, 'x3', 20);",
        )
        .unwrap();
        drop(c);
        let libs = lightroom_libraries_in(vec![cat.clone(), cat]);
        assert_eq!(libs.len(), 1);
        assert_eq!(libs[0].name, "Lightroom Catalog");
        let want = |p: &str| if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() };
        assert_eq!(libs[0].folders, vec![(want("/Volumes/Photos/Lightroom"), 2), (want("/Volumes/Photos/Small"), 1)]);
    }
}
