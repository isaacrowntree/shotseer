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
    opts.video_names.insert("*".into(), "Beach Wedding - Byron Bay".into());
    plan::execute(plan::build(&card.root, &opts).unwrap(), &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-21/DSC00001.ARW"]);
    assert!(files_under(&videos).iter().all(|f| f.starts_with("2026/2026-11-21 Beach Wedding - Byron Bay/")));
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
    let p = browse::preview_from(&card.root, &items, &plan::build_from_items(&card.root, items.clone(), &opts).unwrap(), &s, vec![]);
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
    let p = browse::preview_from(&card.root, &items, &plan::build_from_items(&card.root, items.clone(), &opts).unwrap(), &s, vec![]);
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
    // Two synthetic cards (never real drive letters: a test must not touch the user's card readers).
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (Card::new(&t.path().join("a")), Card::new(&t.path().join("b")));
    let joined = std::path::PathBuf::from(format!("{}|{}", a.root.display(), b.root.display()));
    assert_eq!(browse::roots_of(&joined), [a.root.clone(), b.root.clone()]);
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
fn a_name_taken_on_the_backup_drive_gets_a_suffix_there_and_in_the_library() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", true, "new");
    let (photos, backup) = (t.path().join("Photos"), t.path().join("Backup"));
    // An old, different photo of exactly the same size sits at the backup path.
    let theirs = siftshot::testkit::tiff_bytes("2026:11:08 12:00:00", "raw-old".repeat(50).as_bytes());
    let ours = fs::read(card.root.join("DCIM/100MSDCF/DSC00001.ARW")).unwrap();
    assert_eq!(theirs.len(), ours.len());
    fs::create_dir_all(backup.join("2026/2026-11-08")).unwrap();
    fs::write(backup.join("2026/2026-11-08/DSC00001.ARW"), &theirs).unwrap();
    let mut s = settings(&photos, None);
    s.photos.backup = Some(backup.clone());
    let (_, out) = run(&card.root, &s);
    assert_eq!(out.backed_up, 2);
    assert_eq!(files_under(&photos), ["2026/2026-11-08/DSC00001_1.ARW", "2026/2026-11-08/DSC00001_1.JPG"], "RAW and JPEG share the suffix");
    assert_eq!(fs::read(backup.join("2026/2026-11-08/DSC00001.ARW")).unwrap(), theirs, "theirs untouched");
    assert_eq!(fs::read(backup.join("2026/2026-11-08/DSC00001_1.ARW")).unwrap(), ours);
}

#[test]
fn a_different_file_at_the_backup_path_is_refused_not_trusted_and_retried() {
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", false, "new");
    let (photos, backup) = (t.path().join("Photos"), t.path().join("Backup"));
    let mut s = settings(&photos, None);
    s.photos.backup = Some(backup.clone());
    run(&card.root, &s);
    // Later something else of exactly the same size (and another time) replaces the mirror.
    let mirror = backup.join("2026/2026-11-08/DSC00001.ARW");
    let theirs = siftshot::testkit::tiff_bytes("2026:11:08 12:00:00", "raw-old".repeat(50).as_bytes());
    fs::write(&mirror, &theirs).unwrap();
    fs::File::options()
        .write(true)
        .open(&mirror)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000)))
        .unwrap();
    // Existence isn't enough: the repair is planned, and refused loudly rather than trusted.
    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).unwrap();
    assert_eq!(p.copies.iter().filter(|c| c.backup_only).count(), 1);
    assert!(p.summary[&plan::Stream::Photos].backup_bytes > 0, "repairs count against the backup's free space");
    let out = plan::execute(p, &Progress::default());
    assert_eq!(out.backed_up, 0);
    assert!(out.errors.iter().any(|(_, e)| e.contains("different content")), "{:?}", out.errors);
    assert_eq!(fs::read(&mirror).unwrap(), theirs);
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
        }
    }
}

