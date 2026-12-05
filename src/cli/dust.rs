//! Sensor dust (`dust`): build each camera body's dust map from a day (or every day of a library).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::dust;
use std::path::Path;

#[derive(Serialize, JsonSchema)]
pub struct DustOut {
    /// Per day: each camera body's specks (sensor position, radius, depth) and the photos they show in.
    #[schemars(with = "Vec<serde_json::Value>")]
    pub days: Vec<serde_json::Value>,
    pub dry_run: bool,
    /// With --remove: the photos whose edits got (or would get) dust spots.
    pub removed: Option<Vec<RemovedOut>>,
}

#[derive(Serialize, JsonSchema)]
pub struct RemovedOut {
    pub photo: PathBuf,
    pub spots: usize,
    pub healed: usize,
}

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
        .filter_entry(|e| !shotseer::library::skip_app_dir(e))
        .flatten()
    {
        if e.file_type().is_dir() && !dust::photos_in(e.path()).is_empty() {
            out.push(e.into_path());
        }
    }
    out
}

pub fn run_dust(
    dir: &Path,
    state: Option<&Path>,
    no_save: bool,
    remove: bool,
    dry_run: bool,
    yes: bool,
    sheet: Option<&Path>,
) -> Result<()> {
    let json = out::json();
    let mut all = vec![];
    let mut removed: Vec<RemovedOut> = vec![];
    let days = days(dir);
    if remove && !dry_run {
        out::confirm(&format!("Save dust spots into the edits of the photos in {} day folder(s)?", days.len()), yes)?;
    }
    for day in days {
        let started = std::time::Instant::now();
        let d = dust::day(&day, state, !no_save)?;
        if let Some(out) = sheet {
            let name = day.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let index = dust::report::sheet(&day, state, &out.join(name))?;
            eprintln!("sheet: {}", index.display());
        }
        if remove && dry_run {
            let mut per: std::collections::BTreeMap<String, usize> = Default::default();
            for b in &d.bodies {
                for s in &b.specks {
                    for h in &s.hits {
                        *per.entry(h.photo.clone()).or_default() += 1;
                    }
                }
            }
            eprintln!("would remove dust from {} photos (dry run: no edit changed)", per.len());
            removed.extend(per.into_iter().map(|(p, n)| RemovedOut { photo: day.join(p), spots: n, healed: 0 }));
        } else if remove {
            let done = dust::fix::remove_day(&day, state, &|_, _| {})?;
            let spots: usize = done.iter().map(|r| r.spots).sum();
            eprintln!(
                "removed {spots} spots from {} photos ({} healed)",
                done.iter().filter(|r| r.spots > 0).count(),
                done.iter().map(|r| r.healed).sum::<usize>()
            );
            removed.extend(done.iter().filter(|r| r.spots > 0).map(|r| RemovedOut {
                photo: r.photo.clone(),
                spots: r.spots,
                healed: r.healed,
            }));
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
        out::emit(
            "dust",
            &DustOut {
                days: all.iter().filter_map(|d| serde_json::to_value(d).ok()).collect(),
                dry_run,
                removed: remove.then_some(removed),
            },
        )?;
    }
    Ok(())
}
