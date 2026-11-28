//! `siftshot xmp`: fill or refresh the Lightroom sidecars of a library or folder.

use anyhow::Result;
use siftshot::Settings;
use std::path::Path;

pub fn run(dir: &Path, ai_tags: bool, dry_run: bool) -> Result<()> {
    let s = Settings::load();
    let ai_tags = ai_tags || s.xmp.ai_tags;
    let r = siftshot::xmp::refresh(dir, siftshot::xmp::Extras { ai_tags, people: s.people.xmp_names })?;
    let (mut created, mut updated, mut failed) = (0, 0, 0);
    for p in &r.plans {
        let rel = p.sidecar.strip_prefix(dir).unwrap_or(&p.sidecar).display().to_string();
        if p.changes() {
            let verb = if p.creates() { "create" } else { "update" };
            println!("{verb:7} {rel}  ({})", p.merged.changes.join(", "));
            let ok = dry_run || siftshot::xmp::apply(p).map_err(|e| eprintln!("  FAILED: {e:#}")).is_ok();
            match (ok, p.creates()) {
                (false, _) => failed += 1,
                (true, true) => created += 1,
                (true, false) => updated += 1,
            }
        }
        for k in &p.merged.kept {
            println!("  kept   {rel}: {k}");
        }
    }
    for (photo, why) in &r.skipped {
        println!("skip    {}: {why}", photo.strip_prefix(dir).unwrap_or(photo).display());
    }
    for (photo, e) in &r.errors {
        failed += 1;
        eprintln!("error   {}: {e}", photo.display());
    }
    let would = if dry_run { "would be " } else { "" };
    println!("{created} sidecars {would}created, {updated} {would}updated, {} skipped, {failed} failed.", r.skipped.len());
    let s = Settings::load();
    let in_catalog = r.plans.iter().filter(|p| p.creates() && siftshot::xmp::in_lightroom(&p.photo, &s) == Some(true)).count();
    if in_catalog > 0 {
        println!(
            "Lightroom's catalog already has {in_catalog} of the photos getting a new sidecar: save their metadata there first \
             (Metadata > Save Metadata to Files), or Read Metadata from Files may replace work that's only in the catalog."
        );
    }
    if dry_run {
        println!(
            "Dry run: nothing written. For photos Lightroom already has, save their metadata there first \
             (Metadata > Save Metadata to Files), run this without --dry-run, then Metadata > Read Metadata from Files."
        );
    }
    Ok(())
}
