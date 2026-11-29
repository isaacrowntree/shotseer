use super::reattach::{Mode, run};
use super::*;
use crate::library::{self, STATE_DIR};
use crate::people::store::NewFace;
use std::path::PathBuf;

fn rp(s: &str) -> RelPath {
    RelPath::parse(s).unwrap()
}

/// A throwaway library: photos with distinct contents (big enough that head and tail differ).
fn lib() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join(STATE_DIR)).unwrap();
    d
}

fn photo(root: &Path, rel: &str, seed: u8) -> PathBuf {
    let p = rp(rel).to_abs(root);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let mut b: Vec<u8> = (0..200_000u32).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect();
    b[0] = seed;
    std::fs::write(&p, b).unwrap();
    p
}

fn unit(i: usize) -> Vec<f32> {
    let mut v = vec![0f32; crate::ml::DIM];
    v[i] = 1.0;
    v
}

fn face(seed: u8) -> NewFace {
    NewFace { rect: [0.1, 0.2, 0.3, 0.3], eye_px: 40.0, score: 0.9, crop: vec![0xFF, 0xD8, seed, 0xFF, 0xD9], vec: unit(seed as usize) }
}

/// Faces in `p`, named `name`.
fn named_face(root: &Path, p: &Path, name: &str, seed: u8) {
    let s = crate::people::Store::open(root).unwrap();
    let ids = s.put_photo(p, "test", "test-model", vec![face(seed)]).unwrap();
    let person = s.new_person().unwrap();
    s.set_persons(&[(ids[0], Some(person))]).unwrap();
    s.rename(person, Some(name)).unwrap();
}

fn names(root: &Path, p: &Path) -> Vec<String> {
    crate::people::names_in(&crate::people::Store::open(root).unwrap(), p).unwrap()
}

