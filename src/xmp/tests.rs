use super::*;

const LR: &str = include_str!("../../tests/fixtures/xmp/lightroom-arw.xmp");
const NOW: &str = "2026-11-22T20:00:00+10:00";

fn want_flag(f: &str) -> Want {
    Want { flag: Some(f.into()), ..Default::default() }
}

fn run(xml: Option<&str>, w: &Want, f: Force) -> Merged {
    merge(xml, "ARW", w, f, NOW).unwrap()
}

#[test]
fn lightroom_sidecar_round_trips_byte_for_byte() {
    assert_eq!(Doc::parse(LR).unwrap().write(), LR);
    assert!(run(Some(LR), &Want::default(), Force::default()).xml.is_none(), "nothing to do: untouched");
}

#[test]
fn a_flag_changes_only_the_flag_and_its_bookkeeping() {
    let out = run(Some(LR), &want_flag("pick"), Force::default()).xml.unwrap();
    let expected = LR
        .replace("xmp:MetadataDate=\"2026-07-05T22:30:55+10:00\"", &format!("xmp:MetadataDate=\"{NOW}\""))
        .replace("xmpDM:pick=\"0\"", "xmpDM:pick=\"1\"")
        .replace(
            "    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n",
            &format!("    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n    xmlns:shotseer=\"{NS_SIFT}\"\n    xmlns:lc=\"{NS_LC}\"\n"),
        )
        .replace(
            "   crs:RawFileName=\"DSC00611.ARW\">",
            "   crs:RawFileName=\"DSC00611.ARW\"\n   shotseer:Pick=\"1\"\n   lc:flag=\"pick\"\n   shotseer:LcFlag=\"pick\">",
        );
    assert_eq!(out, expected, "the flag twice (Lightroom's xmpDM:pick, LightCraft's lc:flag) and its bookkeeping");
    // Reject, then clearing the flag shotseer wrote.
    let rej = run(Some(&out), &want_flag("reject"), Force::default()).xml.unwrap();
    assert!(rej.contains("xmpDM:pick=\"-1\""));
    let cleared = run(Some(&rej), &Want::default(), Force { flag: true, ..Default::default() }).xml.unwrap();
    assert!(cleared.contains("xmpDM:pick=\"0\"") && !cleared.contains("shotseer:Pick"));
    assert!(cleared.contains("lc:flag=\"none\"") && !cleared.contains("shotseer:LcFlag"), "{cleared}");
}

#[test]
fn lightroom_flag_wins_unless_the_user_just_flagged_in_shotseer() {
    let lr_pick = LR.replace("xmpDM:pick=\"0\"", "xmpDM:pick=\"1\"");
    let m = run(Some(&lr_pick), &want_flag("reject"), Force::default());
    assert!(m.xml.is_none() && m.kept[0].contains("pick"), "{m:?}");
    let m = run(Some(&lr_pick), &want_flag("reject"), Force { flag: true, ..Default::default() });
    assert!(m.xml.unwrap().contains("xmpDM:pick=\"-1\""));
    // shotseer wrote pick, Lightroom changed it to reject since: a refresh keeps Lightroom's.
    let ours = run(Some(LR), &want_flag("pick"), Force::default()).xml.unwrap();
    let changed = ours.replace("xmpDM:pick=\"1\"", "xmpDM:pick=\"-1\"");
    assert!(run(Some(&changed), &want_flag("pick"), Force::default()).xml.is_none());
}

fn edit() -> Edit {
    Edit { exposure: 0.5, contrast: 10.0, highlights: -40.0, shadows: 30.0, vibrance: 15.0, saturation: -5.0, ..Default::default() }
}

#[test]
fn edits_become_develop_settings_and_leave_lightrooms_others_alone() {
    let w = Want { edit: edit(), ..Default::default() };
    let out = run(Some(LR), &w, Force::default()).xml.unwrap();
    for s in [
        "crs:Exposure2012=\"+0.50\"",
        "crs:Contrast2012=\"+10\"",
        "crs:Highlights2012=\"-40\"",
        "crs:Shadows2012=\"+30\"",
        "crs:Vibrance=\"+15\"",
        "crs:Saturation=\"-5\"",
        "crs:HasSettings=\"True\"",
    ] {
        assert!(out.contains(s), "{s}");
    }
    // Everything else, including the nested Look and mask, is untouched.
    for line in LR.lines().filter(|l| {
        ![
            "Exposure2012=\"0.00\"",
            "Contrast2012",
            "Highlights2012=",
            "Shadows2012=",
            "Vibrance",
            "Saturation=",
            "MetadataDate",
            "RawFileName",
        ]
        .iter()
        .any(|k| l.contains(k) && !l.contains("Local") && !l.contains("+0.50"))
    }) {
        assert!(out.contains(line), "lost: {line}");
    }
    assert!(out.contains("crs:Exposure2012=\"+0.50\"\n      crs:ConvertToGrayscale"), "the Look's own Exposure2012 stays");
}

#[test]
fn lightroom_develop_settings_win_unless_the_edit_is_newer() {
    let lr_edited = LR.replace("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+0.70\"");
    let w = Want { edit: edit(), ..Default::default() };
    let m = run(Some(&lr_edited), &w, Force::default());
    assert!(m.kept[0].starts_with("develop"));
    // Only shotseer's own copy of the edit is written (so it travels); Lightroom's develop stays.
    assert_eq!(m.changes, vec!["shotseer edit".to_string()]);
    assert!(m.xml.unwrap().contains("crs:Exposure2012=\"+0.70\""));
    let forced = run(Some(&lr_edited), &w, Force { develop: true, ..Default::default() }).xml.unwrap();
    assert!(forced.contains("crs:Exposure2012=\"+0.50\""));
    // What shotseer wrote and Lightroom left alone can be refreshed…
    let w2 = Want { edit: Edit { exposure: 1.0, ..edit() }, ..Default::default() };
    let again = run(Some(&forced), &w2, Force::default()).xml.unwrap();
    assert!(again.contains("crs:Exposure2012=\"+1.00\""));
    // …but not once Lightroom changed it.
    let touched = again.replace("crs:Exposure2012=\"+1.00\"", "crs:Exposure2012=\"+1.20\"");
    let m = run(Some(&touched), &w, Force::default());
    assert_eq!(m.changes, vec!["shotseer edit".to_string()]);
    assert!(m.xml.unwrap().contains("crs:Exposure2012=\"+1.20\""));
}

