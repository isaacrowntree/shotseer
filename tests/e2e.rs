//! End-to-end tests of the import pipeline against synthetic Sony cards.
//!
//! Each test builds a card on disk with real TIFF/JPEG structures (EXIF
//! DateTimeOriginal), Sony clips with XML sidecars and THMBNL thumbnails,
//! then runs the same `plan::build` + `plan::execute` the app uses.

use siftshot::config::Settings;
use siftshot::plan::{self, Mode, PlanOptions, Progress, Skip};
use siftshot::testkit::*;
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

fn settings(photos: &Path, videos: Option<&Path>) -> Settings {
    let mut s = Settings::default();
    s.photos.dest = Some(photos.to_path_buf());
    s.videos.dest = videos.map(Path::to_path_buf);
    s.videos.enabled = videos.is_some();
    s
}

fn run(card: &Path, s: &Settings) -> (usize, plan::Outcome) {
    let p = plan::build(card, &PlanOptions::from_settings(s)).unwrap();
    let planned = p.copies.len();
    let out = plan::execute(p, &Progress::default());
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
    (planned, out)
}

fn files_under(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".siftshot")
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    v.sort();
    v
}

// ---------- tests ----------

#[test]
fn imports_by_shot_date_and_is_idempotent() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a")
        .shot("DSC00002", "2026:11:09 02:30:00", true, "b") // before 05:00 → still the 8th
        .shot("DSC00003", "2026:11:09 09:15:00", false, "c")
        .clip("C0001", "2026-10-30T19:23:11+10:00", "v1");
    let before = card.snapshot();
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let s = settings(&photos, Some(&videos));

    let (planned, out) = run(&card.root, &s);
    assert_eq!(planned, 7);
    assert_eq!(out.copied, 7);
    assert_eq!(
        files_under(&photos),
        [
            "2026/2026-11-08/DSC00001.ARW",
            "2026/2026-11-08/DSC00001.JPG",
            "2026/2026-11-08/DSC00002.ARW",
            "2026/2026-11-08/DSC00002.JPG",
            "2026/2026-11-09/DSC00003.ARW",
        ]
    );
    assert_eq!(files_under(&videos), ["2026/2026-10-30/C0001.MP4", "2026/2026-10-30/C0001M01.XML"]);
    // The clip's card thumbnail is carried into the video library for the browser.
    assert!(videos.join(".siftshot/thumbs/2026__2026-10-30__C0001.MP4.jpg").is_file());

    // Second run: nothing to do.
    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    assert_eq!(p.copies.len(), 0);
    assert!(p.skipped.iter().all(|(_, r)| *r == Skip::AlreadyImported));

    // The card is never written to.
    assert_eq!(card.snapshot(), before);
}

#[test]
fn reformatted_card_name_clash_gets_suffix_on_both_twins() {
    let t = tempfile::tempdir().unwrap();
    let photos = t.path().join("Photos");
    let s = settings(&photos, None);
    let c1 = Card::new(&t.path().join("card1"));
    c1.shot("DSC00001", "2026:11:08 12:00:00", true, "first");
    run(&c1.root, &s);
    // Camera reformatted: numbering restarts, same day, different photo.
    let c2 = Card::new(&t.path().join("card2"));
    c2.shot("DSC00001", "2026:11:08 18:00:00", true, "second");
    let (planned, _) = run(&c2.root, &s);
    assert_eq!(planned, 2);
    assert_eq!(
        files_under(&photos),
        [
            "2026/2026-11-08/DSC00001.ARW",
            "2026/2026-11-08/DSC00001.JPG",
            "2026/2026-11-08/DSC00001_1.ARW",
            "2026/2026-11-08/DSC00001_1.JPG",
        ]
    );
}

