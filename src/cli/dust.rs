//! Sensor dust (`dust`): build each camera body's dust map from a day (or every day of a library).

use crate::*;
use siftshot::dust;
use std::path::Path;

/// Day folders under `dir`: itself if it holds photos, else its subfolders (two levels: year/day).
fn days(dir: &Path) -> Vec<PathBuf> {
    if !dust::photos_in(dir).is_empty() {
        return vec![dir.to_path_buf()];
    }
    let mut out = vec![];
    for e in walkdir::WalkDir::new(dir)
        .min_depth(1)
        .max_depth(2)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !siftshot::library::skip_app_dir(e))
        .flatten()
    {
        if e.file_type().is_dir() && !dust::photos_in(e.path()).is_empty() {
            out.push(e.into_path());
        }
    }
    out
}

pub fn run_dust(dir: &Path, json: bool, state: Option<&Path>, no_save: bool, remove: bool, sheet: Option<&Path>) -> Result<()> {
    let mut all = vec![];
    for day in days(dir) {
        let started = std::time::Instant::now();
        let d = dust::day(&day, state, !no_save)?;
        if let Some(out) = sheet {
            let name = day.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let index = dust::report::sheet(&day, state, &out.join(name))?;
            eprintln!("sheet: {}", index.display());
        }
        if remove {
            let done = dust::fix::remove_day(&day, state, &|_, _| {})?;
            let spots: usize = done.iter().map(|r| r.spots).sum();
            eprintln!(
                "removed {spots} spots from {} photos ({} healed)",
                done.iter().filter(|r| r.spots > 0).count(),
                done.iter().map(|r| r.healed).sum::<usize>()
            );
        }
        if !json {
            println!("{} ({:.1}s)", day.display(), started.elapsed().as_secs_f32());
            for b in &d.bodies {
                println!(
                    "  {}: {} photos, {} specks",
                    if b.body.is_empty() { "unknown camera" } else { &b.body },
                    b.photos,
                    b.specks.len()
                );
                for (i, s) in b.specks.iter().enumerate() {
                    println!(
                        "    #{:<2} sensor {:5.1}% {:5.1}%  radius {:5.2}% of long edge  depth {:4.1}%  in {}/{} photos",
                        i + 1,
                        s.x * 100.0,
                        s.y * 100.0,
                        s.r * 100.0,
                        s.depth * 100.0,
                        s.seen,
                        s.measurable
                    );
                }
                let mut photos: std::collections::BTreeMap<&str, usize> = Default::default();
                for s in &b.specks {
                    for h in &s.hits {
                        *photos.entry(h.photo.as_str()).or_default() += 1;
                    }
                }
                if !photos.is_empty() {
                    let list: Vec<String> = photos.iter().map(|(p, n)| format!("{p} ({n})")).collect();
                    println!("    affected: {}", list.join(", "));
                }
            }
        }
        all.push(d);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&all)?);
    }
    Ok(())
}
