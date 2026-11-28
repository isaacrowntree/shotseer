use super::*;
use crate::develop::Edit;

/// A 4000×3000 photo (EXIF shot time) in a fresh library day folder.
fn photo(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let day = dir.join("2026").join("2026-11-08");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::create_dir_all(dir.join(crate::library::STATE_DIR)).unwrap();
    let jpg =
        crate::testkit::with_exif(&crate::preview::encode_jpeg(&crate::testkit::picture(7, w, h), 90).unwrap(), "2026:11:08 14:00:00");
    let p = day.join(name);
    std::fs::write(&p, jpg).unwrap();
    p
}

fn dims(p: &Path) -> (u32, u32) {
    crate::preview::jpeg_size(&std::fs::read(p).unwrap()).unwrap()
}

fn written(o: Outcome) -> PathBuf {
    match o {
        Outcome::Written(p) => p,
        Outcome::Skipped(p) => panic!("skipped {}", p.display()),
    }
}

/// J5-01: a size preset scales the **cropped** output, never the source. A straightened (7°) 60%
/// crop of a 4000×3000 photo is 2400×1800: "Sharing, 2048 px" must give 2048×1536 (scaling before
/// the crop gave 1229×922), Instagram fits it inside 1080×1350, and nothing is ever enlarged.
#[test]
fn sizes_scale_the_cropped_and_straightened_output() {
    let t = tempfile::tempdir().unwrap();
    let src = photo(t.path(), "DSC1.JPG", 4000, 3000);
    let out = t.path().join("out");
    let edit = Edit { angle: 7.0, crop: Some([0.1, 0.1, 0.6, 0.6]), exposure: 0.3, ..Default::default() };
    let want =
        [("sharing", (2048, 1536)), ("instagram", (1080, 810)), ("web", (2400, 1800)), ("full", (2400, 1800)), ("print", (2400, 1800))];
    for (id, (w, h)) in want {
        let p = PRESETS.iter().find(|p| p.id == id).unwrap();
        let opts = Options { size: p.size, quality: p.quality, sharpen: p.sharpen, ..Options::default() };
        let f = written(export(&src, &edit, &out, &opts, 0).unwrap());
        assert_eq!(dims(&f), (w, h), "{id}");
        assert_eq!(planned_size(&src, &edit, &p.size), Some((w, h)), "{id}: the sheet's pixel size");
    }
    // A 4:5 crop (2160×2700) is exactly Instagram's 1080×1350.
    let portrait = Edit { angle: -3.0, crop: Some([0.2, 0.05, 0.54, 0.9]), ..Default::default() };
    let f = written(export(&src, &portrait, &out, &Options { size: Size::Fit { w: 1080, h: 1350 }, ..Options::default() }, 0).unwrap());
    assert_eq!(dims(&f), (1080, 1350));
}

#[test]
fn names_and_clashes() {
    let t = tempfile::tempdir().unwrap();
    let src = photo(t.path(), "DSC2.JPG", 300, 200);
    let out = t.path().join("out");
    let e = Edit::default();
    let small = |naming: Naming, clash: Clash| Options { size: Size::LongEdge { px: 100 }, naming, clash, ..Options::default() };
    let a = written(export(&src, &e, &out, &small(Naming::Original, Clash::KeepBoth), 0).unwrap());
    let b = written(export(&src, &e, &out, &small(Naming::Original, Clash::KeepBoth), 0).unwrap());
    assert_eq!((a.file_name().unwrap(), b.file_name().unwrap()), ("DSC2.jpg".as_ref(), "DSC2_1.jpg".as_ref()));
    assert_eq!(export(&src, &e, &out, &small(Naming::Original, Clash::Skip), 0).unwrap(), Outcome::Skipped(a.clone()));
    let before = std::fs::metadata(&a).unwrap().len();
    let r = written(
        export(&src, &e, &out, &Options { size: Size::LongEdge { px: 50 }, clash: Clash::Replace, ..Options::default() }, 0).unwrap(),
    );
    assert_eq!(r, a);
    assert_ne!(std::fs::metadata(&a).unwrap().len(), before, "replaced in place");
    assert!(
        !std::fs::read_dir(&out).unwrap().flatten().any(|f| f.file_name().to_string_lossy().ends_with(".part")),
        "no temporary files left"
    );
    let s = written(export(&src, &e, &out, &small(Naming::Suffix { text: "web".into() }, Clash::KeepBoth), 0).unwrap());
    assert_eq!(s.file_name().unwrap(), "DSC2-web.jpg");
    let q =
        written(export(&src, &e, &out, &small(Naming::Sequence { name: "Fiesta: del Sol".into(), start: 1 }, Clash::KeepBoth), 4).unwrap());
    assert_eq!(q.file_name().unwrap(), "Fiesta- del Sol-005.jpg");
}

