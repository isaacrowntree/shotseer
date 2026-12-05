//! `shotseer export`: photos (or the picks under a folder) to JPEGs in a folder, exactly as the Export
//! sheet does: the effective edit (Shotseer's, else Lightroom's read back), a size, quality, and your
//! watermarks that are on (`shotseer watermark list`) unless `--no-watermark`. Never changes the
//! library's photos or edits; a file already in the folder is kept beside (`photo-2.jpg`) unless
//! `--replace`.

use crate::cli::out::{self, Code, fail, fail_hint, say};
use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::develop::export::{self, Clash, Options, Outcome, Size};
use std::path::{Path, PathBuf};

/// One photo's result.
#[derive(Serialize, JsonSchema)]
pub struct ExportedOut {
    pub photo: PathBuf,
    /// The JPEG written (or, in a dry run, where it would go).
    pub out: Option<PathBuf>,
    /// Kept: a file of that name was there and `--skip-existing` left it.
    pub skipped: bool,
    pub error: Option<String>,
    /// What a Lightroom edit couldn't carry, when the edit was Lightroom's read back.
    pub note: Option<String>,
}

/// `export`.
#[derive(Serialize, JsonSchema)]
pub struct ExportOut {
    pub folder: PathBuf,
    pub written: usize,
    pub skipped: usize,
    pub failed: usize,
    /// The names of the watermarks laid (empty with `--no-watermark` or none on).
    pub watermarks: Vec<String>,
    pub results: Vec<ExportedOut>,
    pub dry_run: bool,
}

/// `--size`: `full`, `web` (2560 px), `sharing` (2048) or a long edge in pixels.
pub fn parse_size(s: &str) -> Result<Size> {
    Ok(match s.trim().to_ascii_lowercase().as_str() {
        "full" => Size::Full,
        "web" => Size::LongEdge { px: 2560 },
        "sharing" => Size::LongEdge { px: 2048 },
        n => Size::LongEdge {
            px: n
                .trim_end_matches("px")
                .parse::<u32>()
                .map_err(|_| fail_hint(Code::Usage, format!("--size {s}?"), "full, web, sharing or a long edge in pixels (4000)"))?
                .clamp(200, 16384),
        },
    })
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    files: Vec<PathBuf>,
    picks: Option<PathBuf>,
    folder: PathBuf,
    size: String,
    quality: u8,
    sharpen: bool,
    no_watermark: bool,
    clash: Clash,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    let mut photos: Vec<PathBuf> = files.iter().map(|f| shotseer::develop::edit_key(f)).collect();
    if let Some(d) = &picks {
        photos.extend(crate::cli::publish::picks_in(&d.canonicalize().unwrap_or_else(|_| d.clone()))?);
    }
    photos.dedup();
    if photos.is_empty() {
        return Err(fail_hint(Code::Usage, "nothing to export", "Name photos, or --picks <day or library folder>."));
    }
    if let Some(missing) = photos.iter().find(|p| !p.is_file()) {
        return Err(fail(Code::NotFound, format!("{} isn't there", missing.display())));
    }
    let marks = if no_watermark { vec![] } else { export::watermark::active(&shotseer::config::Settings::load().watermarks)? };
    let names: Vec<String> =
        shotseer::config::Settings::load().watermarks.iter().filter(|w| w.on && !no_watermark).map(|w| w.name.clone()).collect();
    let opts =
        Options { size: parse_size(&size)?, quality: quality.clamp(30, 100), sharpen, watermarks: marks, clash, ..Options::default() };
    if !dry_run {
        out::confirm(&format!("Export {} photo(s) to {}?", photos.len(), folder.display()), yes)?;
        std::fs::create_dir_all(&folder).map_err(|e| fail(Code::Failed, format!("{}: {e}", folder.display())))?;
    }
    let mut rep = ExportOut { folder: folder.clone(), written: 0, skipped: 0, failed: 0, watermarks: names, results: vec![], dry_run };
    for (i, p) in photos.iter().enumerate() {
        let (edit, source, not_carried) = shotseer::develop::initial_edit(p);
        let note = shotseer::develop::approximate_note(source, &not_carried);
        if dry_run {
            let stem = export::stem_for(&opts.naming, p, i);
            rep.results.push(ExportedOut {
                photo: p.clone(),
                out: Some(folder.join(format!("{stem}.jpg"))),
                skipped: false,
                error: None,
                note,
            });
            continue;
        }
        let r = match export::export(p, &edit, &folder, &opts, i) {
            Ok(Outcome::Written(w)) => {
                rep.written += 1;
                say!("{} → {}", name(p), w.display());
                ExportedOut { photo: p.clone(), out: Some(w), skipped: false, error: None, note }
            }
            Ok(Outcome::Skipped(w)) => {
                rep.skipped += 1;
                ExportedOut { photo: p.clone(), out: Some(w), skipped: true, error: None, note }
            }
            Err(e) => {
                rep.failed += 1;
                say!("{}: {e:#}", name(p));
                ExportedOut { photo: p.clone(), out: None, skipped: false, error: Some(format!("{e:#}")), note }
            }
        };
        rep.results.push(r);
    }
    say!(
        "{}{} written, {} kept, {} failed → {}{}",
        if dry_run { "(dry run) " } else { "" },
        rep.written,
        rep.skipped,
        rep.failed,
        folder.display(),
        if rep.watermarks.is_empty() { String::new() } else { format!(" (watermarks: {})", rep.watermarks.join(", ")) }
    );
    let failed = rep.failed;
    if out::json() {
        out::emit("export", &rep)?;
    }
    if failed > 0 {
        return Err(fail(Code::Failed, format!("{failed} photo(s) couldn't be exported")));
    }
    Ok(())
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