#[test]
fn white_balance_is_relative_to_lightrooms_as_shot() {
    let w = Want { edit: Edit { temp: 20.0, tint: 10.0, ..Default::default() }, ..Default::default() };
    let out = run(Some(LR), &w, Force::default()).xml.unwrap();
    assert!(out.contains("crs:WhiteBalance=\"Custom\"") && out.contains("crs:Tint=\"+30\""));
    let k: f64 = out.split("crs:Temperature=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
    assert!(k > 5600.0 && k < 6600.0, "warmer than as shot: {k}");
    let back = run(Some(&out), &Want::default(), Force::default()).xml.unwrap();
    assert!(
        back.contains("crs:WhiteBalance=\"As Shot\"") && back.contains("crs:Temperature=\"5250\"") && back.contains("crs:Tint=\"+20\"")
    );
    // A new sidecar has no as-shot temperature to work from: not carried, and said so.
    let m = run(None, &w, Force::default());
    assert!(m.kept.iter().any(|k| k.starts_with("white balance")) && !m.xml.unwrap().contains("WhiteBalance"));
}

#[test]
fn crops_match_lightrooms_own_numbers() {
    let close = |a: f64, b: f64| assert!((a - b).abs() < 3e-5, "{a} vs {b}");
    // Straighten-only crops Lightroom made on 3:2 photos (CropAngle -4.309 and -0.875691).
    let c = lr_crop(&Edit { angle: 4.309, ..Default::default() }, 1.5, 1).unwrap();
    close(c.left, 0.028207);
    close(c.top, 0.101546);
    close(c.right, 0.971793);
    close(c.bottom, 0.898454);
    close(c.angle, -4.309);
    let c = lr_crop(&Edit { angle: 0.875691, ..Default::default() }, 1.5, 1).unwrap();
    close(c.left, 0.006226);
    close(c.top, 0.022413);
    // A plain crop, upright and on a portrait (orientation 6) photo, in sensor orientation.
    let e = Edit { crop: Some([0.1, 0.2, 0.5, 0.6]), ..Default::default() };
    let c = lr_crop(&e, 1.5, 1).unwrap();
    close(c.left, 0.1);
    close(c.top, 0.2);
    close(c.right, 0.6);
    close(c.bottom, 0.8);
    let c = lr_crop(&e, 2.0 / 3.0, 6).unwrap();
    close(c.left, 0.2);
    close(c.top, 0.4);
    close(c.right, 0.8);
    close(c.bottom, 0.9);
    let out = run(Some(LR), &Want { edit: e, frame: Some((1.5, 1)), ..Default::default() }, Force::default()).xml.unwrap();
    assert!(out.contains("crs:HasCrop=\"True\"") && out.contains("crs:CropRight=\"0.6\""));
}

#[test]
fn ai_keywords_live_under_shotseer_and_come_out_again() {
    let w = Want { tags: Tags::Set(vec!["dance".into(), "beach".into()]), ..Default::default() };
    let out = run(Some(LR), &w, Force::default()).xml.unwrap();
    let d = Doc::parse(&out).unwrap();
    assert_eq!(bag(&d, NS_LR, "hierarchicalSubject"), ["Places|Sydney", "shotseer|dance", "shotseer|beach"]);
    assert_eq!(bag(&d, NS_DC, "subject"), ["Sydney", "beach", "dance"], "the user's own 'beach' isn't doubled");
    let off = run(Some(&out), &Want::default(), Force::default()).xml.unwrap();
    let d = Doc::parse(&off).unwrap();
    assert_eq!(bag(&d, NS_LR, "hierarchicalSubject"), ["Places|Sydney"]);
    assert_eq!(bag(&d, NS_DC, "subject"), ["Sydney", "beach"]);
}

#[test]
fn people_names_live_under_people_beside_ai_keywords() {
    let w = Want { tags: Tags::Set(vec!["dance".into()]), people: Tags::Set(vec!["Maria".into(), "Juan".into()]), ..Default::default() };
    let out = run(Some(LR), &w, Force::default()).xml.unwrap();
    let d = Doc::parse(&out).unwrap();
    assert_eq!(bag(&d, NS_LR, "hierarchicalSubject"), ["Places|Sydney", "shotseer|dance", "People|Maria", "People|Juan"]);
    assert!(bag(&d, NS_DC, "subject").contains(&"Maria".to_string()));
    // Names off: only the people keywords shotseer wrote come out; AI keywords stay.
    let off = run(Some(&out), &Want { tags: Tags::Set(vec!["dance".into()]), ..Default::default() }, Force::default()).xml.unwrap();
    let d = Doc::parse(&off).unwrap();
    assert_eq!(bag(&d, NS_LR, "hierarchicalSubject"), ["Places|Sydney", "shotseer|dance"]);
    assert!(!bag(&d, NS_DC, "subject").contains(&"Maria".to_string()));
    // A name the user edited in Lightroom is left alone.
    let edited = out.replace("People|Juan", "People|Juan Carlos");
    let m = run(
        Some(&edited),
        &Want { people: Tags::Set(vec!["Maria".into()]), tags: Tags::Set(vec!["dance".into()]), ..Default::default() },
        Force::default(),
    );
    assert!(m.kept.iter().any(|k| k.starts_with("people: edited in Lightroom")), "{:?}", m.kept);
}

#[test]
fn new_sidecars_only_when_there_is_something_to_say() {
    assert!(run(None, &Want::default(), Force::default()).xml.is_none());
    let x = run(None, &want_flag("pick"), Force::default()).xml.unwrap();
    assert!(x.contains("photoshop:SidecarForExtension=\"ARW\"") && x.contains("xmpDM:pick=\"1\""));
    assert!(merge(Some(LR), "DNG", &want_flag("pick"), Force::default(), NOW).is_err(), "belongs to the ARW");
}

#[test]
fn sidecar_names_follow_lightroom() {
    let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let d = Path::new("/lib/day");
    assert_eq!(target_in(&d.join("DSC1.ARW"), &n(&["DSC1.ARW", "DSC1.JPG"])), Target::Sidecar(d.join("DSC1.xmp"), "ARW".into()));
    assert_eq!(
        target_in(&d.join("DSC1.ARW"), &n(&["DSC1.ARW", "DSC1.XMP", "DSC1.ARW.xmp"])),
        Target::Sidecar(d.join("DSC1.XMP"), "ARW".into())
    );
    assert_eq!(target_in(&d.join("DSC1.dng"), &n(&["DSC1.dng"])), Target::Sidecar(d.join("DSC1.xmp"), "dng".into()));
    assert!(matches!(target_in(&d.join("DSC1.dng"), &n(&["DSC1.dng", "DSC1.ARW"])), Target::Skip(_)));
    assert!(matches!(target_in(&d.join("DSC1.JPG"), &n(&["DSC1.JPG", "DSC1.ARW"])), Target::Skip(_)));
    assert!(matches!(target_in(&d.join("IMG1.HEIC"), &n(&["IMG1.HEIC"])), Target::Skip(_)));
    // stream E (J11-01): a clip's marks reach editors through `<clip>.xmp`; Sony's XML is left alone.
    assert_eq!(target_in(&d.join("C0001.MP4"), &n(&["C0001.MP4", "C0001M01.XML"])), Target::Sidecar(d.join("C0001.xmp"), "MP4".into()));
}

#[test]
fn writes_are_atomic_and_refuse_a_file_changed_underneath() {
    let t = tempfile::tempdir().unwrap();
    let photo = t.path().join("DSC1.ARW");
    let side = t.path().join("DSC1.xmp");
    std::fs::write(&side, LR).unwrap();
    let p = plan(&photo, &side, "ARW", &want_flag("pick"), Force::default()).unwrap();
    std::fs::write(&side, LR.replace("Red", "Blue")).unwrap();
    assert!(apply(&p).is_err());
    assert!(std::fs::read_to_string(&side).unwrap().contains("Blue"), "left as Lightroom wrote it");
    let p = plan(&photo, &side, "ARW", &want_flag("pick"), Force::default()).unwrap();
    apply(&p).unwrap();
    assert!(std::fs::read_to_string(&side).unwrap().contains("xmpDM:pick=\"1\""));
    let names: Vec<_> = std::fs::read_dir(t.path()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names.len(), 1, "no temp files left: {names:?}");
}

/// Exiftool (if installed) reads what shotseer writes.
#[test]
fn exiftool_reads_our_sidecars() {
    let Ok(o) = std::process::Command::new("exiftool").arg("-ver").output() else { return };
    if !o.status.success() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let side = t.path().join("DSC1.xmp");
    let w = Want { flag: Some("reject".into()), edit: edit(), tags: Tags::Set(vec!["dance".into()]), ..Default::default() };
    std::fs::write(&side, run(Some(LR), &w, Force::default()).xml.unwrap()).unwrap();
    let o = std::process::Command::new("exiftool")
        .args(["-s", "-n", "-XMP-xmpDM:Pick", "-XMP-crs:Exposure2012", "-XMP-lr:HierarchicalSubject", "-XMP-exif:GPSLatitude"])
        .arg(&side)
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(s.contains("Exposure2012                    : 0.5") || s.contains("Exposure2012                    : +0.5"), "{s}");
    assert!(s.contains("shotseer|dance") && s.contains("GPSLatitude"), "{s}");
}

/// Round-trip real Lightroom sidecars (never committed):
///   SHOTSEER_TEST_XMP_DIR=/path/to/copies cargo test xmp::tests::real -- --ignored
#[test]
#[ignore]
fn real_sidecars_round_trip() {
    let dir = std::env::var("SHOTSEER_TEST_XMP_DIR").expect("SHOTSEER_TEST_XMP_DIR");
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let s = std::fs::read_to_string(e.path()).unwrap();
        assert_eq!(Doc::parse(&s).unwrap().write(), s, "{}", e.path().display());
        let m = run(Some(&s), &want_flag("pick"), Force::default());
        let out = m.xml.unwrap();
        assert!(out.contains("xmpDM:pick=\"1\"") && out.len() > s.len());
    }
}