#[test]
fn raw_only_skips_twin_jpegs_but_keeps_lone_jpegs() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a").lone_jpeg("DSC00002", "2026:11:08 12:01:00", "b");
    let photos = t.path().join("Photos");
    let mut s = settings(&photos, None);
    s.photos.keep_companions = false;
    run(&card.root, &s);
    assert_eq!(files_under(&photos), ["2026/2026-11-08/DSC00001.ARW", "2026/2026-11-08/DSC00002.JPG"]);
}

#[test]
fn renamed_day_folder_keeps_receiving_that_day() {
    let t = tempfile::tempdir().unwrap();
    let photos = t.path().join("Photos");
    let s = settings(&photos, None);
    let c1 = Card::new(&t.path().join("card1"));
    c1.shot("DSC00001", "2026:11:08 12:00:00", false, "a");
    run(&c1.root, &s);
    fs::rename(photos.join("2026/2026-11-08"), photos.join("2026/2026-11-08 Fiesta del Sol")).unwrap();

    // Same card again (nothing new) plus a new card with another shot that day.
    assert_eq!(run(&c1.root, &s).0, 0);
    let c2 = Card::new(&t.path().join("card2"));
    c2.shot("DSC00050", "2026:11:08 20:00:00", false, "b");
    run(&c2.root, &s);
    assert_eq!(files_under(&photos), ["2026/2026-11-08 Fiesta del Sol/DSC00001.ARW", "2026/2026-11-08 Fiesta del Sol/DSC00050.ARW"]);
}

#[test]
fn dedupes_by_content_against_files_copied_by_hand() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", false, "a").shot("DSC00002", "2026:11:08 12:05:00", false, "b");
    let photos = t.path().join("Photos");
    // An old manual copy under Sony's folder name, no ledger.
    fs::create_dir_all(photos.join("100MSDCF")).unwrap();
    fs::copy(card.root.join("DCIM/100MSDCF/DSC00001.ARW"), photos.join("100MSDCF/DSC00001.ARW")).unwrap();
    let s = settings(&photos, None);
    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    assert_eq!(p.copies.len(), 1);
    assert!(matches!(&p.skipped[0].1, Skip::Duplicate(d) if d.ends_with("100MSDCF/DSC00001.ARW")));
}

#[test]
fn cancelled_import_resumes_where_it_stopped() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    for i in 1..=5 {
        card.shot(&format!("DSC0000{i}"), &format!("2026:11:08 12:0{i}:00"), false, &i.to_string());
    }
    let photos = t.path().join("Photos");
    let s = settings(&photos, None);
    // Leave a stale temp file from a crash where a real file would go.
    fs::create_dir_all(photos.join("2026/2026-11-08")).unwrap();
    fs::write(photos.join("2026/2026-11-08/.DSC00001.ARW.siftshot-part"), b"half").unwrap();

    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    let progress = Progress::default();
    progress.cancel.store(true, Ordering::Relaxed);
    let out = plan::execute(p, &progress);
    assert!(out.cancelled);
    assert_eq!(out.copied, 0);

    let (planned, out) = run(&card.root, &s);
    assert_eq!((planned, out.copied), (5, 5));
    assert_eq!(run(&card.root, &s).0, 0);
    assert_eq!(
        fs::read(photos.join("2026/2026-11-08/DSC00003.ARW")).unwrap(),
        fs::read(card.root.join("DCIM/100MSDCF/DSC00003.ARW")).unwrap()
    );
}

#[test]
fn photos_off_imports_only_videos() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a").clip("C0001", "2026-10-30T19:23:11+10:00", "v");
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let mut s = settings(&photos, Some(&videos));
    s.photos.enabled = false;
    s.videos.keep_companions = false;
    run(&card.root, &s);
    assert!(!photos.exists());
    assert_eq!(files_under(&videos), ["2026/2026-10-30/C0001.MP4"]);
}

