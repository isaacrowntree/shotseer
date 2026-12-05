//! What shotseer reads from files (`info`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Serialize, JsonSchema, Default)]
pub struct InfoOut {
    pub files: Vec<FileInfo>,
    /// For each folder given: the lenses its photos were shot with.
    pub folders: Vec<FolderInfo>,
}

#[derive(Serialize, JsonSchema)]
pub struct FileInfo {
    pub path: PathBuf,
    /// "photo", "raw", "video"… (null: not a media file).
    pub kind: Option<String>,
    pub taken: Option<String>,
    /// The shot time came from the file's metadata (false: from the file's own time).
    pub taken_exact: bool,
    pub bytes: u64,
    /// Camera metadata (camera, lens, exposure…).
    #[schemars(with = "Option<serde_json::Value>")]
    pub meta: Option<serde_json::Value>,
    /// "jpeg", "jxl" or "rgb", the embedded preview.
    pub preview: Option<String>,
    /// The lens and its correction.
    #[schemars(with = "Option<serde_json::Value>")]
    pub lens: Option<serde_json::Value>,
}

#[derive(Serialize, JsonSchema)]
pub struct FolderInfo {
    pub path: PathBuf,
    #[schemars(with = "Vec<serde_json::Value>")]
    pub lenses: Vec<serde_json::Value>,
}

pub fn info(files: Vec<PathBuf>) -> Result<()> {
    if out::json() {
        let mut o = InfoOut::default();
        for f in files {
            if f.is_dir() {
                let lenses = shotseer::lens::library_lenses(&f).iter().filter_map(|l| serde_json::to_value(l).ok()).collect();
                o.folders.push(FolderInfo { path: f, lenses });
                continue;
            }
            let item = shotseer::media::Item::from_path(&f);
            o.files.push(FileInfo {
                kind: item.as_ref().map(|i| format!("{:?}", i.kind).to_lowercase()),
                taken: item.as_ref().map(|i| i.taken.to_string()),
                taken_exact: item.as_ref().is_some_and(|i| i.taken_exact),
                bytes: item.as_ref().map(|i| i.size).unwrap_or(0),
                meta: shotseer::media::read_meta(&f).and_then(|m| serde_json::to_value(m).ok()),
                preview: shotseer::preview::embedded(&f, 0).map(|p| {
                    match p {
                        shotseer::preview::Preview::Jpeg(_) => "jpeg",
                        shotseer::preview::Preview::Jxl(_) => "jxl",
                        shotseer::preview::Preview::Rgb { .. } => "rgb",
                    }
                    .to_string()
                }),
                lens: shotseer::lens::report(&f).and_then(|l| serde_json::to_value(l).ok()),
                path: f,
            });
        }
        return out::emit("info", &o);
    }
    for f in files {
        if f.is_dir() {
            lenses(&f);
            continue;
        }
        match shotseer::media::Item::from_path(&f) {
            Some(i) => say!(
                "{}: {:?} {} ({}) {}",
                f.display(),
                i.kind,
                i.taken,
                if i.taken_exact { "metadata" } else { "file time" },
                human_bytes(i.size)
            ),
            None => say!("{}: not a media file", f.display()),
        }
        if let Some(m) = shotseer::media::read_meta(&f) {
            say!("    {m:?}");
        }
        match shotseer::preview::embedded(&f, 0) {
            Some(shotseer::preview::Preview::Jpeg(b)) => say!("    preview: JPEG {} KB", b.len() / 1024),
            Some(shotseer::preview::Preview::Jxl(b)) => say!("    preview: JPEG XL {} KB", b.len() / 1024),
            Some(shotseer::preview::Preview::Rgb { width, height, .. }) => say!("    preview: RGB {width}x{height}"),
            None => {}
        }
        if let Some(l) = shotseer::lens::report(&f) {
            say!("    {}", lens_line(&l));
        }
    }
    Ok(())
}

/// "lens: FE 85mm F1.4 GM (85 mm f/1.4) at 85 mm f/1.4, focus 3.5 m; Corrected from …"
fn lens_line(l: &shotseer::lens::Report) -> String {
    let mut s = format!("lens: {}", l.lens.as_deref().unwrap_or("unknown"));
    if let Some(spec) = &l.spec {
        s += &format!(" ({spec})");
    }
    match (l.focal, l.aperture) {
        (Some(fl), Some(a)) => s += &format!(" at {fl} mm f/{a}"),
        (Some(fl), None) => s += &format!(" at {fl} mm"),
        _ => {}
    }
    if let Some(d) = l.focus_distance {
        s += &format!(", focus {d} m");
    }
    format!("{s}; {}", l.note)
}

/// `shotseer info <folder>`: the lenses its photos were shot with.
fn lenses(dir: &std::path::Path) {
    let v = shotseer::lens::library_lenses(dir);
    say!("{}: {} lens{}", dir.display(), v.len(), if v.len() == 1 { "" } else { "es" });
    for l in v {
        let focal = match l.focal {
            Some((a, b)) if (a - b).abs() < 0.5 => format!(", {a} mm"),
            Some((a, b)) => format!(", {a}–{b} mm"),
            None => String::new(),
        };
        say!(
            "    {:>6}  {}{}{} [{}]",
            l.photos,
            l.lens,
            l.spec.map(|s| format!(" ({s})")).unwrap_or_default(),
            focal,
            l.cameras.join(", ")
        );
    }
}