// ---------- merge (reorganising old dumps) ----------

fn merge_opts(t: &Path) -> siftshot::merge::MergeOptions {
    siftshot::merge::MergeOptions::new(t.join("Photos"), t.join("Exports"), &Settings::default())
}

#[test]
fn an_undone_merge_can_be_merged_again() {
    use siftshot::merge;
    let t = tempfile::tempdir().unwrap();
    let dump = t.path().join("old/100MSDCF");
    fs::create_dir_all(&dump).unwrap();
    fs::write(dump.join("DSC00001.ARW"), tiff_bytes("2024:06:04 07:04:28", b"one")).unwrap();
    let o = merge_opts(t.path());
    let out = merge::execute(merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap(), &o, None, &Progress::default()).unwrap();
    assert_eq!(out.moved, 1);
    let ledger = t.path().join("Photos/.siftshot/imported.tsv");
    assert!(fs::read_to_string(&ledger).unwrap().contains("DSC00001.ARW|"));
    let (n, errors) = merge::undo(&out.log).unwrap();
    assert_eq!((n, errors.len()), (1, 0));
    assert!(dump.join("DSC00001.ARW").is_file());
    assert!(!fs::read_to_string(&ledger).unwrap().contains("DSC00001.ARW|"), "undo takes it out of the ledger");
    let again = merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap();
    assert_eq!(again.originals.copies.len(), 1, "not skipped as already imported");
}

#[test]
fn a_file_moved_back_out_by_hand_is_organised_again() {
    use siftshot::merge;
    let t = tempfile::tempdir().unwrap();
    let dump = t.path().join("old/100MSDCF");
    fs::create_dir_all(&dump).unwrap();
    fs::write(dump.join("DSC00001.ARW"), tiff_bytes("2024:06:04 07:04:28", b"one")).unwrap();
    let o = merge_opts(t.path());
    merge::execute(merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap(), &o, None, &Progress::default()).unwrap();
    fs::create_dir_all(&dump).unwrap(); // the merge tidied the emptied dump away
    fs::rename(t.path().join("Photos/2024/2024-06-04/DSC00001.ARW"), dump.join("DSC00001.ARW")).unwrap();
    let again = merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap();
    assert_eq!(again.originals.copies.len(), 1, "the ledger points at nothing: not imported");
    assert!(again.already_imported.is_empty());
}