#[test]
fn organize_moves_old_dump_into_layout_and_leaves_subfolders() {
    let t = tempfile::tempdir().unwrap();
    let photos = t.path().join("Photos");
    let dump = photos.join("100MSDCF");
    fs::create_dir_all(dump.join("Export/Client")).unwrap();
    fs::write(dump.join("DSC00001.ARW"), tiff_bytes("2024:06:04 07:04:28", b"x")).unwrap();
    fs::write(dump.join("Export/Client/edit.jpg"), jpeg_bytes("2024:06:04 07:04:28", b"edit")).unwrap();
    let mut opts = PlanOptions::from_settings(&settings(&photos, None));
    opts.mode = Mode::Move;
    let items = siftshot::card::scan_with(&dump, false);
    let p = plan::build_from_items(&dump, items, &opts).unwrap();
    let out = plan::execute(p, &Progress::default());
    assert_eq!(out.copied, 1);
    assert_eq!(files_under(&photos), ["100MSDCF/Export/Client/edit.jpg", "2024/2024-06-04/DSC00001.ARW"]);
}

#[test]
fn reads_shot_metadata_from_raw_and_jpeg() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(t.path());
    card.shot("DSC00001", "2026:11:08 11:47:46", true, "a");
    for f in ["DSC00001.ARW", "DSC00001.JPG"] {
        let m = siftshot::media::read_meta(&t.path().join("DCIM/100MSDCF").join(f)).unwrap();
        assert_eq!(m.taken.unwrap().to_string(), "2026-11-08 11:47:46");
        assert_eq!(m.model.as_deref(), Some("ILCE-7M5"));
    }
}

/// Real-card check, off by default: `SIFTSHOT_TEST_CARD=/mnt/h cargo test -- --ignored`.
/// Read-only: builds a plan into an empty temp library and checks every photo has an EXIF date.
#[test]
#[ignore]
fn real_card_dry_run() {
    let Some(root) = std::env::var_os("SIFTSHOT_TEST_CARD") else { return };
    let items = siftshot::card::scan(Path::new(&root));
    assert!(!items.is_empty());
    let undated: Vec<_> = items.iter().filter(|i| !i.kind.is_video() && !i.taken_exact).map(|i| i.name.clone()).collect();
    assert!(undated.is_empty(), "photos without EXIF date: {undated:?}");
    let t = tempfile::tempdir().unwrap();
    let s = settings(&t.path().join("P"), Some(&t.path().join("V")));
    let p = plan::build_from_items(Path::new(&root), items.clone(), &PlanOptions::from_settings(&s)).unwrap();
    assert_eq!(p.copies.len(), items.len());
}

#[test]
fn imports_only_selected_shots() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a").shot("DSC00002", "2026:11:08 12:01:00", true, "b");
    let photos = t.path().join("Photos");
    let s = settings(&photos, None);
    let items = siftshot::card::scan(&card.root);
    let pick = items.iter().find(|i| i.name == "DSC00002.ARW").unwrap().group.clone();
    let mut opts = PlanOptions::from_settings(&s);
    opts.only_groups = Some([pick].into_iter().collect());
    let p = plan::build_from_items(&card.root, items, &opts).unwrap();
    assert!(p.skipped.iter().filter(|(_, r)| *r == Skip::NotSelected).count() == 2);
    plan::execute(p, &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-08/DSC00002.ARW", "2026/2026-11-08/DSC00002.JPG"]);
    // The unticked shot is still new next time.
    assert_eq!(run(&card.root, &s).0, 2);
}

#[test]
fn names_new_day_folders_but_never_renames_existing_ones() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", false, "a").shot("DSC00002", "2026:11:09 12:00:00", false, "b");
    let photos = t.path().join("Photos");
    fs::create_dir_all(photos.join("2026/2026-11-09")).unwrap(); // already there, unnamed
    let s = settings(&photos, None);
    let mut opts = PlanOptions::from_settings(&s);
    opts.day_names.insert("2026-11-08".into(), "Fiesta del Sol: day 1?".into());
    opts.day_names.insert("2026-11-09".into(), "Fiesta del Sol day 2".into());
    let p = plan::build(&card.root, &opts).unwrap();
    plan::execute(p, &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-08 Fiesta del Sol day 1/DSC00001.ARW", "2026/2026-11-09/DSC00002.ARW"]);
}

