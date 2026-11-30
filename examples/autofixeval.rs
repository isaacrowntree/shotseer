//! Stream AUTOFIX's measurement (docs/research/autofix.md): the keep-out check (Pop and Sheen alone)
//! and its fix on a list of photos, read only: edits are changed in memory, never saved.
//!
//! `cargo run --release --example autofixeval -- <list.txt> [hand.tsv]`, one photo path per line;
//! `hand.tsv`: `<stem>\t<x>\t<y>` keep-outs placed by hand (cropped-output fractions). Per photo:
//! 1. the check on the saved edit as it is (calibration: kept-out faces should not move);
//! 2. the saved edit with the hand keep-outs taken away, the people's roles filled (people mode),
//!    then [`autoface::fix`] (`AF_NO_ROLES=1`: no roles): what it added, whether that lands on a hand keep-out (within a face
//!    radius), and whether the frame still needs a human look;
//! 3. every keep-out taken away, checked (does the check still see Pop on faces?).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]

use siftshot::develop::grade::SubjectShape;
use siftshot::develop::people::PersonRole;
use siftshot::develop::{autoface, keepout};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let list = std::fs::read_to_string(&args[1]).unwrap();
    let hand: Vec<(String, f32, f32)> = args
        .get(2)
        .map(|p| {
            std::fs::read_to_string(p)
                .unwrap()
                .lines()
                .filter_map(|l| {
                    let v: Vec<&str> = l.split('\t').collect();
                    Some((v.first()?.to_string(), v.get(1)?.parse().ok()?, v.get(2)?.parse().ok()?))
                })
                .collect()
        })
        .unwrap_or_default();
    let files: Vec<PathBuf> =
        list.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| siftshot::develop::edit_key(Path::new(l))).collect();
    let engine = siftshot::faces::Engine::load();
    let mut cache = siftshot::cull::Cache::load();
    let sig = siftshot::cull::measure_all_with(&files, &mut cache, engine.as_ref());
    let (mut saved_fail, mut look, mut matched, mut added, mut stripped_fail, mut n) = (0, 0, 0, 0, 0, 0);
    let (mut kept_max, mut loose_min) = (0f32, f32::MAX);
    let mut looks = vec![];
    for (f, s) in files.iter().zip(sig) {
        let all = s.and_then(|s| s.faces).map(|f| f.faces).unwrap_or_default();
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let edit = siftshot::develop::effective_edit(f);
        let Some(found) = autoface::detect(f, &edit, &all, engine.as_ref()) else { continue };
        let aspect = siftshot::develop::subjects::aspect_of(f).unwrap();
        n += 1;
        // 1. As saved.
        let c = autoface::check(f, &edit, &found).unwrap();
        if !c.ok {
            saved_fail += 1;
        }
        for r in c.regions.iter().filter(|r| r.what == "face" || r.what == "pose") {
            if r.kept_out {
                kept_max = kept_max.max(r.changed);
            }
        }
        // 2. The hand keep-outs taken away, roles filled, fixed.
        let mine: Vec<&(String, f32, f32)> = hand.iter().filter(|h| h.0 == name).collect();
        let mut e = edit.clone();
        let g = e.geometry_of();
        if let Some(m) = e.mask.as_mut() {
            m.keepouts.retain(|k| {
                let o = keepout::to_output(k, edit.quarter, &g, aspect);
                !mine.iter().any(|h| (o.cx - h.1).abs() < 0.03 && (o.cy - h.2).abs() < 0.03)
            });
        }
        // AF_NO_ROLES=1: the lift as saved (everyone the matte finds), no roles.
        if std::env::var_os("AF_NO_ROLES").is_none()
            && e.mask.as_ref().is_some_and(|m| m.subject == SubjectShape::People)
            && let Some(roles) = siftshot::develop::people::roles_for(f, &e, engine.as_ref())
            && let Some(m) = e.mask.as_mut()
        {
            m.people = roles.iter().map(|d| PersonRole { at: d.at, role: d.role }).collect();
        }
        let fx = autoface::fix(f, &e, &found);
        added += fx.fixed.iter().filter(|x| x.why.contains("kept out")).count();
        for h in &mine {
            let hit = fx.fixed.iter().any(|x| (x.at[0] - h.1).hypot(x.at[1] - h.2) <= x.size[0].max(x.size[1]).max(0.04));
            if hit {
                matched += 1;
            }
            println!("  hand {name} ({:.2},{:.2}): {}", h.1, h.2, if hit { "placed by the fix" } else { "not placed" });
        }
        let after = fx.check.as_ref();
        if after.is_some_and(|c| !c.ok) {
            look += 1;
            looks.push(format!("{name}: {}", after.and_then(|c| c.why.clone()).unwrap_or_default()));
        }
        // 3. Every keep-out taken away.
        let mut bare = edit.clone();
        if let Some(m) = bare.mask.as_mut() {
            m.keepouts.clear();
            m.faces.clear();
        }
        let sc = autoface::check(f, &bare, &found).unwrap();
        let worst_loose = sc
            .regions
            .iter()
            .filter(|r| r.ignored.is_none() && (r.what == "face" || r.what == "pose"))
            .map(|r| r.changed)
            .fold(0f32, f32::max);
        if !sc.ok {
            stripped_fail += 1;
        }
        if worst_loose > 0.0 {
            loose_min = loose_min.min(worst_loose);
        }
        let ign: Vec<String> = c
            .regions
            .iter()
            .chain(after.map(|c| c.regions.iter()).into_iter().flatten())
            .filter_map(|r| r.ignored.clone().map(|i| format!("({:.2},{:.2}) {i}", r.x, r.y)))
            .collect();
        println!(
            "{name}: saved {} {:.2}{} | fix +{} → {} {} | stripped worst {:.2}{}",
            if c.ok { "ok" } else { "FAIL" },
            c.worst,
            c.why.as_ref().map(|w| format!(" [{w}]")).unwrap_or_default(),
            fx.fixed.len(),
            if after.is_none_or(|c| c.ok) { "ok" } else { "LOOK" },
            fx.fixed.iter().map(|x| format!("({:.2},{:.2}) {}", x.at[0], x.at[1], x.why)).collect::<Vec<_>>().join("; "),
            worst_loose,
            if ign.is_empty() { String::new() } else { format!(" | ignored {}", ign.join("; ")) }
        );
    }
    cache.save();
    println!("\n{n} photos. Saved edits: {saved_fail} fail the new check; the most a kept-out face moved {kept_max:.2}%.");
    println!("Keep-outs taken away: {stripped_fail} fail; the least the worst loose face moved {loose_min:.2}%.");
    println!(
        "Agent loop (hand keep-outs removed, roles, fix): {added} keep-outs added, {matched}/{} on the hand ones; {look} need a human look:",
        hand.len()
    );
    for l in looks {
        println!("  {l}");
    }
}