#[test]
fn a_merge_reports_what_it_already_organised() {
    use siftshot::merge;
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("old/100MSDCF"), t.path().join("older/100MSDCF"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let raw = tiff_bytes("2024:06:04 07:04:28", b"one");
    fs::write(a.join("DSC00001.ARW"), &raw).unwrap();
    let o = merge_opts(t.path());
    merge::execute(merge::plan_merge(std::slice::from_ref(&a), &[], &o).unwrap(), &o, None, &Progress::default()).unwrap();
    fs::write(b.join("DSC00001.ARW"), &raw).unwrap(); // the same shot in another dump
    let p = merge::plan_merge(std::slice::from_ref(&b), &[], &o).unwrap();
    assert!(p.originals.copies.is_empty());
    assert_eq!(p.already_imported, [b.join("DSC00001.ARW")]);
}

#[test]
fn a_duplicate_jpeg_never_holds_back_a_unique_raw() {
    use siftshot::merge;
    let t = tempfile::tempdir().unwrap();
    let dump = t.path().join("old/100MSDCF");
    fs::create_dir_all(&dump).unwrap();
    let (raw, jpg) = (tiff_bytes("2024:06:04 07:04:28", b"raw"), jpeg_bytes("2024:06:04 07:04:28", b"jpg"));
    fs::write(dump.join("DSC00001.ARW"), &raw).unwrap();
    fs::write(dump.join("DSC00001.JPG"), &jpg).unwrap();
    // The library already has the JPEG (an earlier JPEG-only import), not the RAW.
    let have = t.path().join("Photos/2024/2024-06-04");
    fs::create_dir_all(&have).unwrap();
    fs::write(have.join("IMG_JPEG.JPG"), &jpg).unwrap();
    let o = merge_opts(t.path());
    let p = merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap();
    assert_eq!(p.originals.copies.iter().map(|c| c.item.name.as_str()).collect::<Vec<_>>(), ["DSC00001.ARW"], "the only RAW moves");
    assert_eq!(p.duplicates, [(dump.join("DSC00001.JPG"), have.join("IMG_JPEG.JPG"))]);
    assert_eq!(p.duplicate_bytes(), jpg.len() as u64);

    // The other way round: a duplicate RAW keeps its JPEG with it, but that JPEG isn't a duplicate.
    fs::remove_file(have.join("IMG_JPEG.JPG")).unwrap();
    fs::write(have.join("OTHER.ARW"), &raw).unwrap();
    let p = merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap();
    assert!(p.originals.copies.is_empty());
    assert_eq!(p.duplicates.len(), 2);
    assert_eq!(p.exact_duplicates().count(), 1);
    assert_eq!(p.duplicate_bytes(), raw.len() as u64, "only bytes with a copy kept elsewhere count as deletable");
}

// ---------- robustness of the import ----------

#[cfg(unix)]
#[test]
fn one_unreadable_file_never_aborts_the_import() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.shot("DSC00001", "2026:11:08 12:00:00", false, "a").shot("DSC00002", "2026:11:08 12:01:00", false, "b");
    let photos = t.path().join("Photos");
    // A library file of the same size that can't be read, and a card file that can't be read.
    let odd = photos.join("Other/LOCKED.ARW");
    fs::create_dir_all(odd.parent().unwrap()).unwrap();
    fs::write(&odd, fs::read(card.root.join("DCIM/100MSDCF/DSC00001.ARW")).unwrap().iter().map(|b| b ^ 1).collect::<Vec<_>>()).unwrap();
    let bad = card.root.join("DCIM/100MSDCF/DSC00002.ARW");
    for p in [&odd, &bad] {
        fs::set_permissions(p, fs::Permissions::from_mode(0o000)).unwrap();
    }
    if fs::read(&bad).is_ok() {
        return; // running as root: permissions don't stop reads
    }
    let s = settings(&photos, None);
    let p = plan::build(&card.root, &PlanOptions::from_settings(&s)).expect("the plan is made despite unreadable files");
    assert_eq!(p.copies.len(), 2);
    let out = plan::execute(p, &Progress::default());
    assert_eq!(out.copied, 1);
    assert_eq!(out.errors.len(), 1, "the unreadable file reports its own error: {:?}", out.errors);
    assert!(out.errors[0].0.ends_with("DSC00002.ARW"));
    fs::set_permissions(&odd, fs::Permissions::from_mode(0o644)).unwrap();
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn a_torn_ledger_line_is_ignored_and_never_glued_to_the_next() {
    let t = tempfile::tempdir().unwrap();
    let state = t.path().join(".siftshot");
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("imported.tsv"), "A.ARW|1|20260101T000000\t2026/a.ARW\nB.ARW|2|20260101T000000\t2026/b.A").unwrap();
    let mut lib = siftshot::library::Library::open(t.path(), &[]).unwrap();
    assert!(lib.in_ledger("A.ARW|1|20260101T000000"));
    assert!(!lib.in_ledger("B.ARW|2|20260101T000000"), "a line a crash cut short doesn't count");
    lib.record("C.ARW|3|20260101T000000", &t.path().join("2026/c.ARW"), 3).unwrap();
    assert_eq!(
        fs::read_to_string(state.join("imported.tsv")).unwrap(),
        "A.ARW|1|20260101T000000\t2026/a.ARW\nC.ARW|3|20260101T000000\t2026/c.ARW\n"
    );
    let lib = siftshot::library::Library::open(t.path(), &[]).unwrap();
    assert!(lib.in_ledger("C.ARW|3|20260101T000000"));
}