#[test]
fn video_event_names_only_the_video_folders() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:21 09:30:00", false, "a").clip("C0001", "2026-11-21T09:06:00+10:00", "v");
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let s = settings(&photos, Some(&videos));
    let mut opts = PlanOptions::from_settings(&s);
    opts.video_names.insert("*".into(), "Grace City Church Baptisms - Malabar Beach".into());
    plan::execute(plan::build(&card.root, &opts).unwrap(), &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-21/DSC00001.ARW"]);
    assert!(files_under(&videos).iter().all(|f| f.starts_with("2026/2026-11-21 Grace City Church Baptisms - Malabar Beach/")));
    assert!(files_under(&videos).iter().any(|f| f.ends_with("C0001.MP4")));
}

#[test]
fn backup_mirrors_the_layout_and_verifies() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a").clip("C0001", "2026-10-30T19:23:11+10:00", "v");
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let (pb, vb) = (t.path().join("Backup/Photos"), t.path().join("Backup/Videos"));
    let mut s = settings(&photos, Some(&videos));
    s.photos.backup = Some(pb.clone());
    s.videos.backup = Some(vb.clone());
    s.verify = true;
    let (_, out) = run(&card.root, &s);
    assert_eq!((out.copied, out.backed_up), (4, 4));
    assert_eq!(out.verified, 8, "every primary and backup copy checksum-verified");
    assert_eq!(files_under(&pb), files_under(&photos));
    assert_eq!(files_under(&vb), files_under(&videos));
    assert_eq!(fs::read(pb.join("2026/2026-11-08/DSC00001.ARW")).unwrap(), fs::read(card.root.join("DCIM/100MSDCF/DSC00001.ARW")).unwrap());
    assert_eq!(run(&card.root, &s).0, 0);
}

#[test]
fn backup_drive_too_small_blocks_the_import() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", false, "a");
    let mut s = settings(&t.path().join("Photos"), None);
    s.photos.backup = Some(t.path().join("B"));
    let mut p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    assert!(p.fits());
    // Simulate a nearly full backup drive.
    p.summary.get_mut(&plan::Stream::Photos).unwrap().backup_free_bytes = Some(10);
    assert!(!p.fits());
}

// ---------- what the UI shows (siftshot::browse) ----------

#[test]
fn import_preview_folds_twins_into_shots_and_tracks_whats_new() {
    use siftshot::browse;
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    // A RAW+JPEG pair, a late-night shot that belongs to the previous day (5 am rollover), and a clip.
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a").shot("DSC00002", "2026:11:09 02:30:00", false, "b").clip(
        "C0001",
        "2026-11-08T19:23:11+10:00",
        "v",
    );
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let s = settings(&photos, Some(&videos));
    let opts = PlanOptions::from_settings(&s);
    let items = siftshot::card::scan(&card.root);
    let p = browse::preview_from(&card.root, &items, &plan::build_from_items(&card.root, items.clone(), &opts).unwrap(), &s);
    assert_eq!(p.total_shots, 3, "RAW+JPEG is one shot, the clip + its XML another");
    assert_eq!(p.new_shots, 3);
    assert_eq!(p.days.iter().map(|d| d.day.as_str()).collect::<Vec<_>>(), ["2026-11-08"], "02:30 on the 9th is the night of the 8th");
    let day = &p.days[0];
    assert_eq!(day.folder.as_deref(), Some("2026/2026-11-08"));
    assert_eq!(day.video_folder.as_deref(), Some("2026/2026-11-08"));
    let raw = day.shots.iter().find(|x| x.name == "DSC00001").unwrap();
    assert_eq!((raw.kind.as_str(), raw.files.len()), ("raw+jpeg", 2));
    assert!(raw.view.ends_with(".JPG"), "the viewer shows the camera JPEG when there is one");
    // After importing, the same card previews as already imported.
    run(&card.root, &s);
    let items = siftshot::card::scan(&card.root);
    let p = browse::preview_from(&card.root, &items, &plan::build_from_items(&card.root, items.clone(), &opts).unwrap(), &s);
    assert_eq!(p.new_shots, 0);
    assert!(p.days[0].shots.iter().all(|x| x.status == "imported"));
}