#[test]
fn ratings_and_labels_follow_the_flag_rules() {
    let w = |r: Option<u8>, l: Option<&str>| Want { rating: r, label: l.map(Into::into), ..Default::default() };
    // A new sidecar: stars and label written, with shotseer's bookkeeping.
    let new = run(None, &w(Some(4), Some("Green")), Force::default());
    let out = new.xml.unwrap();
    assert!(out.contains("xmp:Rating=\"4\"") && out.contains("xmp:Label=\"Green\""), "{out}");
    assert!(out.contains("shotseer:Rating=\"4\"") && out.contains("shotseer:Label=\"Green\""));
    assert_eq!(new.changes, ["rating 4 stars", "label Green"]);
    // Cleared again: Lightroom's "none" (rating 0, no label), bookkeeping gone.
    let cleared = run(Some(&out), &Want::default(), Force::default()).xml.unwrap();
    assert!(cleared.contains("xmp:Rating=\"0\"") && !cleared.contains("xmp:Label") && !cleared.contains("shotseer:Rating"), "{cleared}");

    // Lightroom's own 3 stars and red label (the fixture) win on a refresh…
    let m = run(Some(LR), &w(Some(5), Some("Blue")), Force::default());
    assert!(m.xml.is_none(), "{m:?}");
    assert_eq!(m.kept, ["rating: Lightroom's (3 stars)", "label: Lightroom's (Red)"]);
    // …and clearing in shotseer never removes them.
    assert!(run(Some(LR), &Want::default(), Force { rating: true, label: true, ..Default::default() }).xml.is_none());
    // A change just made in shotseer is newer: it wins, and only that property changes.
    let forced = run(Some(LR), &w(Some(5), Some("Blue")), Force { rating: true, ..Default::default() }).xml.unwrap();
    assert!(forced.contains("xmp:Rating=\"5\"") && forced.contains("xmp:Label=\"Red\""), "{forced}");
    // What shotseer wrote and Lightroom then changed: Lightroom's stays.
    let lr_changed = forced.replace("xmp:Rating=\"5\"", "xmp:Rating=\"2\"");
    let m = run(Some(&lr_changed), &w(Some(5), None), Force::default());
    assert!(m.xml.is_none() && m.kept == ["rating: Lightroom's (2 stars)"], "{m:?}");
}

// ---------- dust spots → crs:RetouchAreas ----------

/// The ACR sample in docs/research/dust/lightroom-retouch-areas.md (§1): X 0.290216, Y 0.190122,
/// SizeX 0.005845, SourceX 0.260958, OffsetY 0.189526, written the way ACR 17 writes heal circles.
#[test]
fn retouch_areas_carry_the_documented_values() {
    let s = LrSpot { x: 0.290216, y: 0.190122, size: 0.005845, source_x: 0.260958, source_y: 0.189526, feather: 0.0 };
    let xml = retouch_xml(&[s], "crs", "rdf", "   ");
    for want in [
        "crs:SpotType=\"heal\"",
        "crs:SourceState=\"sourceSetExplicitly\"",
        "crs:Method=\"gaussian\"",
        "crs:SourceX=\"0.260958\"",
        "crs:OffsetY=\"0.189526\"",
        "crs:Opacity=\"1\"",
        "crs:Feather=\"0\"",
        "crs:What=\"Mask/Ellipse\"",
        "crs:X=\"0.290216\"",
        "crs:Y=\"0.190122\"",
        "crs:SizeX=\"0.005845\"",
        "crs:SizeY=\"0.005845\"",
        "crs:CenterValue=\"1\"",
        "crs:PerimeterValue=\"0\"",
    ] {
        assert!(xml.contains(want), "{want} missing:\n{xml}");
    }
    // Structure readers expect: RetouchAreas > Seq > li > Description (+ Masks > Seq > li).
    let e = doc::fragment(&xml).unwrap();
    let seq = e.child_elems().next().unwrap().1;
    let li = seq.child_elems().next().unwrap().1;
    let desc = li.child_elems().next().unwrap().1;
    assert_eq!((seq.name.as_str(), li.name.as_str(), desc.name.as_str()), ("rdf:Seq", "rdf:li", "rdf:Description"));
    let mask = desc.child_elems().next().unwrap().1.child_elems().next().unwrap().1.child_elems().next().unwrap().1;
    assert_eq!(mask.attr("crs:X").unwrap().value(), "0.290216");
}

#[test]
fn dust_spots_map_to_lightroom_spots_in_sensor_space() {
    use crate::dust::{Heal, Spot};
    // A 3:2 sensor: x, y carry over; a heal offset of the long edge becomes a fraction of each axis.
    let healed = Spot {
        x: 0.290216,
        y: 0.190122,
        r: 0.002,
        hard: 1.0,
        depth: 0.9,
        heal: Some(Heal { dx: -0.029258, dy: -0.000397, reach: 1.4, gain: [0.0; 3], grad: [0.0; 2], fixed: false }),
        auto: true,
    };
    let s = lr_spots(&[healed], 1.5)[0];
    assert_eq!((s.x, s.y), (0.290216f32 as f64, 0.190122f32 as f64));
    assert!((s.source_x - 0.260958).abs() < 1e-6 && (s.source_y - 0.189526).abs() < 2e-6, "{s:?}");
    // Radius covers the speck out to < 0.5 % of light: ln(1/0.1)/0.005 → 2.89 half-depth radii.
    assert!((s.size - 0.002 * ((-(0.1f64).ln()) / 0.005).log2().sqrt()).abs() < 1e-6, "{s:?}");
    // A faint speck still gets 1.2 radii; no heal source: beside it, towards the centre.
    let faint = Spot { x: 0.8, y: 0.3, r: 0.004, depth: 0.004, ..Default::default() };
    let f = lr_spots(&[faint], 1.5)[0];
    assert!((f.size - 0.0048).abs() < 1e-6 && f.source_x < f.x && f.source_y == f.y, "{f:?}");
    // Portrait-stored image (2:3): the long edge is the height.
    let p = lr_spots(&[Spot { heal: Some(Heal { dx: 0.0, dy: 0.01, reach: 1.0, ..Default::default() }), ..healed }], 2.0 / 3.0)[0];
    assert!((p.source_y - (healed.y as f64 + 0.01)).abs() < 1e-6, "{p:?}");
}