#[test]
fn dual_slot_raw_and_jpeg_on_two_cards_are_twins() {
    use siftshot::browse;
    let t = tempfile::tempdir().unwrap();
    // A Sony body writing RAW to slot 1 and JPEG to slot 2.
    let (a, b) = (Card::new(&t.path().join("slot1")), Card::new(&t.path().join("slot2")));
    a.shot("DSC00001", "2026:11:08 12:00:00", false, "x");
    b.lone_jpeg("DSC00001", "2026:11:08 12:00:00", "x");
    let mut items = siftshot::card::scan(&a.root);
    items.extend(siftshot::card::scan(&b.root));
    assert_eq!(items[0].group, items[1].group);
    assert_eq!(browse::shots_from(&items).len(), 1, "one shot: raw+jpeg");
    let photos = t.path().join("Photos");
    let mut s = settings(&photos, None);
    s.photos.keep_companions = false;
    let p = plan::build_from_items(&a.root, items.clone(), &PlanOptions::from_settings(&s)).unwrap();
    assert!(p.skipped.iter().any(|(i, r)| i.name == "DSC00001.JPG" && *r == Skip::CompanionOff), "RAW only leaves the JPEG twin out");
    // With JPEGs kept and the name already taken, both twins get the same suffix.
    fs::create_dir_all(photos.join("2026/2026-11-08")).unwrap();
    fs::write(photos.join("2026/2026-11-08/DSC00001.ARW"), b"an older, different photo").unwrap();
    s.photos.keep_companions = true;
    plan::execute(plan::build_from_items(&a.root, items, &PlanOptions::from_settings(&s)).unwrap(), &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-08/DSC00001.ARW", "2026/2026-11-08/DSC00001_1.ARW", "2026/2026-11-08/DSC00001_1.JPG"]);
}

#[test]
fn two_bodies_with_the_same_file_names_on_two_cards_both_land() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (Card::new(&t.path().join("a")), Card::new(&t.path().join("b")));
    a.shot("DSC00001", "2026:11:08 12:00:00", true, "body-a");
    b.shot("DSC00001", "2026:11:08 15:30:00", true, "body-b");
    let mut items = siftshot::card::scan(&a.root);
    items.extend(siftshot::card::scan(&b.root));
    let photos = t.path().join("Photos");
    let mut s = settings(&photos, None);
    s.photos.keep_companions = false;
    let out = plan::execute(plan::build_from_items(&a.root, items, &PlanOptions::from_settings(&s)).unwrap(), &Progress::default());
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(files_under(&photos), ["2026/2026-11-08/DSC00001.ARW", "2026/2026-11-08/DSC00001_1.ARW"]);
}

#[test]
fn a_live_photo_is_two_shots_one_per_library() {
    use siftshot::browse;
    let t = tempfile::tempdir().unwrap();
    let card = Card::new(&t.path().join("card"));
    card.lone_jpeg("IMG_0001", "2026:11:08 12:00:00", "still");
    fs::rename(card.root.join("DCIM/100MSDCF/IMG_0001.JPG"), card.root.join("DCIM/100MSDCF/IMG_0001.HEIC")).unwrap();
    fs::write(card.root.join("DCIM/100MSDCF/IMG_0001.MOV"), b"live motion").unwrap();
    let (photos, videos) = (t.path().join("Photos"), t.path().join("Videos"));
    let s = settings(&photos, Some(&videos));
    let items = siftshot::card::scan(&card.root);
    let opts = PlanOptions::from_settings(&s);
    let p = browse::preview_from(&card.root, &items, &plan::build_from_items(&card.root, items.clone(), &opts).unwrap(), &s, vec![]);
    let shots: Vec<_> = p.days.iter().flat_map(|d| &d.shots).collect();
    assert_eq!(shots.len(), 2);
    let (still, clip) = (shots.iter().find(|x| x.stream == "photos").unwrap(), shots.iter().find(|x| x.stream == "videos").unwrap());
    assert_ne!(still.id, clip.id);
    assert_eq!(still.target.as_deref(), Some("2026/2026-11-08"));
    // Ticking only the still imports only the still.
    let mut opts = opts;
    opts.only_groups = Some([still.id.clone()].into_iter().collect());
    plan::execute(plan::build_from_items(&card.root, items, &opts).unwrap(), &Progress::default());
    assert_eq!(files_under(&photos), ["2026/2026-11-08/IMG_0001.HEIC"]);
    assert!(!videos.exists());
}