#[test]
fn library_days_list_folders_newest_first_with_a_cover() {
    use siftshot::browse;
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a").shot("DSC00002", "2026:11:08 12:01:00", true, "b").shot(
        "DSC00003",
        "2026:11:21 09:00:00",
        false,
        "c",
    );
    let photos = t.path().join("Photos");
    run(&card.root, &settings(&photos, None));
    fs::rename(photos.join("2026/2026-11-08"), photos.join("2026/2026-11-08 Fiesta del Sol")).unwrap();
    let days = browse::days(&photos);
    assert_eq!(days.iter().map(|d| (d.name.as_str(), d.shots)).collect::<Vec<_>>(), [("2026-11-21", 1), ("2026-11-08 Fiesta del Sol", 2)]);
    assert_eq!(days[1].year, "2026");
    assert!(days[1].cover.as_deref().is_some_and(|c| c.ends_with(".JPG")), "covers prefer the JPEG");
    assert_eq!(browse::shots_in(&photos.join("2026/2026-11-08 Fiesta del Sol")).len(), 2);
}

#[test]
fn several_cards_travel_as_one_source() {
    use siftshot::browse;
    let joined = std::path::PathBuf::from("H:\\|M:\\");
    assert_eq!(browse::roots_of(&joined), [std::path::PathBuf::from("H:\\"), std::path::PathBuf::from("M:\\")]);
    assert!(browse::card_info(&joined).label.starts_with("2 cards: "));
}

#[test]
fn testkit_photos_decode_like_camera_files() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.photo("DSC00001", "2026:11:08 12:00:00", 7, (1200, 800), 1);
    let raw = card.root.join("DCIM/100MSDCF/DSC00001.ARW");
    let img = siftshot::preview::decode(&raw, 600).expect("the RAW's embedded preview decodes");
    assert_eq!(img.dimensions(), (600, 400));
    assert_eq!(siftshot::media::read_meta(&raw).unwrap().model.as_deref(), Some("ILCE-7M5"));
}

#[test]
fn a_failed_backup_is_repaired_on_the_next_run() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "a");
    let (photos, backup) = (t.path().join("Photos"), t.path().join("Backup"));
    fs::write(&backup, b"a file where the backup folder should be").unwrap(); // the backup can't be written
    let mut s = settings(&photos, None);
    s.photos.backup = Some(backup.clone());
    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    let out = plan::execute(p, &Progress::default());
    assert_eq!(out.copied, 2, "the library copy still lands");
    assert_eq!(out.errors.len(), 2, "both backups failed");
    // The drive problem is fixed: the next run mirrors what's missing, and imports nothing twice.
    fs::remove_file(&backup).unwrap();
    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    assert_eq!(p.summary[&plan::Stream::Photos].new_files, 0, "nothing new to import");
    let out = plan::execute(p, &Progress::default());
    assert_eq!((out.copied, out.backed_up, out.errors.len()), (0, 2, 0));
    assert_eq!(files_under(&backup), files_under(&photos));
}