#[test]
fn dust_spots_are_written_once_and_lightrooms_own_spots_are_kept() {
    use crate::dust::Spot;
    let spots = vec![Spot { x: 0.3, y: 0.2, r: 0.003, depth: 0.1, ..Default::default() }];
    let w = Want { edit: Edit { spots: spots.clone(), ..Default::default() }, frame: Some((1.5, 1)), ..Default::default() };
    let m = run(Some(LR), &w, Force::default());
    let out = m.xml.unwrap();
    assert!(m.changes.iter().any(|c| c == "dust spots (1)"), "{:?}", m.changes);
    assert!(out.contains("<crs:RetouchAreas>") && out.contains("shotseer:Retouch="), "{out}");
    assert!(Doc::parse(&out).is_ok());
    // Same again: nothing to write.
    assert!(run(Some(&out), &w, Force::default()).xml.is_none());
    // Moved in shotseer: replaced.
    let w2 = Want { edit: Edit { spots: vec![Spot { x: 0.31, ..spots[0] }], ..Default::default() }, ..w.clone() };
    let moved = run(Some(&out), &w2, Force::default()).xml.unwrap();
    assert!(moved.contains("crs:X=\"0.31\"") && moved.matches("<crs:RetouchAreas>").count() == 1);
    // Edited in Lightroom since: Lightroom's stay, even after a newer change in shotseer.
    let lr_edit = moved.replace("crs:X=\"0.31\"", "crs:X=\"0.5\"");
    let m = run(Some(&lr_edit), &w, Force { develop: true, ..Default::default() });
    assert!(m.xml.as_deref().is_none_or(|x| x.contains("crs:X=\"0.5\"")), "{m:?}");
    assert!(m.kept.iter().any(|k| k.contains("Lightroom's spot removal")), "{:?}", m.kept);
    // Spots taken out in shotseer: ours go.
    let cleared = run(Some(&moved), &Want { frame: Some((1.5, 1)), ..Default::default() }, Force { develop: true, ..Default::default() });
    let c = cleared.xml.unwrap();
    assert!(!c.contains("RetouchAreas") && !c.contains("shotseer:Retouch"), "{c}");
}

// ---------- Lightroom's spot removal read back as hand spots (J5-11) ----------

/// A Lightroom sidecar (the fixture) with `areas` (the `rdf:li` items of `crs:RetouchAreas`) added.
fn with_retouch(areas: &str) -> String {
    LR.replace(
        "   <crs:Look>",
        &format!("   <crs:RetouchAreas>\n    <rdf:Seq>\n{areas}\n    </rdf:Seq>\n   </crs:RetouchAreas>\n   <crs:Look>"),
    )
}

/// One area as ACR writes it (§1 of docs/research/dust/lightroom-retouch-areas.md), with its masks.
fn area(kind: &str, source: (f64, f64), masks: &str) -> String {
    format!(
        "     <rdf:li>\n      <rdf:Description crs:SpotType=\"{kind}\" crs:SourceState=\"sourceSetExplicitly\" crs:Method=\"gaussian\" crs:SourceX=\"{}\" crs:OffsetY=\"{}\" crs:Opacity=\"1.000000\" crs:Feather=\"0.000000\" crs:Seed=\"+2\">\n      <crs:Masks>\n       <rdf:Seq>\n{masks}\n       </rdf:Seq>\n      </crs:Masks>\n      </rdf:Description>\n     </rdf:li>",
        source.0, source.1
    )
}

fn ellipse(x: f64, y: f64, size: f64) -> String {
    format!(
        "        <rdf:li crs:What=\"Mask/Ellipse\" crs:MaskValue=\"1.000000\" crs:X=\"{x}\" crs:Y=\"{y}\" crs:SizeX=\"{size}\" crs:SizeY=\"{size}\" crs:Alpha=\"0.000000\" crs:CenterValue=\"1.000000\" crs:PerimeterValue=\"0.000000\"/>"
    )
}

/// Lightroom's heal and clone circles read back as hand spots: the same sensor coordinates, the disc's
/// radius, the source where Lightroom put it (absolute in the sidecar, an offset of the long edge in
/// shotseer), whatever the orientation; brush strokes and the Remove tool are said, not carried.
#[test]
fn lightroom_heal_circles_read_back_as_hand_spots() {
    let paint = "        <rdf:li>\n         <rdf:Description crs:What=\"Mask/Paint\" crs:MaskValue=\"1\" crs:Radius=\"0.004\" crs:Flow=\"1\">\n          <crs:Dabs><rdf:Seq><rdf:li>d 0.80 0.33</rdf:li><rdf:li>d 0.81 0.34</rdf:li></rdf:Seq></crs:Dabs>\n         </rdf:Description>\n        </rdf:li>";
    let xml = with_retouch(
        &[
            area("heal", (0.260958, 0.189526), &ellipse(0.290216, 0.190122, 0.005845)),
            area("clone", (0.62, 0.5), &ellipse(0.6, 0.45, 0.01)),
            area("clone", (0.823435, 0.341533), paint),
            "     <rdf:li>\n      <rdf:Description crs:SpotType=\"heal_patchmatch\" crs:Opacity=\"1\">\n       <crs:Masks><rdf:Seq>\n"
                .to_string()
                + &ellipse(0.1, 0.1, 0.01)
                + "\n       </rdf:Seq></crs:Masks>\n      </rdf:Description>\n     </rdf:li>",
        ]
        .join("\n"),
    );
    assert!(Doc::parse(&xml).is_ok());
    // Landscape 3:2 as stored; and the same file shown upright as a portrait (orientation 6).
    for frame in [(1.5, 1u16), (2.0 / 3.0, 6)] {
        let r = lightroom_edit(&xml, Some(frame)).expect("spots are an edit");
        let sp = &r.edit.spots;
        assert_eq!(sp.len(), 2, "{sp:?}");
        let (heal, clone) = (sp[0], sp[1]);
        assert!(!heal.auto && heal.depth == 0.0 && (heal.x - 0.290216).abs() < 1e-6 && (heal.y - 0.190122).abs() < 1e-6, "{heal:?}");
        assert!((heal.r - 0.005845).abs() < 1e-6, "SizeX is the radius over the long edge: {heal:?}");
        let h = heal.heal.unwrap();
        assert!(h.fixed && (h.reach - crate::dust::remove::HAND_REACH).abs() < 1e-6);
        assert!((h.dx - (0.260958 - 0.290216)).abs() < 1e-6 && (h.dy - (0.189526 - 0.190122) / 1.5).abs() < 1e-6, "{h:?}");
        let c = clone.heal.unwrap();
        assert!((c.dx - 0.02).abs() < 1e-6 && (c.dy - 0.05 / 1.5).abs() < 1e-6 && c.gain == [0.0; 3], "a clone copies: {c:?}");
        assert_eq!(
            r.not_carried,
            ["Lightroom's brushed spot removal (1)", "Lightroom's Remove tool (its fill isn't in the sidecar) (1)"],
            "{frame:?}"
        );
    }
    // Without the photo's size the source can't be placed: said, not guessed.
    let r = lightroom_edit(&xml, None).unwrap();
    assert!(r.edit.spots.is_empty() && r.not_carried.iter().any(|n| n.starts_with("spot removal (2)")), "{:?}", r.not_carried);
    // Erased (inverted, inactive, value 0) masks aren't spots.
    let off =
        with_retouch(&area("heal", (0.2, 0.2), &ellipse(0.3, 0.3, 0.01).replace("crs:MaskValue=\"1.000000\"", "crs:MaskValue=\"0\"")));
    assert_eq!(lightroom_edit(&off, Some((1.5, 1))).map(|r| r.edit.spots.len()).unwrap_or(0), 0);
}