/// A minimal HEIF (Sony .HIF / iPhone .HEIC): ftyp, meta { iinf { infe Exif }, iloc }, mdat { Exif }.
fn heif_bytes(taken: &str) -> Vec<u8> {
    fn bx(ty: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut b = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(ty);
        b.extend(payload);
        b
    }
    fn full(ty: &[u8; 4], v: u8, payload: &[u8]) -> Vec<u8> {
        bx(ty, &[&[v, 0, 0, 0][..], payload].concat())
    }
    let mut exif = vec![0, 0, 0, 6];
    exif.extend(b"Exif\0\0");
    exif.extend(tiff_bytes(taken, b"heif"));
    let ftyp = bx(b"ftyp", b"heix\0\0\0\0mif1heic");
    let infe = full(b"infe", 2, &[&1u16.to_be_bytes()[..], &[0, 0], b"Exif", b"\0"].concat());
    let iinf = full(b"iinf", 0, &[&1u16.to_be_bytes()[..], &infe].concat());
    // iloc v0: 4-byte offsets and lengths, no base offset; item 1, one extent.
    let iloc = |off: u32| {
        let p = [
            &[0x44, 0x00][..],
            &1u16.to_be_bytes(),
            &1u16.to_be_bytes(),
            &[0, 0],
            &1u16.to_be_bytes(),
            &off.to_be_bytes(),
            &(exif.len() as u32).to_be_bytes(),
        ]
        .concat();
        full(b"iloc", 0, &p)
    };
    let meta_len = full(b"meta", 0, &[iinf.clone(), iloc(0)].concat()).len();
    let off = (ftyp.len() + meta_len + 8) as u32;
    let meta = full(b"meta", 0, &[iinf, iloc(off)].concat());
    [ftyp, meta, bx(b"mdat", &exif)].concat()
}

#[test]
fn heif_shot_time_comes_from_its_exif_item() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("DSC00001.HIF");
    fs::write(&p, heif_bytes("2026:11:08 23:59:30")).unwrap();
    assert_eq!(siftshot::media::shot_time(&p).unwrap().to_string(), "2026-11-08 23:59:30");
    assert!(siftshot::media::Item::from_path(&p).unwrap().taken_exact);
    assert_eq!(siftshot::media::read_meta(&p).unwrap().model.as_deref(), Some("ILCE-7M5"));
}

// ---------- DNG develop and edits: damaged input never takes the process down ----------

