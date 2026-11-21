//! Tidy an exports folder to mirror the library: `{year}/{date} {Shoot name}/…`,
//! and (optionally) carry shoot names onto the matching library day folders.
//!
//! Dates come from the photos (EXIF shot time), not folder names. Subfolders inside a
//! shoot (Print-Ready, Retouched…) are kept. Loose exports are filed by shot date.

use crate::media::{classify, read_meta};
use chrono::{Datelike, NaiveDate};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const SHORT: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// Names that describe a container, not a shoot.
fn generic(name: &str) -> bool {
    let n = name.to_lowercase();
    crate::merge::is_dump_name(name)
        || matches!(n.as_str(), "export" | "exports" | "from old dumps" | "new folder" | "edits" | "edited")
        || n.chars().all(|c| c.is_ascii_digit() || c == '-')
}

/// "Blue Mountains April 2026" (shot April 2026) → "Blue Mountains"; keeps words that don't match the date.
pub fn clean_name(name: &str, date: NaiveDate) -> String {
    // A trailing version marker ("… Print", "… Retouched") stays; tidy what's before it.
    for marker in [" Print", " Retouched", " Prints"] {
        if let Some(head) = name.strip_suffix(marker) {
            return format!("{}{}", clean_name(head, date), marker);
        }
    }
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while let Some(last) = words.last() {
        let l = last.to_lowercase().trim_end_matches(['.', ',']).to_string();
        let is_year = l == date.year().to_string();
        let m = date.month0() as usize;
        let is_month = l == MONTHS[m] || l == SHORT[m] || (l == "sept" && m == 8);
        if (is_year || is_month) && words.len() > 1 {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ")
}

#[derive(Debug, Clone)]
pub struct Shoot {
    /// Folder (relative to exports root) that holds the shoot.
    pub from: PathBuf,
    pub name: String,
    pub date: NaiveDate,
    pub files: usize,
    pub to: PathBuf,
}

#[derive(Debug, Default)]
pub struct ReorgPlan {
    pub shoots: Vec<Shoot>,
    /// (from, to) for every file.
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// Files left where they are (no date, or not a photo).
    pub left: Vec<PathBuf>,
    /// Library day folders to name: (from, to).
    pub day_renames: Vec<(PathBuf, PathBuf)>,
    /// Library days exported to several shoots: left unnamed (date, shoot names).
    pub ambiguous_days: Vec<(NaiveDate, Vec<String>)>,
}

/// Plan the exports re-org. `originals`: export path → original path (from `picks`), used to
/// name library days after the shoots exported from them.
pub fn plan(exports: &Path, library: Option<&Path>, originals: &HashMap<PathBuf, PathBuf>, day_start_hour: u32) -> ReorgPlan {
    let mut plan = ReorgPlan::default();
    // Every file with its shot day.
    let files: Vec<(PathBuf, Option<NaiveDate>)> = WalkDir::new(exports)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let p = e.into_path();
            let d = classify(&p)
                .and_then(|_| read_meta(&p))
                .and_then(|m| m.taken)
                .map(|t| (t - chrono::Duration::hours(day_start_hour as i64)).date());
            (p, d)
        })
        .collect();
    // A file's shoot = its nearest ancestor folder (below the root) with a real name.
    let shoot_of = |p: &Path| -> Option<PathBuf> {
        let rel = p.strip_prefix(exports).ok()?;
        let mut best = None;
        let mut acc = PathBuf::new();
        for c in rel.parent()?.components() {
            acc.push(c);
            let n = c.as_os_str().to_string_lossy();
            if !generic(&n) {
                best.get_or_insert(acc.clone()); // the outermost named folder is the shoot
            }
        }
        best
    };
    let mut by_shoot: BTreeMap<PathBuf, Vec<(PathBuf, Option<NaiveDate>)>> = BTreeMap::new();
    let mut loose = vec![];
    for (p, d) in files {
        // Already in place: {year}/{YYYY-MM-DD…}/…
        let rel = p.strip_prefix(exports).unwrap().to_path_buf();
        let mut comps = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned());
        if let (Some(y), Some(dname)) = (comps.next(), comps.next())
            && y.len() == 4
            && y.chars().all(|c| c.is_ascii_digit())
            && dname.starts_with(&y)
            && dname.len() >= 10
        {
            continue;
        }
        match shoot_of(&p) {
            Some(s) => by_shoot.entry(s).or_default().push((p, d)),
            None => loose.push((p, d)),
        }
    }
    let mut day_names: BTreeMap<NaiveDate, std::collections::BTreeSet<String>> = BTreeMap::new();
    for (folder, files) in by_shoot {
        let Some(date) = files.iter().filter_map(|f| f.1).min() else {
            // No shot dates (metadata stripped on export): file by the year in the name, else Undated.
            let raw = folder.file_name().unwrap().to_string_lossy().into_owned();
            let year = raw
                .split_whitespace()
                .rev()
                .find(|w| w.len() == 4 && (w.starts_with("19") || w.starts_with("20")) && w.chars().all(|c| c.is_ascii_digit()));
            let to = match year {
                Some(y) => PathBuf::from(y).join(raw.trim_end_matches(y).trim()),
                None => PathBuf::from("Undated").join(&raw),
            };
            for (p, _) in &files {
                let inner = p.strip_prefix(exports.join(&folder)).unwrap();
                plan.moves.push((p.clone(), exports.join(&to).join(inner)));
            }
            plan.shoots.push(Shoot { from: folder, name: raw, date: NaiveDate::MIN, files: files.len(), to });
            continue;
        };
        let raw = folder.file_name().unwrap().to_string_lossy().into_owned();
        let name = clean_name(&raw, date);
        let to = PathBuf::from(format!("{:04}", date.year())).join(format!("{} {}", date.format("%Y-%m-%d"), name));
        for (p, _) in &files {
            let inner = p.strip_prefix(exports.join(&folder)).unwrap();
            plan.moves.push((p.clone(), exports.join(&to).join(inner)));
            // Library days this shoot was exported from get its name.
            if let Some(o) = originals.get(p)
                && let Some(day) = o.parent()
                && let Some(dn) = day.file_name().map(|n| n.to_string_lossy().into_owned())
                && let Ok(d) = NaiveDate::parse_from_str(&dn, "%Y-%m-%d")
            {
                day_names.entry(d).or_default().insert(name.clone());
            }
        }
        plan.shoots.push(Shoot { from: folder, name, date, files: files.len(), to });
    }
    for (p, d) in loose {
        match d {
            Some(d) => {
                let to = exports.join(format!("{:04}", d.year())).join(d.format("%Y-%m-%d").to_string()).join(p.file_name().unwrap());
                plan.moves.push((p, to));
            }
            None => plan.left.push(p),
        }
    }
    // Free names: never overwrite.
    let mut taken: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for (_, to) in plan.moves.iter_mut() {
        let mut t = to.clone();
        let mut n = 1;
        while t.exists() || taken.contains(&t) {
            let stem = to.file_stem().unwrap_or_default().to_string_lossy();
            let ext = to.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            t = to.with_file_name(format!("{stem}_{n}{ext}"));
            n += 1;
        }
        taken.insert(t.clone());
        *to = t;
    }
    // Library day folders that are still unnamed ("2025-06-06") take the shoot's name.
    if let Some(lib) = library {
        for (d, names) in day_names {
            // Prints and retouches of the same shoot share its name; strip those words to compare.
            let base = |n: &str| n.trim_end_matches(" Prints").trim_end_matches(" Print").trim_end_matches(" Retouched").to_string();
            let distinct: std::collections::BTreeSet<String> = names.iter().map(|n| base(n)).collect();
            if distinct.len() > 1 {
                plan.ambiguous_days.push((d, distinct.into_iter().collect()));
                continue;
            }
            let name = distinct.into_iter().next().unwrap();
            let dir = lib.join(format!("{:04}", d.year())).join(d.format("%Y-%m-%d").to_string());
            if dir.is_dir() {
                plan.day_renames.push((dir.clone(), dir.with_file_name(format!("{} {}", d.format("%Y-%m-%d"), name))));
            }
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleans_trailing_month_and_year() {
        let d = NaiveDate::from_ymd_opt(2026, 4, 27).unwrap();
        assert_eq!(clean_name("Blue Mountains April 2026", d), "Blue Mountains");
        assert_eq!(clean_name("Silvana Dogs April 2026", d), "Silvana Dogs");
        assert_eq!(clean_name("Triumph 2016", d), "Triumph 2016");
        assert_eq!(clean_name("2026", d), "2026");
        let s = NaiveDate::from_ymd_opt(2025, 9, 27).unwrap();
        assert_eq!(
            clean_name("Silvana Fernando Photoshoot Sept 2025 Suave Pink Party Shoot", s),
            "Silvana Fernando Photoshoot Sept 2025 Suave Pink Party Shoot"
        );
        assert_eq!(clean_name("Lorella September 2025", s), "Lorella");
        let n = NaiveDate::from_ymd_opt(2025, 11, 1).unwrap();
        assert_eq!(clean_name("Abigail Liam 2025 Print", n), "Abigail Liam Print");
    }
}