/// ACR before 17 wrote the circles a second time as `crs:RetouchInfo` strings; a sidecar with only
/// those reads the same; `rdf:parseType="Resource"` items read as `rdf:Description` ones.
#[test]
fn lightroom_retouch_info_and_resource_items_read_back() {
    let info = LR.replace(
        "   <crs:Look>",
        "   <crs:RetouchInfo>\n    <rdf:Seq>\n     <rdf:li>centerX = 0.290216, centerY = 0.190122, radius = 0.005845, sourceState = sourceSetExplicitly, sourceX = 0.260958, sourceY = 0.189526, spotType = heal</rdf:li>\n    </rdf:Seq>\n   </crs:RetouchInfo>\n   <crs:Look>",
    );
    let s = lightroom_edit(&info, Some((1.5, 1))).unwrap().edit.spots;
    assert_eq!(s.len(), 1);
    assert!((s[0].x - 0.290216).abs() < 1e-6 && (s[0].heal.unwrap().dx - (0.260958 - 0.290216)).abs() < 1e-6, "{s:?}");
    let resource = with_retouch(
        "     <rdf:li rdf:parseType=\"Resource\">\n      <crs:SpotType>clone</crs:SpotType>\n      <crs:SourceX>0.5</crs:SourceX>\n      <crs:OffsetY>0.5</crs:OffsetY>\n      <crs:Masks><rdf:Seq><rdf:li rdf:parseType=\"Resource\"><crs:What>Mask/Ellipse</crs:What><crs:X>0.4</crs:X><crs:Y>0.5</crs:Y><crs:SizeX>0.02</crs:SizeX><crs:SizeY>0.02</crs:SizeY></rdf:li></rdf:Seq></crs:Masks>\n     </rdf:li>",
    );
    let s = lightroom_edit(&resource, Some((1.5, 1))).unwrap().edit.spots;
    assert_eq!(s.len(), 1, "{resource}");
    assert!((s[0].heal.unwrap().dx - 0.1).abs() < 1e-6);
}

/// A hand spot shotseer writes to `crs:RetouchAreas` reads back as the same spot (its disc as
/// Lightroom's size, its source where it was).
#[test]
fn hand_spots_round_trip_through_lightrooms_retouch_areas() {
    use crate::dust::{Heal, Spot};
    let hand = Spot {
        heal: Some(Heal { dx: 0.03, dy: -0.01, reach: crate::dust::remove::HAND_REACH, ..Default::default() }),
        ..Spot::hand(0.4, 0.6, 0.012)
    };
    let w = Want { edit: Edit { spots: vec![hand], ..Default::default() }, frame: Some((1.5, 1)), ..Default::default() };
    let out = run(Some(LR), &w, Force { develop: true, ..Default::default() }).xml.unwrap();
    let back = lightroom_edit(&out, Some((1.5, 1))).unwrap().edit.spots;
    assert_eq!(back.len(), 1);
    let (b, h) = (back[0], back[0].heal.unwrap());
    assert!((b.x - 0.4).abs() < 1e-6 && (b.y - 0.6).abs() < 1e-6 && (b.r - 0.012).abs() < 1e-6, "{b:?}");
    assert!((h.dx - 0.03).abs() < 1e-5 && (h.dy + 0.01).abs() < 1e-5, "{h:?}");
}

// ---------- keywords and IPTC ----------

fn kw(k: &[&str]) -> Want {
    Want { keywords: Some(k.iter().map(|s| s.to_string()).collect()), ..Default::default() }
}

fn bags(xml: &str) -> (Vec<String>, Vec<String>) {
    let d = Doc::parse(xml).unwrap();
    (bag(&d, NS_LR, "hierarchicalSubject"), bag(&d, NS_DC, "subject"))
}

fn sv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn keywords_are_written_the_way_lightroom_writes_them() {
    // Lightroom keeps the whole path in lr:hierarchicalSubject and the keyword itself in dc:subject
    // (the fixture: `Places|Sydney` → `Sydney`).
    let out = run(None, &kw(&["Places|Australia|Sydney", " beach ", "Events | Wedding;Reception"]), Force::default()).xml.unwrap();
    let (h, s) = bags(&out);
    assert_eq!(h, sv(&["Events|Wedding Reception", "Places|Australia|Sydney", "beach"]));
    assert_eq!(s, sv(&["Wedding Reception", "Sydney", "beach"]));
    assert!(out.contains("<lr:hierarchicalSubject>\n    <rdf:Bag>\n     <rdf:li>Events|Wedding Reception</rdf:li>"), "{out}");
    // Re-running changes nothing.
    assert!(run(Some(&out), &kw(&["Places|Australia|Sydney", "beach", "Events|Wedding Reception"]), Force::default()).xml.is_none());
}

#[test]
fn keywords_merge_with_lightroom_and_only_shotseers_go_again() {
    let base = LR.to_string();
    // Lightroom has Places|Sydney (+ flat Sydney, beach). shotseer adds one, and also wants Lightroom's.
    let added = run(Some(&base), &kw(&["Places|Sydney", "Events|Wedding"]), Force::default());
    assert_eq!(added.changes, ["keywords (+Events|Wedding)"]);
    let x = added.xml.unwrap();
    assert_eq!(bags(&x), (sv(&["Places|Sydney", "Events|Wedding"]), sv(&["Sydney", "beach", "Wedding"])));
    // Removed in shotseer: only what shotseer wrote goes; Lightroom's Places|Sydney stays even when dropped.
    let y = run(Some(&x), &kw(&[]), Force { keywords: true, ..Default::default() }).xml.unwrap();
    assert_eq!(bags(&y), (sv(&["Places|Sydney"]), sv(&["Sydney", "beach"])));
    // And the sidecar is Lightroom's again, byte for byte, but for the date and shotseer's namespace.
    let expect = LR.replace("xmp:MetadataDate=\"2026-07-05T22:30:55+10:00\"", &format!("xmp:MetadataDate=\"{NOW}\"")).replace(
        "    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n",
        &format!("    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n    xmlns:shotseer=\"{NS_SIFT}\"\n"),
    );
    assert_eq!(y, expect);
}

#[test]
fn a_keyword_lightroom_removed_stays_removed_unless_just_edited() {
    let x = run(Some(LR), &kw(&["Events|Wedding"]), Force::default()).xml.unwrap();
    // Lightroom takes it out (hierarchical and flat).
    let lr_removed = x.replace("     <rdf:li>Events|Wedding</rdf:li>\n", "").replace("     <rdf:li>Wedding</rdf:li>\n", "");
    assert_eq!(bags(&lr_removed).0, sv(&["Places|Sydney"]));
    let m = run(Some(&lr_removed), &kw(&["Events|Wedding"]), Force::default());
    assert!(m.changes.is_empty() && m.kept == ["keyword Events|Wedding: removed in Lightroom"], "{m:?}");
    let back = run(Some(&lr_removed), &kw(&["Events|Wedding"]), Force { keywords: true, ..Default::default() }).xml.unwrap();
    assert_eq!(bags(&back).0, sv(&["Places|Sydney", "Events|Wedding"]));
}