fn edit() -> crate::develop::Edit {
    serde_json::from_str(r#"{"exposure":0.7,"angle":-2.25,"crop":[0.05,0.1,0.8,0.75],"temp":12,"lens":"off","spots":[{"x":0.3,"y":0.4,"r":0.01,"hard":2,"depth":0.5}]}"#).unwrap()
}

/// Everything a photo can carry, set on `p`.
fn mark_everything(root: &Path, p: &Path, seed: u8) {
    library::set_flag(p, Some("pick")).unwrap();
    library::set_rating(p, 4).unwrap();
    library::set_keywords(p, &["Places|Byron".into()]).unwrap();
    crate::develop::save_edit(p, &edit()).unwrap();
    crate::ml::Store::open(root).unwrap().put(p, &unit(seed as usize)).unwrap();
    // G-X5: the clip index follows like any store (keyed by path, whatever the file).
    crate::ml::ClipIndex::open(root).unwrap().put(p, &[(2.0, unit(seed as usize + 1))]).unwrap();
    named_face(root, p, "Maria", seed);
    crate::stacks::unstack(root, &[p.to_path_buf()]).unwrap(); // stream E: taken out of its burst
}

fn assert_carried(root: &Path, p: &Path, seed: u8) {
    let rel = RelPath::from_abs(root, p).unwrap();
    assert_eq!(library::load_flags(root).get(rel.as_str()).map(String::as_str), Some("pick"), "{rel}: flag");
    assert_eq!(library::load_ratings(root).get(rel.as_str()), Some(&4), "{rel}: stars");
    assert_eq!(library::load_keywords(root).get(rel.as_str()), Some(&vec!["Places|Byron".to_string()]), "{rel}: keywords");
    assert_eq!(crate::develop::load_edits(root).get(rel.as_str()), Some(&edit().sanitize()), "{rel}: edit");
    let ai = crate::ml::Store::open(root).unwrap();
    assert_eq!(ai.get(p), Some(unit(seed as usize)), "{rel}: AI vector, fresh for the file as it is (no re-embedding)");
    let clips = crate::ml::ClipIndex::open(root).unwrap();
    assert!(clips.done(p), "{rel}: clip frames, fresh for the file as it is (not sampled again)");
    assert_eq!(clips.frames(rel.as_str()), vec![(2.0, unit(seed as usize + 1))], "{rel}: clip frames and their moment");
    assert_eq!(names(root, p), vec!["Maria".to_string()], "{rel}: face and name");
    assert!(crate::people::Store::open(root).unwrap().done(p), "{rel}: not looked at for faces again");
    assert_eq!(crate::stacks::load(root).get(rel.as_str()), Some(&(crate::stacks::NONE.to_string(), false)), "{rel}: unstacked");
}

// ---------- the registry itself ----------

/// Every file the stores write into `.siftshot` is a registered store's or declared not per-photo:
/// run the real writers, then look. A new store fails here until it registers.
#[test]
fn every_state_file_is_registered() {
    let d = lib();
    let root = d.path();
    let p = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    library::library_id(root).unwrap();
    mark_everything(root, &p, 1);
    library::set_label(&p, Some("Red")).unwrap();
    library::set_iptc(&p, &library::Iptc { caption: Some("x".into()), ..Default::default() }).unwrap();
    let mut l = library::Library::open(root, &[]).unwrap();
    l.record("DSC1.ARW|1|t", &p, 1).unwrap();
    l.library_hash(&p).unwrap();
    l.save_hash_cache().unwrap();
    crate::picks::append_record(root, Path::new("/exports/a.jpg"), &p, "2026/2026-11-21", None).unwrap();
    std::fs::create_dir_all(root.join(STATE_DIR).join("thumbs")).unwrap();
    run(root, Mode::Apply).unwrap();
    crate::collections::put(root, crate::collections::Collection { id: String::new(), name: "x".into(), query: Default::default() })
        .unwrap();
    let mut unknown = vec![];
    for e in std::fs::read_dir(root.join(STATE_DIR)).unwrap().flatten() {
        let mut name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir() {
            name.push('/');
        }
        if !accounted_for(&name) {
            unknown.push(name);
        }
    }
    assert!(unknown.is_empty(), "register these with photo_state (or declare them in NOT_PER_PHOTO): {unknown:?}");

    // And in the source: every literal name joined onto the state folder.
    let mut missing = vec![];
    for f in walkdir::WalkDir::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).into_iter().flatten() {
        if f.path().extension().is_none_or(|x| x != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(f.path()).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        for line in code.lines().filter(|l| l.contains("STATE_DIR).join(\"") || l.contains("state.join(\"")) {
            for lit in line.split("join(\"").skip(1).filter_map(|s| s.split('"').next()) {
                if !(accounted_for(lit) || accounted_for(&format!("{lit}/"))) {
                    missing.push(format!("{}: {lit}", f.path().display()));
                }
            }
        }
    }
    assert!(missing.is_empty(), "unregistered .siftshot entries in the source: {missing:?}");
}

/// Per-photo stores write only through `photo_state::save` (fsync file and folder): no plain
/// write-then-rename that a power cut or a pulled drive could leave empty.
#[test]
fn every_store_write_is_crash_safe() {
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src/");
    let mut bad = vec![];
    for f in [
        "develop/mod.rs",
        "develop/history.rs",
        "library.rs",
        "records.rs",
        "picks.rs",
        "photo_state/mod.rs",
        "photo_state/stores.rs",
        "photo_state/reattach.rs",
    ] {
        let text = std::fs::read_to_string(format!("{src}{f}")).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        let body_of_write_atomic = code.find("pub fn write_atomic").map(|i| &code[i..i + code[i..].find("\n}\n").unwrap_or(0)]);
        for (n, line) in code.lines().enumerate() {
            let risky = line.contains("std::fs::write(") || line.contains("fs::rename(") || line.contains("File::create(");
            let allowed = line.contains("a rename: no new bytes")
                || line.contains("not library state")
                || body_of_write_atomic.is_some_and(|b| b.contains(line.trim()));
            if risky && !allowed {
                bad.push(format!("{f}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(bad.is_empty(), "write per-photo state with photo_state::save: {bad:?}");
}

// ---------- renames inside siftshot ----------

#[test]
fn a_folder_rename_carries_every_store() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    mark_everything(root, &a, 1);
    let thumb = library::Library::thumb_path(root, &a);
    std::fs::create_dir_all(thumb.parent().unwrap()).unwrap();
    std::fs::write(&thumb, [0xFF, 0xD8, 1]).unwrap();
    let to = root.join("2026/2026-11-21 Beach");
    crate::segments::rename_folder(root, &root.join("2026/2026-11-21"), &to, None).unwrap();
    let b = to.join("DSC1.ARW");
    assert_carried(root, &b, 1);
    assert!(library::Library::thumb_path(root, &b).exists(), "clip thumbnail");
    assert!(user_keys(root).iter().all(|r| r.to_abs(root).exists()), "nothing left under the old name");
}

// ---------- moves outside siftshot ----------

#[test]
fn a_finder_day_rename_is_reattached() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    let b = photo(root, "2026/2026-11-21/DSC2.ARW", 2);
    mark_everything(root, &a, 1);
    library::set_flag(&b, Some("reject")).unwrap();
    std::fs::rename(root.join("2026/2026-11-21"), root.join("2026/2026-11-21 Beach")).unwrap();
    let r = run(root, Mode::Apply).unwrap();
    assert_eq!(r.moved.len(), 2, "{r:?}");
    assert_eq!(r.note().as_deref(), Some("Reattached edits for 2 photos moved outside Siftshot"));
    assert_carried(root, &root.join("2026/2026-11-21 Beach/DSC1.ARW"), 1);
    assert_eq!(library::load_flags(root).get("2026/2026-11-21 Beach/DSC2.ARW").map(String::as_str), Some("reject"));
    assert_eq!(run(root, Mode::Apply).unwrap(), Default::default(), "nothing left to do");
}

#[test]
fn a_file_moved_between_days_or_renamed_is_reattached() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    let b = photo(root, "2026/2026-11-21/DSC2.ARW", 2);
    photo(root, "2026/2026-11-22/DSC9.ARW", 9); // a photo with no state, never touched
    mark_everything(root, &a, 1);
    mark_everything(root, &b, 2);
    std::fs::rename(&a, root.join("2026/2026-11-22/DSC1.ARW")).unwrap();
    std::fs::rename(&b, root.join("2026/2026-11-21/Sunset.ARW")).unwrap();
    // A dry run says so and changes nothing.
    let dry = run(root, Mode::DryRun).unwrap();
    assert_eq!(dry.moved.len(), 2);
    assert!(library::load_flags(root).contains_key("2026/2026-11-21/DSC1.ARW"));
    let r = run(root, Mode::Apply).unwrap();
    assert_eq!(r.moved.len(), 2, "{r:?}");
    assert_carried(root, &root.join("2026/2026-11-22/DSC1.ARW"), 1);
    assert_carried(root, &root.join("2026/2026-11-21/Sunset.ARW"), 2);
    assert!(!library::load_flags(root).contains_key("2026/2026-11-22/DSC9.ARW"));
}

#[test]
fn a_copy_on_another_drive_matches_by_blake3_without_a_noted_identity() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    let mut l = library::Library::open(root, &[]).unwrap();
    l.library_hash(&a).unwrap();
    l.save_hash_cache().unwrap();
    library::set_flag(&a, Some("pick")).unwrap();
    std::fs::remove_file(root.join(STATE_DIR).join(reattach::IDENTITY)).unwrap(); // only the BLAKE3 is known
    std::fs::create_dir_all(root.join("2026/2026-11-21 Beach")).unwrap();
    std::fs::copy(&a, root.join("2026/2026-11-21 Beach/DSC1.ARW")).unwrap();
    std::fs::remove_file(&a).unwrap();
    let r = run(root, Mode::Apply).unwrap();
    assert_eq!(r.moved, vec![(rp("2026/2026-11-21/DSC1.ARW"), rp("2026/2026-11-21 Beach/DSC1.ARW"))]);
}

#[test]
fn duplicates_and_unknowns_are_left_alone_and_reported() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    library::set_flag(&a, Some("pick")).unwrap();
    // Moved, and copied too: two files with its content.
    std::fs::create_dir_all(root.join("x")).unwrap();
    std::fs::copy(&a, root.join("x/DSC1.ARW")).unwrap();
    std::fs::rename(&a, root.join("x/DSC1 copy.ARW")).unwrap();
    // A photo whose identity was never noted (state written by hand), then deleted.
    std::fs::write(root.join(STATE_DIR).join("ratings.json"), r#"{"2026/2026-11-21/Gone.ARW": 3}"#).unwrap();
    let r = run(root, Mode::Apply).unwrap();
    assert!(r.moved.is_empty(), "{r:?}");
    assert_eq!(r.ambiguous, vec![rp("2026/2026-11-21/DSC1.ARW")]);
    assert_eq!(r.unknown, vec![rp("2026/2026-11-21/Gone.ARW")]);
    assert_eq!(library::load_flags(root).get("2026/2026-11-21/DSC1.ARW").map(String::as_str), Some("pick"), "untouched");
}

#[test]
fn a_photo_in_the_trash_keeps_its_state_for_put_back() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    library::set_flag(&a, Some("reject")).unwrap();
    std::fs::copy(&a, root.join("2026/2026-11-21/DSC1 copy.ARW")).unwrap(); // a twin that stays
    std::fs::write(root.join(STATE_DIR).join("trash-20261128-100000.tsv"), format!("{}\t/Trash/DSC1.ARW\n", a.display())).unwrap();
    std::fs::remove_file(&a).unwrap();
    assert!(run(root, Mode::Apply).unwrap().moved.is_empty());
    assert!(library::load_flags(root).contains_key("2026/2026-11-21/DSC1.ARW"));
}

// ---------- the whole library moved ----------

#[test]
fn a_moved_library_needs_nothing() {
    let d = tempfile::tempdir().unwrap();
    let old = d.path().join("E/Photos");
    std::fs::create_dir_all(old.join(STATE_DIR)).unwrap();
    let a = photo(&old, "2026/2026-11-21/DSC1.ARW", 1);
    mark_everything(&old, &a, 1);
    let new = d.path().join("F/Photos");
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&old, &new).unwrap();
    assert_carried(&new, &new.join("2026/2026-11-21/DSC1.ARW"), 1);
    assert_eq!(run(&new, Mode::Apply).unwrap(), Default::default());
}