#[test]
fn the_same_shot_twice_in_one_import_lands_once() {
    let t = tempfile::tempdir().unwrap();
    // Two card slots recording the same shots, imported together as one folder.
    let (a, b) = (Card::new(&t.path().join("src/slot1")), Card::new(&t.path().join("src/slot2")));
    a.shot("DSC00001", "2026:11:08 12:00:00", false, "same");
    b.shot("DSC00001", "2026:11:08 12:00:00", false, "same");
    let photos = t.path().join("Photos");
    let s = settings(&photos, None);
    let p = plan::build(&t.path().join("src"), &PlanOptions::from_settings(&s)).unwrap();
    plan::execute(p, &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-08/DSC00001.ARW"]);
}

#[test]
fn live_photo_stills_are_kept_with_companions_off() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    // An iPhone Live Photo: IMG_0001.HEIC (+ its .MOV); and a RAW+JPEG pair.
    card.lone_jpeg("IMG_0001", "2026:11:08 12:00:00", "still");
    fs::rename(card.root.join("DCIM/100MSDCF/IMG_0001.JPG"), card.root.join("DCIM/100MSDCF/IMG_0001.HEIC")).unwrap();
    fs::write(card.root.join("DCIM/100MSDCF/IMG_0001.MOV"), b"live motion").unwrap();
    card.shot("DSC00002", "2026:11:08 12:01:00", true, "pair");
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let mut s = settings(&photos, Some(&videos));
    s.photos.keep_companions = false;
    run(&card.root, &s);
    let got = files_under(&photos);
    assert!(got.iter().any(|f| f.ends_with("IMG_0001.HEIC")), "the Live Photo still is a photo, not a companion: {got:?}");
    assert!(!got.iter().any(|f| f.ends_with("DSC00002.JPG")), "a RAW's JPEG twin is still left out: {got:?}");
}

#[test]
fn a_different_file_at_the_backup_path_is_refused_not_trusted() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", false, "new");
    let (photos, backup) = (t.path().join("Photos"), t.path().join("Backup"));
    // An old, different photo of exactly the same size sits at the backup path.
    let theirs = siftshot::testkit::tiff_bytes("2026:11:08 12:00:00", "raw-old".repeat(50).as_bytes());
    let ours = fs::read(card.root.join("DCIM/100MSDCF/DSC00001.ARW")).unwrap();
    assert_eq!(theirs.len(), ours.len());
    fs::create_dir_all(backup.join("2026/2026-11-08")).unwrap();
    fs::write(backup.join("2026/2026-11-08/DSC00001.ARW"), &theirs).unwrap();
    let mut s = settings(&photos, None);
    s.photos.backup = Some(backup.clone());
    let out = plan::execute(plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap(), &Progress::default());
    assert_eq!(out.backed_up, 0);
    assert!(out.errors.iter().any(|(_, e)| e.contains("different content")), "{:?}", out.errors);
}

/// Damaged files (truncated, bytes flipped) must never panic or hang the decoders.
#[test]
fn damaged_files_never_crash_the_decoders() {
    let t = tempfile::tempdir().unwrap();
    let pic = siftshot::preview::encode_jpeg(&siftshot::testkit::picture(1, 320, 200), 80).unwrap();
    let raw = siftshot::testkit::raw_bytes("2026:11:08 12:00:00", Some(&pic), b"x");
    let jpg = siftshot::testkit::with_exif(&pic, "2026:11:08 12:00:00");
    let mut seed = 0x9E3779B97F4A7C15u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (name, good) in [("a.ARW", &raw), ("a.DNG", &raw), ("a.JPG", &jpg), ("a.MP4", &raw)] {
        for round in 0..60 {
            let mut b = good.clone();
            if round % 3 == 0 {
                b.truncate((rnd() as usize) % b.len().max(1));
            }
            for _ in 0..(1 + rnd() % 8) {
                let i = (rnd() as usize) % b.len().max(1);
                if let Some(x) = b.get_mut(i) {
                    *x = rnd() as u8;
                }
            }
            let p = t.path().join(name);
            fs::write(&p, &b).unwrap();
            let _ = siftshot::preview::decode(&p, 256);
            let _ = siftshot::media::shot_time(&p);
            let _ = siftshot::ljpeg::decode(&b);
        }
    }
}