#[test]
fn a_shared_leaf_stays_while_another_path_ends_in_it() {
    let x = run(None, &kw(&["Places|Sydney", "Bands|Sydney"]), Force::default()).xml.unwrap();
    assert_eq!(bags(&x).1, sv(&["Sydney"]));
    let y = run(Some(&x), &kw(&["Bands|Sydney"]), Force { keywords: true, ..Default::default() }).xml.unwrap();
    assert_eq!(bags(&y), (sv(&["Bands|Sydney"]), sv(&["Sydney"])));
}

fn iptc_want(i: crate::library::Iptc) -> Want {
    Want { iptc: i, ..Default::default() }
}

#[test]
fn iptc_fields_land_in_lightrooms_properties() {
    let i = crate::library::Iptc {
        title: Some("Fiesta & friends".into()),
        caption: Some("First dance".into()),
        headline: Some("Fiesta del Sol".into()),
        creator: Some("Isaac".into()),
        copyright: Some("© 2026 Isaac".into()),
        location: Some("Town Hall".into()),
        city: Some("Sydney".into()),
        state: Some("NSW".into()),
        country: Some("Australia".into()),
        country_code: Some("AU".into()),
    };
    let out = run(None, &iptc_want(i.clone()), Force::default()).xml.unwrap();
    // The forms the IPTC Photo Metadata standard gives (and Lightroom writes): language
    // alternatives for title, caption and copyright, an ordered list of creators, simple text else.
    for s in [
        "<dc:title>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">Fiesta &amp; friends</rdf:li>\n    </rdf:Alt>\n   </dc:title>",
        "<dc:description>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">First dance</rdf:li>",
        "<dc:creator>\n    <rdf:Seq>\n     <rdf:li>Isaac</rdf:li>\n    </rdf:Seq>\n   </dc:creator>",
        "<dc:rights>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">© 2026 Isaac</rdf:li>",
        "photoshop:Headline=\"Fiesta del Sol\"",
        "xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"",
        "Iptc4xmpCore:Location=\"Town Hall\"",
        "photoshop:City=\"Sydney\"",
        "photoshop:State=\"NSW\"",
        "photoshop:Country=\"Australia\"",
    ] {
        assert!(out.contains(s), "missing {s:?} in\n{out}");
    }
    let d = Doc::parse(&out).unwrap();
    assert_eq!(get_form(&d, NS_DC, "title", Form::Alt).as_deref(), Some("Fiesta & friends"));
    assert!(run(Some(&out), &iptc_want(i), Force::default()).xml.is_none(), "idempotent");
}

#[test]
fn lightrooms_title_wins_and_other_languages_survive() {
    let with_fr = LR.replace(
        "     <rdf:li xml:lang=\"x-default\">Bondi &amp; the &lt;baths&gt;</rdf:li>\n",
        "     <rdf:li xml:lang=\"x-default\">Bondi &amp; the &lt;baths&gt;</rdf:li>\n     <rdf:li xml:lang=\"fr\">Bondi et les bains</rdf:li>\n",
    );
    let want = iptc_want(crate::library::Iptc { title: Some("Icebergs".into()), ..Default::default() });
    let m = run(Some(&with_fr), &want, Force::default());
    assert!(m.xml.is_none() && m.kept[0].starts_with("title: Lightroom's"), "{m:?}");
    let out = run(Some(&with_fr), &want, Force { iptc: true, ..Default::default() }).xml.unwrap();
    assert!(out.contains("<rdf:li xml:lang=\"x-default\">Icebergs</rdf:li>\n     <rdf:li xml:lang=\"fr\">Bondi et les bains</rdf:li>"));
    // Cleared in shotseer: shotseer's value goes, the property with it (Lightroom clears by removing).
    let cleared = run(Some(&out), &Want::default(), Force { iptc: true, ..Default::default() }).xml.unwrap();
    assert!(!cleared.contains("Icebergs") && !cleared.contains("shotseer:Title"));
}

// ---------- shotseer's own edit travels in the sidecar (ADR 0020) ----------

fn every_field() -> Edit {
    use crate::dust::{Heal, Spot};
    Edit {
        angle: -3.125,
        crop: Some([0.0625, 0.1, 0.8, 0.7]),
        exposure: 1.37,
        contrast: -12.0,
        highlights: -55.5,
        shadows: 40.25,
        temp: 17.0,
        tint: -3.5,
        vibrance: 22.0,
        saturation: -9.75,
        quarter: 3,
        lens: crate::lens::LensMode::Off,
        spots: vec![
            Spot { x: 0.31, y: 0.42, r: 0.0125, hard: 2.5, depth: 0.6, heal: None, auto: true },
            Spot {
                x: 0.7,
                y: 0.2,
                r: 0.004,
                hard: 1.0,
                depth: 0.9,
                heal: Some(Heal { dx: 0.01, dy: -0.02, reach: 1.4, gain: [0.1, -0.05, 0.02], grad: [0.003, -0.001], fixed: true }),
                auto: false,
            },
        ],
        process: crate::develop::PROCESS,
        vignette: -35.0,
        vignette_mid: 20.0,
        vignette_round: -10.0,
        vignette_feather: 30.0,
        vignette_highlights: 40.0,
        merge_highlights: 0.0,
        merge_shadows: 0.0,
        merge_smooth: 0.0,
        merge_ghost: 0.0,
        blacks: -40.0,
        rolloff: 60.0,
        purple_sat: -25.0,
        purple_lum: 5.0,
        skin_lum: 12.0,
        skin_sat: -30.0,
        skin_hue: -20.0,
        mask: Some(crate::develop::grade::Mask {
            ellipses: vec![crate::develop::grade::Ellipse { cx: 0.55, cy: 0.47, rx: 0.26, ry: 0.32, feather: 0.6, angle: 0.0 }],
            ev: 1.4,
            faces: vec![crate::develop::grade::Ellipse { cx: 0.5, cy: 0.3, rx: 0.05, ry: 0.07, feather: 0.25, angle: 0.0 }],
            keepouts: vec![],
            ..Default::default()
        }),
        pop: 35.0,
        sheen: 40.0,
        mist: 40.0,
        halation: 50.0,
        retouch: 35.0,
        retouch_eyes: 60.0,
        skin: None,
        hdr: 40.0,
        profile: crate::develop::Profile::CameraJpeg,
    }
}

#[test]
fn every_edit_field_round_trips_through_the_sidecar() {
    let e = every_field();
    assert_eq!(e, e.sanitize(), "the example is in range, so nothing is clamped");
    let w = Want { edit: e.clone(), frame: Some((1.5, 1)), ..Default::default() };
    let xml = run(None, &w, Force::default()).xml.unwrap();
    assert_eq!(carried(&xml).edit, Some(e.clone()));
    // Into Lightroom's own sidecar: its develop settings stay Lightroom's (kept), and the edit still travels.
    let lr_edited = LR.replace("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+1.00\"");
    let m = run(Some(&lr_edited), &w, Force::default());
    let xml = m.xml.unwrap();
    assert!(xml.contains("crs:Exposure2012=\"+1.00\""), "Lightroom's value untouched");
    assert_eq!(carried(&xml).edit, Some(e));
    // Reset in shotseer: it's taken out again.
    let xml = run(Some(&xml), &Want::default(), Force { develop: true, ..Default::default() }).xml.unwrap();
    assert_eq!(carried(&xml).edit, None);
}

mod roundtrip {
    use super::*;
    use proptest::prelude::*;