#[test]
fn a_moved_library_is_found_again_by_its_id() {
    let d = tempfile::tempdir().unwrap();
    let (vol_e, vol_f) = (d.path().join("Volumes/E"), d.path().join("Volumes/F"));
    let old = vol_e.join("Pictures/Photos");
    std::fs::create_dir_all(old.join(STATE_DIR)).unwrap();
    let id = library::library_id(&old).unwrap();
    let catalogs = d.path().join("catalogs");
    crate::catalog::Catalog::refresh_in(&catalogs, &old).unwrap();
    // The drive comes back under another letter / mount point.
    std::fs::create_dir_all(&vol_f).unwrap();
    std::fs::rename(&vol_e, vol_f.join("..").join("G")).unwrap();
    let vol_g = d.path().join("Volumes/G");
    assert_eq!(library::find_moved(&old, &id, &[vol_f.clone(), vol_g.clone()]), vec![vol_g.join("Pictures/Photos")]);
    // Also when it moved into another folder on the volume.
    let mut s = crate::config::Settings::default();
    s.photos.dest = Some(old.clone());
    let notes = library::follow_moved(&mut s, &catalogs, &[vol_f.clone(), vol_g.clone()]);
    assert_eq!(s.photos.dest.as_deref(), Some(vol_g.join("Pictures/Photos").as_path()));
    assert_eq!(notes.len(), 1, "{notes:?}");
    // Another library on a drive is never taken for it, and two copies are only reported.
    std::fs::create_dir_all(vol_f.join("Other/.siftshot")).unwrap();
    std::fs::write(vol_f.join("Other/.siftshot/library-id"), "someone-else").unwrap();
    std::fs::create_dir_all(vol_f.join("Clone/.siftshot")).unwrap();
    std::fs::write(vol_f.join("Clone/.siftshot/library-id"), &id).unwrap();
    s.photos.dest = Some(old.clone());
    let notes = library::follow_moved(&mut s, &catalogs, &[vol_f, vol_g]);
    assert_eq!(s.photos.dest.as_deref(), Some(old.as_path()), "two places: not switched");
    assert!(notes[0].contains("2 places"), "{notes:?}");
}

