//! `shotseer xmp`: fill or refresh the Lightroom sidecars of a library or folder.

use crate::cli::out::{self, Code, fail, say};
use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::Settings;
use std::path::{Path, PathBuf};

#[derive(Serialize, JsonSchema)]
pub struct XmpOut {
    pub dry_run: bool,
    /// Each sidecar created or updated (or that would be): the photo-relative path and what changed.
    pub sidecars: Vec<SidecarOut>,
    /// Photos left alone and why.
    pub skipped: Vec<SkippedOut>,
    /// Photos whose sidecar couldn't be read or written.
    pub failed: Vec<SkippedOut>,
    pub created: usize,
    pub updated: usize,
    /// Photos getting a new sidecar that Lightroom's catalog already has (save their metadata there first).
    pub in_lightroom: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct SidecarOut {
    pub sidecar: String,
    /// "create" or "update".
    pub action: String,
    pub changes: Vec<String>,
    /// Values left as they are (Lightroom's is newer, or couldn't carry over).
    pub kept: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SkippedOut {
    pub photo: PathBuf,
    pub why: String,
}

pub fn run(dir: &Path, ai_tags: bool, dry_run: bool) -> Result<()> {
    let s = Settings::load();
    let ai_tags = ai_tags || s.xmp.ai_tags;
    let r = shotseer::xmp::refresh(dir, shotseer::xmp::Extras { ai_tags, people: s.people.xmp_names })?;
    let mut o = XmpOut { dry_run, sidecars: vec![], skipped: vec![], failed: vec![], created: 0, updated: 0, in_lightroom: 0 };
    for p in &r.plans {
        let rel = p.sidecar.strip_prefix(dir).unwrap_or(&p.sidecar).display().to_string();
        if p.changes() {
            let verb = if p.creates() { "create" } else { "update" };
            say!("{verb:7} {rel}  ({})", p.merged.changes.join(", "));
            let res = if dry_run { Ok(()) } else { shotseer::xmp::apply(p) };
            match (res, p.creates()) {
                (Err(e), _) => {
                    eprintln!("  FAILED: {e:#}");
                    o.failed.push(SkippedOut { photo: p.photo.clone(), why: format!("{e:#}") });
                    continue;
                }
                (Ok(()), true) => o.created += 1,
                (Ok(()), false) => o.updated += 1,
            }
            o.sidecars.push(SidecarOut {
                sidecar: rel.clone(),
                action: verb.into(),
                changes: p.merged.changes.clone(),
                kept: p.merged.kept.clone(),
            });
        }
        for k in &p.merged.kept {
            say!("  kept   {rel}: {k}");
        }
    }
    for (photo, why) in &r.skipped {
        say!("skip    {}: {why}", photo.strip_prefix(dir).unwrap_or(photo).display());
        o.skipped.push(SkippedOut { photo: photo.clone(), why: why.clone() });
    }
    for (photo, e) in &r.errors {
        eprintln!("error   {}: {e}", photo.display());
        o.failed.push(SkippedOut { photo: photo.clone(), why: e.clone() });
    }
    let would = if dry_run { "would be " } else { "" };
    say!("{} sidecars {would}created, {} {would}updated, {} skipped, {} failed.", o.created, o.updated, o.skipped.len(), o.failed.len());
    o.in_lightroom = r.plans.iter().filter(|p| p.creates() && shotseer::xmp::in_lightroom(&p.photo, &s) == Some(true)).count();
    if o.in_lightroom > 0 {
        say!(
            "Lightroom's catalog already has {} of the photos getting a new sidecar: save their metadata there first \
             (Metadata > Save Metadata to Files), or Read Metadata from Files may replace work that's only in the catalog.",
            o.in_lightroom
        );
    }
    if dry_run {
        say!(
            "Dry run: nothing written. For photos Lightroom already has, save their metadata there first \
             (Metadata > Save Metadata to Files), run this without --dry-run, then Metadata > Read Metadata from Files."
        );
    }
    if out::json() {
        out::emit("xmp", &o)?;
    }
    // J14-04: a sidecar that failed is a failure, whatever else worked.
    if !o.failed.is_empty() {
        return Err(fail(Code::PartlyFailed, format!("{} sidecars failed (see above); the rest were written", o.failed.len())));
    }
    Ok(())
}