/// A minimal raw DNG 1.4: one CFA IFD (RGGB, 12-bit), lossless-JPEG tiles (craft-raw's encoder), DefaultCropSize, ActiveArea,
/// ColorMatrix1, AsShotNeutral, a HueSatMap and a ProfileToneCurve.
fn dng_bytes(w: u32, h: u32, tile: u32) -> Vec<u8> {
    let (across, down) = (w.div_ceil(tile), h.div_ceil(tile));
    let tiles: Vec<Vec<u8>> = (0..across * down)
        .map(|k| {
            let (tx, ty) = ((k % across) * tile, (k / across) * tile);
            let data: Vec<u16> = (0..tile * tile).map(|i| (200 + ((tx + i % tile) * 37 + (ty + i / tile) * 91) % 3000) as u16).collect();
            craft_raw::ljpeg::encode(&data, tile as usize / 2, tile as usize, 2, 12, 1, 0)
        })
        .collect();
    let mut b = b"II*\0".to_vec();
    let (mut blob, mut offs, mut lens) = (vec![], vec![], vec![]);
    for t in &tiles {
        offs.push(8 + blob.len() as u32);
        lens.push(t.len() as u32);
        blob.extend(t);
        if blob.len() % 2 == 1 {
            blob.push(0);
        }
    }
    let ifd_at = 8 + blob.len();
    b.extend((ifd_at as u32).to_le_bytes());
    b.extend(blob);
    let le32 = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let le16 = |v: &[u16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let f32s = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let srat = |v: &[f64]| {
        v.iter().flat_map(|x| [((x * 10000.0).round() as i32).to_le_bytes(), 10000i32.to_le_bytes()].concat()).collect::<Vec<u8>>()
    };
    let n = offs.len() as u32;
    let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
        (0x00FE, 4, 1, le32(&[0])),
        (0x0100, 4, 1, le32(&[w])),
        (0x0101, 4, 1, le32(&[h])),
        (0x0103, 3, 1, le16(&[7])),
        (0x0106, 3, 1, le16(&[32803])),
        (0x0115, 3, 1, le16(&[1])),
        (0x0142, 4, 1, le32(&[tile])),
        (0x0143, 4, 1, le32(&[tile])),
        (0x0144, 4, n, le32(&offs)),
        (0x0145, 4, n, le32(&lens)),
        (0x828D, 3, 2, le16(&[2, 2])),
        (0x828E, 1, 4, vec![0, 1, 1, 2]),
        (0xC612, 1, 4, vec![1, 4, 0, 0]),
        (0xC61D, 4, 1, le32(&[4095])),
        (0xC620, 4, 2, le32(&[w - 4, h - 4])),
        (0xC621, 10, 9, srat(&[0.8, -0.2, -0.1, -0.4, 1.3, 0.1, -0.1, 0.2, 0.6])),
        (0xC628, 10, 3, srat(&[0.5, 1.0, 0.7])),
        (0xC68D, 4, 4, le32(&[0, 0, h, w])),
        (0xC6F9, 4, 3, le32(&[2, 2, 1])),
        (0xC6FA, 11, 12, f32s(&[0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0])),
        (0xC6FC, 11, 8, f32s(&[0.0, 0.0, 0.25, 0.3, 0.75, 0.8, 1.0, 1.0])),
    ];
    let data_at = ifd_at + 2 + 12 * entries.len() + 4;
    let mut ifd = (entries.len() as u16).to_le_bytes().to_vec();
    let mut data = vec![];
    for (tag, ty, count, p) in &entries {
        ifd.extend(tag.to_le_bytes());
        ifd.extend(ty.to_le_bytes());
        ifd.extend(count.to_le_bytes());
        if p.len() <= 4 {
            let mut v = p.clone();
            v.resize(4, 0);
            ifd.extend(v);
        } else {
            ifd.extend(((data_at + data.len()) as u32).to_le_bytes());
            data.extend(p);
            if data.len() % 2 == 1 {
                data.push(0);
            }
        }
    }
    ifd.extend(0u32.to_le_bytes());
    b.extend(ifd);
    b.extend(data);
    b
}

/// Point tag `tag` of [`dng_bytes`]'s IFD at new data appended to the file.
fn retag(b: &mut Vec<u8>, tag: u16, ty: u16, count: u32, data: &[u8]) {
    let at = b.len() as u32;
    b.extend(data);
    let ifd = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
    let n = u16::from_le_bytes(b[ifd..ifd + 2].try_into().unwrap()) as usize;
    let e = (0..n).map(|k| ifd + 2 + k * 12).find(|&e| u16::from_le_bytes(b[e..e + 2].try_into().unwrap()) == tag).unwrap();
    b[e + 2..e + 4].copy_from_slice(&ty.to_le_bytes());
    b[e + 4..e + 8].copy_from_slice(&count.to_le_bytes());
    b[e + 8..e + 12].copy_from_slice(&at.to_le_bytes());
}