// ---------- across libraries ----------

#[test]
fn copying_into_another_library_carries_everything() {
    let (d1, d2) = (lib(), lib());
    let (from, to) = (d1.path(), d2.path());
    let a = photo(from, "2026/2026-11-21/DSC1.ARW", 1);
    mark_everything(from, &a, 1);
    let b = photo(to, "Old/DSC1.ARW", 1); // the same content, under another name there
    let pairs = [(rp("2026/2026-11-21/DSC1.ARW"), rp("Old/DSC1.ARW"))];
    let got = copy(from, to, &pairs, Carry::everything());
    assert!(got.errors.is_empty(), "{got:?}");
    assert_carried(to, &b, 1);
    // Copying again changes nothing (never over what's there).
    let again = copy(from, to, &pairs, Carry::everything());
    assert_eq!(again.stores.get("people"), Some(&0));
    // Faces stay behind when the caller says so (sync without names-sync).
    let d3 = lib();
    photo(d3.path(), "x.ARW", 1);
    copy(from, d3.path(), &[(rp("2026/2026-11-21/DSC1.ARW"), rp("x.ARW"))], Carry { faces: Faces::Leave });
    assert!(!crate::people::Store::path(d3.path()).exists(), "no faces written");
    assert_eq!(library::load_flags(d3.path()).get("x.ARW").map(String::as_str), Some("pick"));
}

