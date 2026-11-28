use super::*;

fn seg(n: u32, name: Option<&str>, place: Option<&str>) -> Segment {
    Segment { number: n, name: name.map(str::to_string), place: place.map(str::to_string) }
}

#[test]
fn names_round_trip() {
    for (s, f) in [
        (seg(2, None, None), "02"),
        (seg(2, Some("Portraits"), None), "02 Portraits"),
        (seg(3, Some("Reception"), Some("Town Hall")), "03 Reception - Town Hall"),
        (seg(12, None, Some("Botanic Garden")), "12 Botanic Garden"),
    ] {
        assert_eq!(s.folder_name(), f);
        let back = Segment::parse(f).unwrap();
        assert_eq!(back.number, s.number);
        assert_eq!(back.folder_name(), f);
    }
    assert_eq!(seg(1, Some("a/b:c?"), None).folder_name(), "01 abc");
    for not in ["2", "Portraits", "2026-11-26", "02x", "0001 far too long"] {
        assert!(Segment::parse(not).is_none(), "{not}");
    }
}

#[test]
fn numbering_and_lookup_survive_renames() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("2026/2026-11-26 Smith Wedding");
    assert_eq!(next_number(&day), 1);
    std::fs::create_dir_all(day.join("01 Ceremony")).unwrap();
    std::fs::create_dir_all(day.join("02")).unwrap();
    std::fs::create_dir_all(day.join("notes")).unwrap();
    assert_eq!(next_number(&day), 3);
    assert_eq!(dir_for(&day, &seg(2, Some("Portraits"), None)), day.join("02"), "found by number, not by name");
    assert_eq!(dir_for(&day, &seg(3, Some("Reception"), None)), day.join("03 Reception"));
    assert!(is_segment_dir(&day.join("02")));
    assert!(!is_segment_dir(&day.join("notes")));
    assert!(!is_segment_dir(&dir.path().join("2026/12")), "only inside a day folder");
}

#[test]
fn rename_carries_siftshots_records() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path();
    let state = lib.join(crate::library::STATE_DIR);
    let day = lib.join("2026/2026-11-26");
    let seg_dir = day.join("02");
    std::fs::create_dir_all(&seg_dir).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(seg_dir.join("DSC00001.ARW"), b"raw").unwrap();
    std::fs::write(day.join("DSC00000.ARW"), b"raw0").unwrap();
    std::fs::write(state.join("flags.json"), r#"{"2026/2026-11-26/02/DSC00001.ARW":"pick","2026/2026-11-26/DSC00000.ARW":"reject"}"#)
        .unwrap();
    std::fs::write(crate::develop::edits_path(lib), r#"{"2026/2026-11-26/02/DSC00001.ARW":{"exposure":0.5}}"#).unwrap();
    std::fs::write(state.join("ratings.json"), r#"{"2026/2026-11-26/02/DSC00001.ARW":4}"#).unwrap();
    std::fs::write(state.join("labels.json"), r#"{"2026/2026-11-26/02/DSC00001.ARW":"Green"}"#).unwrap();
    std::fs::write(state.join("imported.tsv"), "K1\t2026/2026-11-26/02/DSC00001.ARW\nK0\t2026/2026-11-26/DSC00000.ARW\n").unwrap();
    std::fs::write(state.join("hashes.tsv"), "2026/2026-11-26/02/DSC00001.ARW\t3\t1\tabc\n").unwrap();

    let to = rename(lib, &day, 2, Some("Portraits".into()), Some("Garden".into()), None).unwrap();
    assert_eq!(to, day.join("02 Portraits - Garden"));
    assert_eq!(std::fs::read(to.join("DSC00001.ARW")).unwrap(), b"raw");
    let flags = std::fs::read_to_string(state.join("flags.json")).unwrap();
    assert!(flags.contains("2026/2026-11-26/02 Portraits - Garden/DSC00001.ARW") && flags.contains("2026/2026-11-26/DSC00000.ARW"));
    assert!(std::fs::read_to_string(crate::develop::edits_path(lib)).unwrap().contains("02 Portraits - Garden/DSC00001.ARW"));
    let moved = "2026/2026-11-26/02 Portraits - Garden/DSC00001.ARW";
    assert_eq!(crate::library::load_ratings(lib).get(moved), Some(&4));
    assert_eq!(crate::library::load_labels(lib).get(moved).map(String::as_str), Some("Green"));
    assert_eq!(
        std::fs::read_to_string(state.join("imported.tsv")).unwrap(),
        "K1\t2026/2026-11-26/02 Portraits - Garden/DSC00001.ARW\nK0\t2026/2026-11-26/DSC00000.ARW\n"
    );
    assert!(std::fs::read_to_string(state.join("hashes.tsv")).unwrap().starts_with("2026/2026-11-26/02 Portraits - Garden/"));
    // Still segment 2, under its new name; renaming onto an existing folder is refused.
    assert_eq!(find(&day, 2), Some(to.clone()));
    std::fs::create_dir_all(day.join("03 Taken")).unwrap();
    std::fs::create_dir_all(day.join("04")).unwrap();
    assert!(rename(lib, &day, 4, Some("Taken".into()), None, None).is_ok(), "different number, different folder");
}

/// J10-01: a day renamed in the app keeps its date, takes the new name, and carries its records.
#[test]
fn rename_day_keeps_the_date_and_carries_records() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path();
    let state = lib.join(crate::library::STATE_DIR);
    let day = lib.join("2026/2026-11-26");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(day.join("DSC00001.ARW"), b"raw").unwrap();
    std::fs::write(state.join("flags.json"), r#"{"2026/2026-11-26/DSC00001.ARW":"pick"}"#).unwrap();
    std::fs::write(state.join("keywords.json"), r#"{"2026/2026-11-26/DSC00001.ARW":["beach"]}"#).unwrap();

    let to = rename_day(lib, &day, Some("Smith: Wedding"), None).unwrap();
    assert_eq!(to, lib.join("2026/2026-11-26 Smith Wedding"), "date kept, unsafe characters dropped");
    assert!(to.join("DSC00001.ARW").exists() && !day.exists());
    let flags = std::fs::read_to_string(state.join("flags.json")).unwrap();
    assert!(flags.contains("2026/2026-11-26 Smith Wedding/DSC00001.ARW"), "{flags}");
    let kw = std::fs::read_to_string(state.join("keywords.json")).unwrap();
    assert!(kw.contains("2026/2026-11-26 Smith Wedding/DSC00001.ARW"), "{kw}");

    // Only the case changes (one folder on case-insensitive drives).
    let to2 = rename_day(lib, &to, Some("smith wedding"), None).unwrap();
    assert_eq!(to2.file_name().unwrap(), "2026-11-26 smith wedding");
    assert!(to2.join("DSC00001.ARW").exists());
    // No name: back to the bare date.
    let to3 = rename_day(lib, &to2, None, None).unwrap();
    assert_eq!(to3, day);
    assert!(rename_day(lib, &lib.join("2026"), Some("x"), None).is_err(), "not a day folder");
}