#[test]
fn a_raw_dng_develops() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("a.DNG");
    fs::write(&p, dng_bytes(64, 48, 32)).unwrap();
    let img = siftshot::dng::develop(&p, 256).expect("develops");
    assert_eq!(img.dimensions(), (60, 44), "DefaultCropSize");
    assert_eq!(siftshot::preview::decode(&p, 30).unwrap().dimensions(), (30, 22));
}

#[test]
fn hostile_dng_tags_are_refused_not_obeyed() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("a.DNG");
    let good = dng_bytes(64, 48, 32);
    let le32 = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    // Each case: what develops (its size), or None when the file is refused.
    type Case = (&'static str, Vec<u8>, Option<(u32, u32)>);
    let mut cases: Vec<Case> = vec![];
    // Far more tiles than slots, all at the same offset (each would be decoded and kept).
    let mut b = good.clone();
    retag(&mut b, 0x0144, 4, 100_000, &le32(&vec![8; 100_000]));
    retag(&mut b, 0x0145, 4, 100_000, &le32(&vec![64; 100_000]));
    cases.push(("100 000 tiles", b, None));
    // DefaultCropSize 1e30 (FLOAT): craft-raw keeps the whole active area, as for any crop that doesn't fit.
    let mut b = good.clone();
    retag(&mut b, 0xC620, 11, 2, &[1e30f32.to_le_bytes(), 1e30f32.to_le_bytes()].concat());
    cases.push(("crop 1e30", b, Some((64, 48))));
    // ActiveArea past the image, and NaN: the whole image is the area, the crop inside it kept.
    let mut b = good.clone();
    retag(&mut b, 0xC68D, 4, 4, &le32(&[0, 0, u32::MAX, u32::MAX]));
    cases.push(("area past the image", b, Some((60, 44))));
    let mut b = good.clone();
    retag(&mut b, 0xC68D, 11, 4, &[f32::NAN.to_le_bytes(), 0f32.to_le_bytes(), 48f32.to_le_bytes(), 64f32.to_le_bytes()].concat());
    cases.push(("NaN area", b, Some((60, 44))));
    // HueSatMapDims as DOUBLE 2^63 × 2 × 1: the map is dropped, the photo still develops.
    let mut b = good.clone();
    retag(&mut b, 0xC6F9, 12, 3, &[2f64.powi(63).to_le_bytes(), 2f64.to_le_bytes(), 1f64.to_le_bytes()].concat());
    cases.push(("huge hue/sat dims", b, Some((60, 44))));
    // A million-point tone curve: refused (treated as absent), not interpolated 4097 × 1M times.
    let mut b = good.clone();
    let curve: Vec<u8> = (0..2_000_000u32).flat_map(|i| ((i / 2) as f32 / 1e6).to_le_bytes()).collect();
    retag(&mut b, 0xC6FC, 11, 2_000_000, &curve);
    cases.push(("million-point curve", b, Some((60, 44))));
    for (what, b, develops) in &cases {
        fs::write(&p, b).unwrap();
        let started = std::time::Instant::now();
        let got = siftshot::dng::develop(&p, 256);
        assert_eq!(got.map(|i| i.dimensions()), *develops, "{what}");
        assert!(started.elapsed().as_secs() < 5, "{what} took {:?}", started.elapsed());
    }
}