/// J5-07: copyright, caption and keywords come from the library when chosen; the place only when
/// chosen; the shot time always.
#[test]
fn metadata_as_chosen() {
    let t = tempfile::tempdir().unwrap();
    let src = photo(t.path(), "DSC3.JPG", 300, 200);
    crate::library::set_iptc(
        &src,
        &crate::library::Iptc {
            title: Some("Lanterns".into()),
            caption: Some("Night market & lanterns".into()),
            creator: Some("Ana Photo".into()),
            copyright: Some("© 2026 Ana".into()),
            city: Some("Sydney".into()),
            ..Default::default()
        },
    )
    .unwrap();
    crate::library::set_keywords(&src, &["Places|Haymarket".into(), "lanterns".into()]).unwrap();
    let out = t.path().join("out");
    let has = |p: &Path, s: &str| std::fs::read(p).unwrap().windows(s.len()).any(|w| w == s.as_bytes());
    let all = Options { include: Include { camera: true, caption: true, keywords: true, location: true }, ..Options::default() };
    let f = written(export(&src, &Edit::default(), &out, &all, 0).unwrap());
    for s in [
        "Ana Photo",
        "<rdf:li>Haymarket</rdf:li>",
        "<rdf:li>Places|Haymarket</rdf:li>",
        "Night market &amp; lanterns",
        "photoshop:City=\"Sydney\"",
        "2026:11:08 14:00:00",
    ] {
        assert!(has(&f, s), "{s} in the export");
    }
    assert!(crate::media::read_meta(&f).and_then(|m| m.taken).is_some(), "EXIF still reads after the XMP went in");
    let none = Options { include: Include { camera: false, caption: false, keywords: false, location: false }, ..Options::default() };
    let g = written(export(&src, &Edit::default(), &out, &none, 0).unwrap());
    for s in ["Ana Photo", "Haymarket", "Sydney", "http://ns.adobe.com/xap/1.0/"] {
        assert!(!has(&g, s), "{s} left out");
    }
    assert!(has(&g, "2026:11:08 14:00:00"), "the shot time always goes");
    let social = Options { include: Include { location: false, ..all.include }, ..Options::default() };
    let h = written(export(&src, &Edit::default(), &out, &social, 0).unwrap());
    assert!(has(&h, "Haymarket") && !has(&h, "Sydney"), "location off: no place, keywords kept");
}

#[test]
fn watermark_sits_in_its_corner() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    let day = dir.join("d");
    std::fs::create_dir_all(&day).unwrap();
    let src = day.join("grey.jpg");
    std::fs::write(&src, crate::preview::encode_jpeg(&RgbImage::from_pixel(400, 300, Rgb([128, 128, 128])), 95).unwrap()).unwrap();
    let logo = dir.join("logo.png");
    image::RgbaImage::from_pixel(50, 20, image::Rgba([255, 0, 0, 255])).save(&logo).unwrap();
    let opts = Options {
        watermark: Some(Watermark { image: logo.display().to_string(), corner: Corner::BottomRight, size: 0.25, opacity: 1.0 }),
        ..Options::default()
    };
    let f = written(export(&src, &Edit::default(), &dir.join("out"), &opts, 0).unwrap());
    let img = image::open(&f).unwrap().to_rgb8();
    let br = img.get_pixel(400 - 9 - 50, 300 - 9 - 10);
    assert!(br[0] > 200 && br[1] < 60, "red logo bottom right: {br:?}");
    let tl = img.get_pixel(20, 20);
    assert!((tl[0] as i32 - 128).abs() < 6, "rest untouched: {tl:?}");
    let missing = Options {
        watermark: Some(Watermark { image: dir.join("nope.png").display().to_string(), ..opts.watermark.clone().unwrap() }),
        ..opts
    };
    assert!(export(&src, &Edit::default(), &dir.join("out"), &missing, 0).is_err(), "a missing watermark is an error, not a silent export");
}