    fn spot() -> impl Strategy<Value = crate::dust::Spot> {
        let heal = proptest::option::of(
            (
                -0.1f32..0.1,
                -0.1f32..0.1,
                1.0f32..3.0,
                proptest::array::uniform3(-1.0f32..1.0),
                proptest::array::uniform2(-0.1f32..0.1),
                any::<bool>(),
            )
                .prop_map(|(dx, dy, reach, gain, grad, fixed)| crate::dust::Heal { dx, dy, reach, gain, grad, fixed }),
        );
        (0.0f32..1.0, 0.0f32..1.0, 0.0005f32..0.05, 1.0f32..8.0, 0.0f32..0.98, heal, any::<bool>())
            .prop_map(|(x, y, r, hard, depth, heal, auto)| crate::dust::Spot { x, y, r, hard, depth, heal, auto })
    }

    fn edit() -> impl Strategy<Value = Edit> {
        let tone = proptest::array::uniform8(-100.0f32..100.0);
        let crop = proptest::option::of((0.0f32..0.5, 0.0f32..0.5, 0.05f32..0.5, 0.05f32..0.5).prop_map(|(x, y, w, h)| [x, y, w, h]));
        (-45.0f32..45.0, crop, -4.0f32..4.0, tone, any::<bool>(), proptest::collection::vec(spot(), 0..6)).prop_map(
            |(angle, crop, exposure, t, off, spots)| Edit {
                angle,
                crop,
                exposure,
                contrast: t[0],
                highlights: t[1],
                shadows: t[2],
                temp: t[3],
                tint: t[4],
                vibrance: t[5],
                saturation: t[6],
                // The 8th tone value picks a quarter turn too (0–3).
                quarter: (t[7].abs() as u8) % 4,
                lens: if off { crate::lens::LensMode::Off } else { crate::lens::LensMode::Auto },
                spots,
                process: crate::develop::PROCESS,
                ..Default::default()
            },
        )
    }

    proptest! {
        /// Whatever the edit, the sidecar gives back exactly the edit shotseer keeps (bit for bit).
        #[test]
        fn edits_survive_the_sidecar(e in edit()) {
            let e = e.sanitize();
            let w = Want { edit: e.clone(), frame: Some((1.5, 1)), ..Default::default() };
            let back = run(None, &w, Force::default()).xml.map(|x| carried(&x).edit).unwrap_or_default();
            prop_assert_eq!(back, (!e.is_identity()).then_some(e));
        }
    }
}

// ---------- Lightroom's develop settings read back (ADR 0019) ----------

#[test]
fn lightroom_develop_settings_read_back_as_the_edit_shotseer_wrote() {
    // Lightroom's own sidecar: its basics are neutral (Whites, Blacks, curves aren't Shotseer's tools);
    // its post-crop vignette (Amount −26, the rest Lightroom's defaults) is Shotseer's Vignette.
    assert_eq!(lightroom_edit(LR, Some((1.5, 1))).map(|l| l.edit), Some(Edit { vignette: -26.0, ..Default::default() }));
    let lr_plain = LR.replace("PostCropVignetteAmount=\"-26\"", "PostCropVignetteAmount=\"0\"");
    assert_eq!(lightroom_edit(&lr_plain, Some((1.5, 1))), None);
    let edits = [
        Edit { exposure: 0.7, contrast: 15.0, highlights: -40.0, shadows: 25.0, vibrance: 10.0, saturation: -5.0, ..Default::default() },
        Edit { temp: 30.0, tint: -12.0, ..Default::default() },
        Edit { angle: 4.0, ..Default::default() },
        Edit { angle: -7.5, crop: Some([0.1, 0.2, 0.6, 0.5]), exposure: -1.25, temp: -45.0, ..Default::default() },
        Edit { crop: Some([0.0, 0.05, 0.8, 0.9]), ..Default::default() },
    ];
    for o in 1..=8u16 {
        for e in &edits {
            let w = Want { edit: e.clone(), frame: Some((1.5, o)), ..Default::default() };
            let xml = run(Some(LR), &w, Force { develop: true, ..Default::default() }).xml.unwrap();
            let back = lightroom_edit(&xml, Some((1.5, o))).unwrap_or_else(|| panic!("orientation {o}: nothing read back from {xml}"));
            assert!(back.not_carried.is_empty(), "{:?}", back.not_carried);
            let b = &back.edit;
            let close = |a: f32, b: f32, tol: f32| (a - b).abs() <= tol;
            assert!(
                close(b.exposure, e.exposure, 0.005)
                    && [
                        (b.contrast, e.contrast),
                        (b.highlights, e.highlights),
                        (b.shadows, e.shadows),
                        (b.vibrance, e.vibrance),
                        (b.saturation, e.saturation)
                    ]
                    .iter()
                    .all(|(x, y)| close(*x, *y, 0.5)),
                "orientation {o}: tone {b:?} vs {e:?}"
            );
            // Kelvin and tint are written as whole numbers: within a slider step on the way back.
            assert!(close(b.temp, e.temp, 1.0) && close(b.tint, e.tint, 0.5), "orientation {o}: white balance {b:?} vs {e:?}");
            assert!(close(b.angle, e.angle, 1e-3), "orientation {o}: angle {} vs {}", b.angle, e.angle);
            match (b.crop, e.crop) {
                (None, None) => {}
                (Some(x), Some(y)) => assert!(x.iter().zip(y).all(|(p, q)| close(*p, q, 2e-3)), "orientation {o}: crop {x:?} vs {y:?}"),
                (x, y) => panic!("orientation {o}: crop {x:?} vs {y:?}"),
            }
        }
    }
}

#[test]
fn lightroom_read_back_says_what_it_cant_carry() {
    let custom = LR
        .replace("crs:WhiteBalance=\"As Shot\"", "crs:WhiteBalance=\"Custom\"")
        .replace("crs:Temperature=\"5250\"", "crs:Temperature=\"6100\"")
        .replace("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+0.40\"")
        .replace(
            "crs:HasCrop=\"False\"",
            "crs:HasCrop=\"True\" crs:CropLeft=\"0.1\" crs:CropTop=\"0.1\" crs:CropRight=\"0.9\" crs:CropBottom=\"0.9\"",
        );
    let r = lightroom_edit(&custom, None).unwrap();
    assert_eq!(r.edit.exposure, 0.4);
    assert_eq!((r.edit.temp, r.edit.crop), (0.0, None));
    assert!(r.not_carried[0].starts_with("white balance (6100 K") && r.not_carried[1].starts_with("crop"), "{:?}", r.not_carried);
    // Newer Lightroom notes the as-shot white beside a custom one: then it is carried.
    let noted = custom.replace("crs:Tint=\"+20\"", "crs:Tint=\"+20\" crs:AsShotTemperature=\"5250\" crs:AsShotTint=\"+20\"");
    let r = lightroom_edit(&noted, Some((1.5, 1))).unwrap();
    assert!(r.edit.temp > 10.0 && r.edit.tint == 0.0 && r.edit.crop.is_some() && r.not_carried.is_empty(), "{r:?}");
    // Settings already baked into the pixels are never applied again.
    assert_eq!(lightroom_edit(&custom.replace("crs:AlreadyApplied=\"False\"", "crs:AlreadyApplied=\"True\""), None), None);
}

