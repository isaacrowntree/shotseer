//! End-to-end tests of the import pipeline against synthetic Sony cards.
//!
//! Each test builds a card on disk with real TIFF/JPEG structures (EXIF
//! DateTimeOriginal), Sony clips with XML sidecars and THMBNL thumbnails,
//! then runs the same `plan::build` + `plan::execute` the app uses.

use siftshot::config::Settings;
use siftshot::plan::{self, Mode, PlanOptions, Progress, Skip};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

// ---------- fixture builders ----------

/// Minimal little-endian TIFF: IFD0 { Make, Model, Orientation, ExifIFD } → Exif { DateTimeOriginal }.
fn tiff_bytes(taken: &str, payload: &[u8]) -> Vec<u8> {
    let mut b: Vec<u8> = b"II*\0".to_vec();
    b.extend(8u32.to_le_bytes()); // IFD0 at 8
    let make = b"SONY\0";
    let model = b"ILCE-7M5\0";
    // IFD0: 4 entries
    let ifd0_len = 2 + 4 * 12 + 4;
    let exif_off = 8 + ifd0_len;
    let exif_len = 2 + 12 + 4;
    let data_off = exif_off + exif_len;
    let make_off = data_off;
    let model_off = make_off + make.len();
    let dt_off = model_off + model.len();
    let entry = |b: &mut Vec<u8>, tag: u16, ty: u16, count: u32, val: u32| {
        b.extend(tag.to_le_bytes());
        b.extend(ty.to_le_bytes());
        b.extend(count.to_le_bytes());
        b.extend(val.to_le_bytes());
    };
    b.extend(4u16.to_le_bytes());
    entry(&mut b, 0x010F, 2, make.len() as u32, make_off as u32);
    entry(&mut b, 0x0110, 2, model.len() as u32, model_off as u32);
    entry(&mut b, 0x0112, 3, 1, 1);
    entry(&mut b, 0x8769, 4, 1, exif_off as u32);
    b.extend(0u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    entry(&mut b, 0x9003, 2, 20, dt_off as u32);
    b.extend(0u32.to_le_bytes());
    b.extend(make);
    b.extend(model);
    let mut dt = taken.as_bytes().to_vec();
    dt.push(0);
    assert_eq!(dt.len(), 20);
    b.extend(dt);
    b.extend(payload);
    b
}

/// JPEG = SOI + APP1 "Exif\0\0" + TIFF + EOI.
fn jpeg_bytes(taken: &str, payload: &[u8]) -> Vec<u8> {
    let tiff = tiff_bytes(taken, &[]);
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE1];
    b.extend(((tiff.len() + 8) as u16).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(tiff);
    b.extend([0xFF, 0xFE]); // COM segment carrying the payload, so contents differ
    b.extend(((payload.len() + 2) as u16).to_be_bytes());
    b.extend(payload);
    b.extend([0xFF, 0xD9]);
    b
}

struct Card {
    root: PathBuf,
}

impl Card {
    fn new(root: &Path) -> Card {
        fs::create_dir_all(root.join("DCIM/100MSDCF")).unwrap();
        Card { root: root.to_path_buf() }
    }
    /// A RAW (+ optional JPEG twin). `taken` is "YYYY:MM:DD HH:MM:SS"; `seed` makes content unique.
    fn shot(&self, name: &str, taken: &str, jpeg: bool, seed: &str) -> &Self {
        let d = self.root.join("DCIM/100MSDCF");
        fs::write(d.join(format!("{name}.ARW")), tiff_bytes(taken, format!("raw-{seed}").repeat(50).as_bytes())).unwrap();
        if jpeg {
            fs::write(d.join(format!("{name}.JPG")), jpeg_bytes(taken, format!("jpg-{seed}").as_bytes())).unwrap();
        }
        self
    }
    fn lone_jpeg(&self, name: &str, taken: &str, seed: &str) -> &Self {
        fs::write(self.root.join(format!("DCIM/100MSDCF/{name}.JPG")), jpeg_bytes(taken, seed.as_bytes())).unwrap();
        self
    }
    /// A Sony clip: CLIP/<name>.MP4 + <name>M01.XML (+ THMBNL/<name>T01.JPG). `created` is ISO-8601 with offset.
    fn clip(&self, name: &str, created: &str, seed: &str) -> &Self {
        let clip = self.root.join("M4ROOT/CLIP");
        let th = self.root.join("M4ROOT/THMBNL");
        fs::create_dir_all(&clip).unwrap();
        fs::create_dir_all(&th).unwrap();
        fs::write(clip.join(format!("{name}.MP4")), format!("mp4-{seed}").repeat(100)).unwrap();
        fs::write(
            clip.join(format!("{name}M01.XML")),
            format!(
                "<?xml version=\"1.0\"?>\n<NonRealTimeMeta>\n\t<Duration value=\"48\"/>\n\t<CreationDate value=\"{created}\"/>\n</NonRealTimeMeta>\n"
            ),
        )
        .unwrap();
        fs::write(th.join(format!("{name}T01.JPG")), jpeg_bytes("2026:10:30 10:00:00", b"thumb")).unwrap();
        self
    }
    /// Every byte on the card, for "the card was not modified" checks.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut v: Vec<_> = walkdir::WalkDir::new(&self.root)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| (e.path().to_path_buf(), fs::read(e.path()).unwrap()))
            .collect();
        v.sort();
        v
    }
}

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