#[test]
fn damaged_dngs_never_crash_the_developer() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("a.DNG");
    let good = dng_bytes(64, 48, 32);
    let mut seed = 0x2545F4914F6CDD1Du64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..300 {
        let mut b = good.clone();
        if round % 4 == 0 {
            b.truncate((rnd() as usize) % b.len());
        }
        for _ in 0..(1 + rnd() % 6) {
            let i = (rnd() as usize) % b.len().max(1);
            if let Some(x) = b.get_mut(i) {
                *x = if round % 2 == 0 { rnd() as u8 } else { 0xFF };
            }
        }
        fs::write(&p, &b).unwrap();
        // Called directly (preview::decode would also catch a panic and hide it).
        let _ = siftshot::dng::develop(&p, 64);
        let _ = siftshot::dng::develop(&p, 4096);
        let _ = siftshot::preview::decode(&p, 64);
    }
}

#[test]
fn crops_are_clamped_inside_the_frame() {
    use siftshot::develop::{Edit, clamp_crop, geometry};
    let img = siftshot::testkit::picture(3, 30, 20);
    let crop = |c: [f32; 4]| geometry(&img, &Edit { crop: Some(c), ..Default::default() }).dimensions();
    assert_eq!(crop([0.0, 0.0, 1000.0, 1000.0]), (30, 20), "never bigger than the frame");
    assert_eq!(crop([0.5, 0.5, 1.0, 1.0]), (15, 10));
    assert_eq!(crop([f32::NAN, 0.0, 0.5, 0.5]), (30, 20), "NaN: no crop");
    assert_eq!(crop([0.2, 0.2, -1.0, 0.5]), (30, 20), "nothing left: no crop");
    assert_eq!(clamp_crop([-1.0, 2.0, 0.5, 0.5]), None);
    assert_eq!(clamp_crop([-1.0, 0.0, 0.5, 0.5]), Some([0.0, 0.0, 0.5, 0.5]));
    let e =
        Edit { exposure: f32::INFINITY, angle: 400.0, contrast: -1e9, crop: Some([0.0, 0.0, 9.0, 9.0]), ..Default::default() }.sanitize();
    assert_eq!((e.exposure, e.angle, e.contrast, e.crop), (0.0, 45.0, -100.0, Some([0.0, 0.0, 1.0, 1.0])));
}

#[test]
fn files_are_what_their_bytes_say_not_their_names() {
    use siftshot::media::{Format, confirmed, format};
    let t = tempfile::tempdir().unwrap();
    let put = |name: &str, b: &[u8]| {
        let p = t.path().join(name);
        fs::write(&p, b).unwrap();
        p
    };
    let jpeg = siftshot::preview::encode_jpeg(&image::RgbImage::from_pixel(16, 12, image::Rgb([90, 120, 150])), 90).unwrap();
    let mut png = vec![];
    image::RgbImage::from_pixel(8, 6, image::Rgb([200, 100, 50]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    // A DNG named .JPG still develops as the DNG it is.
    let p = put("a.JPG", &dng_bytes(64, 48, 32));
    assert_eq!((format(&p), confirmed(&p)), (Some(Format::Jpeg), Some(Format::Dng)));
    assert_eq!(siftshot::preview::decode(&p, 30).unwrap().dimensions(), (30, 22));
    // A JPEG named .ARW decodes as a JPEG; a PNG named .HEIC as a PNG.
    let p = put("b.ARW", &jpeg);
    assert_eq!(confirmed(&p), Some(Format::Jpeg));
    assert_eq!(siftshot::preview::decode(&p, 64).unwrap().dimensions(), (16, 12));
    let p = put("c.HEIC", &png);
    assert_eq!(confirmed(&p), Some(Format::Png));
    assert_eq!(siftshot::preview::decode(&p, 64).unwrap().dimensions(), (8, 6));
    // HEIF bytes under a JPEG's name are HEIF.
    let p = put("d.jpg", &heif_bytes("2026:11:08 23:59:30"));
    assert_eq!(confirmed(&p), Some(Format::Heif));
    // What has no signature keeps its name's format.
    let p = put("C0001M01.XML", b"<?xml version=\"1.0\"?><NonRealTimeMeta/>");
    assert_eq!(confirmed(&p), Some(Format::ClipXml));
}