#[test]
fn importing_from_another_library_brings_its_state() {
    let t = tempfile::tempdir().unwrap();
    let card = crate::testkit::Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a");
    let (a, b) = (t.path().join("A"), t.path().join("B"));
    let opts = |dest: &Path| {
        let mut s = crate::config::Settings::default();
        s.photos.dest = Some(dest.to_path_buf());
        s.videos.enabled = false;
        crate::plan::PlanOptions::from_settings(&s)
    };
    crate::plan::execute(crate::plan::build(&card.root, &opts(&a)).unwrap(), &Default::default());
    let shot = walkdir::WalkDir::new(&a)
        .into_iter()
        .filter_entry(|e| !library::skip_app_dir(e))
        .flatten()
        .find(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("arw")))
        .unwrap()
        .into_path();
    library::set_rating(&shot, 5).unwrap();
    crate::develop::save_edit(&shot, &edit()).unwrap();
    // Library A is the source of an import into library B.
    let out = crate::plan::execute(crate::plan::build(&a, &opts(&b)).unwrap(), &Default::default());
    assert!(out.copied >= 1, "{:?}", out.errors);
    let rel = RelPath::from_abs(&a, &shot).unwrap();
    assert_eq!(library::load_ratings(&b).get(rel.as_str()), Some(&5), "{:?}", library::load_ratings(&b));
    assert_eq!(crate::develop::load_edits(&b).get(rel.as_str()), Some(&edit().sanitize()));
}

// ---------- sidecars carry the edit ----------

#[test]
fn a_sidecar_brings_the_edit_and_marks_to_a_library_without_them() {
    let d = lib();
    let root = d.path();
    let a = photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    let want = crate::xmp::Want {
        flag: Some("pick".into()),
        rating: Some(3),
        label: Some("Blue".into()),
        edit: edit(),
        keywords: Some(vec!["Places|Byron".into()]),
        iptc: library::Iptc { caption: Some("Sunrise".into()), ..Default::default() },
        frame: Some((1.5, 1)),
        ..Default::default()
    };
    let xml = crate::xmp::merge(None, "ARW", &want, Default::default(), "2026-11-28T10:00:00+10:00").unwrap().xml.unwrap();
    std::fs::write(root.join("2026/2026-11-21/DSC1.xmp"), xml).unwrap();
    assert_eq!(arrive(root, &[rp("2026/2026-11-21/DSC1.ARW")]).unwrap(), 1);
    let rel = "2026/2026-11-21/DSC1.ARW";
    assert_eq!(crate::develop::load_edits(root).get(rel), Some(&edit().sanitize()));
    assert_eq!(library::load_flags(root).get(rel).map(String::as_str), Some("pick"));
    assert_eq!(library::load_ratings(root).get(rel), Some(&3));
    assert_eq!(library::load_labels(root).get(rel).map(String::as_str), Some("Blue"));
    assert_eq!(library::load_keywords(root).get(rel), Some(&vec!["Places|Byron".to_string()]));
    assert_eq!(library::load_iptc(root).get(rel).and_then(|i| i.caption.clone()).as_deref(), Some("Sunrise"));
    // A photo with state of its own keeps it.
    library::set_rating(&a, 1).unwrap();
    assert_eq!(arrive(root, &[rp(rel)]).unwrap(), 0);
    assert_eq!(library::load_ratings(root).get(rel), Some(&1));
}

#[test]
fn a_photo_copied_in_by_hand_with_its_sidecar_is_picked_up_by_the_scan() {
    let d = lib();
    let root = d.path();
    run(root, Mode::Apply).unwrap(); // an earlier scan, a minute ago (no waiting on the clock)
    let lock = std::fs::OpenOptions::new().write(true).open(root.join(STATE_DIR).join(reattach::LOCK)).unwrap();
    lock.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
    photo(root, "2026/2026-11-21/DSC1.ARW", 1);
    let want = crate::xmp::Want { edit: edit(), frame: Some((1.5, 1)), ..Default::default() };
    let xml = crate::xmp::merge(None, "ARW", &want, Default::default(), "2026-11-28T10:00:00+10:00").unwrap().xml.unwrap();
    std::fs::write(root.join("2026/2026-11-21/DSC1.xmp"), xml).unwrap();
    let r = run(root, Mode::Apply).unwrap();
    assert_eq!(r.from_sidecars, 1, "{r:?}");
    assert_eq!(crate::develop::load_edits(root).get("2026/2026-11-21/DSC1.ARW"), Some(&edit().sanitize()));
}