#[test]
fn the_develop_panel_starts_from_lightroom_and_writes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let day = t.path().join("2026/2026-11-29");
    std::fs::create_dir_all(t.path().join(crate::library::STATE_DIR)).unwrap();
    std::fs::create_dir_all(&day).unwrap();
    let (raw, jpg, xmp) = (day.join("DSC00611.ARW"), day.join("DSC00611.JPG"), day.join("DSC00611.xmp"));
    std::fs::write(&raw, b"not really a raw").unwrap();
    std::fs::write(&jpg, b"not really a jpeg").unwrap();
    let sidecar =
        LR.replace("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+0.65\"").replace("crs:Shadows2012=\"0\"", "crs:Shadows2012=\"+30\"");
    std::fs::write(&xmp, &sidecar).unwrap();
    let state = |p: &std::path::Path| std::fs::read_dir(p.join(crate::library::STATE_DIR)).unwrap().count();

    // The RAW+JPEG pair's JPEG (what the loupe shows) starts from the RAW's sidecar.
    for f in [&raw, &jpg] {
        let (e, from, _) = crate::develop::initial_edit(f);
        assert_eq!(from, crate::develop::EditSource::Lightroom);
        assert_eq!((e.exposure, e.shadows), (0.65, 30.0));
    }
    assert_eq!(std::fs::read_to_string(&xmp).unwrap(), sidecar, "reading writes nothing back");
    assert_eq!(state(t.path()), 0, "and records nothing in the library");
    assert!(crate::develop::edit_for(&raw).is_identity(), "Lightroom's settings aren't Shotseer's edit until the user edits");
    // A photo without a sidecar has no edit.
    std::fs::remove_file(&xmp).unwrap();
    assert_eq!(crate::develop::initial_edit(&raw).1, crate::develop::EditSource::None);
}

/// `xmp:Rating="-1"` (LightCraft's, Bridge's and older Lightroom's reject) reads as a reject, as a third
/// half of the flag (ADR 0019 addendum): an editor's stated pick in `xmpDM:pick`/`lc:flag` wins, a reject
/// beats a stated "no flag", and it beats what Shotseer last wrote. Shotseer never writes -1: an unforced
/// write keeps it, and a flag set in Shotseer moves the reject into the flag and leaves "no stars".
#[test]
fn rating_minus_one_reads_as_a_reject() {
    let rated = |xml: &str| xml.replace("xmp:Rating=\"3\"", "xmp:Rating=\"-1\"");
    let lr = rated(LR);
    assert!(lr.contains("xmp:Rating=\"-1\"") && lr.contains("xmpDM:pick=\"0\""), "the fixture: Lightroom's 'no flag' and a -1 rating");
    // Read: a reject over Lightroom's stated "no flag"; never stars.
    let c = carried(&lr);
    assert_eq!((c.flag.as_deref(), c.rating), (Some("reject"), None));
    assert_eq!(lightroom_marks(&lr).flag.as_deref(), Some("reject"));
    // An editor's pick in either half wins over it.
    assert_eq!(carried(&lr.replace("xmpDM:pick=\"0\"", "xmpDM:pick=\"1\"")).flag.as_deref(), Some("pick"));
    // Shotseer wrote a pick; an editor then rated it -1: newer, so a reject.
    let ours = run(Some(LR), &want_flag("pick"), Force::default()).xml.unwrap();
    assert_eq!(carried(&ours).flag.as_deref(), Some("pick"));
    let then = rated(&ours);
    assert_eq!(carried(&then).flag.as_deref(), Some("reject"), "{then}");
    // An unforced write of an older flag leaves the editor's reject and says so.
    let m = run(Some(&then), &want_flag("pick"), Force::default());
    assert!(m.xml.is_none(), "{m:?}");
    assert_eq!(m.kept, ["flag: the rating's (xmp:Rating -1) (reject)"]);
    // Shotseer's own reject (read from the -1) goes into the flag: -1 becomes "no stars".
    let moved = run(Some(&lr), &want_flag("reject"), Force::default()).xml.unwrap();
    assert!(moved.contains("xmpDM:pick=\"-1\"") && moved.contains("lc:flag=\"reject\"") && moved.contains("xmp:Rating=\"0\""), "{moved}");
    assert_eq!(carried(&moved).flag.as_deref(), Some("reject"));
    // The user clears the flag in Shotseer: no flag, and the -1 doesn't bring the reject back.
    let cleared = run(Some(&lr), &Want::default(), Force { flag: true, ..Default::default() }).xml.unwrap();
    assert!(!cleared.contains("xmp:Rating=\"-1\""), "{cleared}");
    assert_eq!(carried(&cleared).flag, None);
    // Shotseer never writes -1, whatever it is asked.
    for w in [want_flag("reject"), Want { rating: Some(0), flag: Some("reject".into()), ..Default::default() }] {
        let x = run(None, &w, Force { flag: true, rating: true, ..Default::default() }).xml.unwrap();
        assert!(!x.contains("Rating=\"-1\""), "{x}");
    }
}

/// Stream AIEDIT: process 2's tools reach Lightroom where it has a field (Blacks2012, HSL purple,
/// magenta and orange); the roll-off and the subject mask live in `shotseer:Edit` only, said as kept.
#[test]
fn grading_tools_map_to_lightroom_fields() {
    let e = every_field();
    let m = run(None, &Want { edit: e, frame: Some((1.5, 1)), ..Default::default() }, Force::default());
    let xml = m.xml.unwrap();
    for f in [
        "crs:Blacks2012=\"-40\"",
        "crs:SaturationAdjustmentPurple=\"-25\"",
        "crs:SaturationAdjustmentMagenta=\"-25\"",
        "crs:LuminanceAdjustmentPurple=\"+5\"",
        "crs:LuminanceAdjustmentOrange=\"+12\"",
        "crs:SaturationAdjustmentOrange=\"-30\"",
        "crs:HueAdjustmentOrange=\"-20\"",
    ] {
        assert!(xml.contains(f), "{f} in {xml}");
    }
    assert!(m.kept.iter().any(|k| k.contains("subject mask")), "{:?}", m.kept);
    // Pop and Sheen through the mask: Lightroom doesn't get them (it would apply them everywhere).
    assert!(!xml.contains("Clarity2012") && !xml.contains("crs:Texture"), "{xml}");
    assert!(m.kept.iter().any(|k| k.contains("Pop and Sheen")), "{:?}", m.kept);
    // Without a mask they are Clarity and Texture.
    let whole = Edit { pop: 35.0, sheen: 40.0, ..Default::default() };
    let xml = run(None, &Want { edit: whole, ..Default::default() }, Force::default()).xml.unwrap();
    assert!(xml.contains("crs:Clarity2012=\"+35\"") && xml.contains("crs:Texture=\"+40\""), "{xml}");
    // Mist has no Lightroom field: shotseer:Edit only, and the write says so.
    let misted = run(None, &Want { edit: Edit { mist: 40.0, ..Default::default() }, ..Default::default() }, Force::default());
    assert!(misted.kept.iter().any(|k| k.contains("Mist")), "{:?}", misted.kept);
    assert!(misted.xml.unwrap().contains("shotseer"), "the whole edit travels in shotseer:Edit");
    // Nor the Face retouch (ADR 0032): it travels in shotseer:Edit, said as kept.
    let smooth =
        run(None, &Want { edit: Edit { retouch: 35.0, retouch_eyes: 50.0, ..Default::default() }, ..Default::default() }, Force::default());
    assert!(smooth.kept.iter().any(|k| k.contains("Face retouch")), "{:?}", smooth.kept);
    let xml = smooth.xml.unwrap();
    assert!(xml.contains("retouch") && xml.contains("retouch_eyes"), "{xml}");
    // An edit without them writes none of them.
    let plain =
        run(None, &Want { edit: Edit { exposure: 0.5, ..Default::default() }, ..Default::default() }, Force::default()).xml.unwrap();
    assert!(!plain.contains("Blacks2012") && !plain.contains("AdjustmentPurple") && !plain.contains("Clarity2012"), "{plain}");
}
