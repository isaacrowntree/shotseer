//! What siftshot reads from files (`info`).

use crate::*;

pub fn info(files: Vec<PathBuf>) -> Result<()> {
    for f in files {
        if f.is_dir() {
            lenses(&f);
            continue;
        }
        match siftshot::media::Item::from_path(&f) {
            Some(i) => println!(
                "{}: {:?} {} ({}) {}",
                f.display(),
                i.kind,
                i.taken,
                if i.taken_exact { "metadata" } else { "file time" },
                human_bytes(i.size)
            ),
            None => println!("{}: not a media file", f.display()),
        }
        if let Some(m) = siftshot::media::read_meta(&f) {
            println!("    {m:?}");
        }
        match siftshot::preview::embedded(&f, 0) {
            Some(siftshot::preview::Preview::Jpeg(b)) => println!("    preview: JPEG {} KB", b.len() / 1024),
            Some(siftshot::preview::Preview::Jxl(b)) => println!("    preview: JPEG XL {} KB", b.len() / 1024),
            Some(siftshot::preview::Preview::Rgb { width, height, .. }) => println!("    preview: RGB {width}x{height}"),
            None => {}
        }
        if let Some(l) = siftshot::lens::report(&f) {
            println!("    {}", lens_line(&l));
        }
    }
    Ok(())
}

/// "lens: FE 85mm F1.4 GM (85 mm f/1.4) at 85 mm f/1.4, focus 3.5 m; Corrected from …"
fn lens_line(l: &siftshot::lens::Report) -> String {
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

/// `siftshot info <folder>`: the lenses its photos were shot with.
fn lenses(dir: &std::path::Path) {
    let v = siftshot::lens::library_lenses(dir);
    println!("{}: {} lens{}", dir.display(), v.len(), if v.len() == 1 { "" } else { "es" });
    for l in v {
        let focal = match l.focal {
            Some((a, b)) if (a - b).abs() < 0.5 => format!(", {a} mm"),
            Some((a, b)) => format!(", {a}–{b} mm"),
            None => String::new(),
        };
        println!(
            "    {:>6}  {}{}{} [{}]",
            l.photos,
            l.lens,
            l.spec.map(|s| format!(" ({s})")).unwrap_or_default(),
            focal,
            l.cameras.join(", ")
        );
    }
}
