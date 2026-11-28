use super::*;
use crate::develop::Edit;
use image::Rgb;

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
        watermark: Some(Watermark {
            image: logo.display().to_string(),
            text: None,
            corner: Corner::BottomRight,
            size: 0.25,
            opacity: 1.0,
            shadow: false,
        }),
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

/// The inked box of the bright pixels of `img` (x0, y0, x1, y1), on a mid-grey photo.
fn bright_box(img: &RgbImage) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for (x, y, p) in img.enumerate_pixels() {
        if p[0] > 200 && p[1] > 200 && p[2] > 200 {
            b = Some(b.map_or((x, y, x, y), |(a, c, d, e)| (a.min(x), c.min(y), d.max(x), e.max(y))));
        }
    }
    b
}

/// A text watermark: white text in the chosen corner at the chosen share of the width, its opacity
/// honoured, a shadow darker than the photo beside it, and a character the font lacks refused by name.
#[test]
fn text_watermark_sits_in_its_corner_at_its_size() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    let day = dir.join("d");
    std::fs::create_dir_all(&day).unwrap();
    let src = day.join("grey.jpg");
    std::fs::write(&src, crate::preview::encode_jpeg(&RgbImage::from_pixel(1200, 800, Rgb([128, 128, 128])), 95).unwrap()).unwrap();
    let mark = |corner: Corner, opacity: f32, shadow: bool| Watermark {
        image: String::new(),
        text: Some("© Ana Silva 2026".into()),
        corner,
        size: 0.3,
        opacity,
        shadow,
    };
    let run = |w: Watermark| {
        let o = Options { watermark: Some(w), quality: 100, ..Options::default() };
        image::open(written(export(&src, &Edit::default(), &dir.join("out"), &o, 0).unwrap())).unwrap().to_rgb8()
    };
    let m = (800.0f32 * 0.03).round() as u32; // the margin: 3% of the short side
    let img = run(mark(Corner::BottomRight, 1.0, false));
    let (x0, y0, x1, y1) = bright_box(&img).expect("white text drawn");
    assert!((1200 - m - 3..=1200 - m).contains(&x1) && (800 - m - 3..=800 - m).contains(&y1), "bottom right: {x0},{y0} {x1},{y1}");
    assert!(((x1 - x0 + 1) as i32 - 360).abs() <= 4, "30% of the width: {}", x1 - x0 + 1);
    assert!(y1 - y0 > 15 && y1 - y0 < 80, "one line tall: {}", y1 - y0);
    let tl = run(mark(Corner::TopLeft, 1.0, false));
    let (a, b, _, _) = bright_box(&tl).unwrap();
    assert!((m..=m + 3).contains(&a) && (m..=m + 3).contains(&b), "top left: {a},{b}");
    assert!(*tl.get_pixel(1100, 700) == *img.get_pixel(20, 20), "the rest untouched");
    // Half opacity: no pixel as bright as the opaque text.
    let faint = run(mark(Corner::BottomRight, 0.5, false));
    let peak = faint.pixels().map(|p| p[0]).max().unwrap();
    assert!((180..=200).contains(&peak), "half-opaque white on grey: {peak}");
    // Shadow: darker than the photo just below and right of the text, nothing dark without it.
    let dark = |i: &RgbImage| i.pixels().filter(|p| p[0] < 100).count();
    assert_eq!(dark(&img), 0);
    assert!(dark(&run(mark(Corner::BottomRight, 1.0, true))) > 200, "a shadow");
    // A character Inter doesn't have: refused by name, never a box.
    let o =
        Options { watermark: Some(Watermark { text: Some("© 张".into()), ..mark(Corner::Centre, 1.0, false) }), ..Options::default() };
    let e = export(&src, &Edit::default(), &dir.join("out"), &o, 0).unwrap_err();
    assert!(format!("{e:#}").contains("“张”"), "{e:#}");
    assert_eq!(watermark::missing_glyphs("Grüße, Ελλάδα, Привет ©®™"), Vec::<char>::new(), "Latin, Greek and Cyrillic are covered");
}

/// Exports carry the colour profile of their pixels' space: sRGB for an ordinary photo, Display P3
/// for a JPEG that came in P3 (its pixels pass through unconverted); EXIF and XMP still read.
#[test]
fn exports_embed_their_colour_profile() {
    let t = tempfile::tempdir().unwrap();
    let src = photo(t.path(), "DSC4.JPG", 300, 200);
    crate::library::set_keywords(&src, &["lanterns".into()]).unwrap();
    let out = t.path().join("out");
    let f = written(export(&src, &Edit::default(), &out, &Options::default(), 0).unwrap());
    let b = std::fs::read(&f).unwrap();
    assert_eq!(icc::icc_in_jpeg(&b).as_deref(), Some(icc::SRGB), "sRGB embedded");
    assert!(crate::media::read_meta(&f).and_then(|m| m.taken).is_some(), "EXIF kept");
    assert!(b.windows(8).any(|w| w == b"lanterns"), "XMP kept");
    // A P3 JPEG (as an iPhone writes): exported as P3.
    let p3 = t.path().join("2026/2026-11-08/IMG_1.JPG");
    let mut enc = vec![];
    let mut e = jpeg_encoder::Encoder::new(&mut enc, 90);
    e.add_icc_profile(icc::DISPLAY_P3).unwrap();
    e.encode(crate::testkit::picture(2, 300, 200).as_raw(), 300, 200, jpeg_encoder::ColorType::Rgb).unwrap();
    std::fs::write(&p3, enc).unwrap();
    assert_eq!(icc::of_source(&p3), icc::Space::DisplayP3);
    let g = written(export(&p3, &Edit::default(), &out, &Options::default(), 0).unwrap());
    assert_eq!(icc::icc_in_jpeg(&std::fs::read(g).unwrap()).as_deref(), Some(icc::DISPLAY_P3), "P3 in, P3 out");
    assert!(icc::is_display_p3(icc::DISPLAY_P3) && !icc::is_display_p3(icc::SRGB));
}
