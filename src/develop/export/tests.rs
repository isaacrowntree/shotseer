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
        watermarks: vec![Watermark {
            image: logo.display().to_string(),
            text: None,
            corner: Corner::BottomRight,
            size: 0.25,
            opacity: 1.0,
            shadow: false,
        }],
        ..Options::default()
    };
    let f = written(export(&src, &Edit::default(), &dir.join("out"), &opts, 0).unwrap());
    let img = image::open(&f).unwrap().to_rgb8();
    let br = img.get_pixel(400 - 9 - 50, 300 - 9 - 10);
    assert!(br[0] > 200 && br[1] < 60, "red logo bottom right: {br:?}");
    let tl = img.get_pixel(20, 20);
    assert!((tl[0] as i32 - 128).abs() < 6, "rest untouched: {tl:?}");
    let missing =
        Options { watermarks: vec![Watermark { image: dir.join("nope.png").display().to_string(), ..opts.watermarks[0].clone() }], ..opts };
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
        let o = Options { watermarks: vec![w], quality: 100, ..Options::default() };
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
        Options { watermarks: vec![Watermark { text: Some("© 张".into()), ..mark(Corner::Centre, 1.0, false) }], ..Options::default() };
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

/// J5-18: "Save frame" writes the clip's frame at the player's time as a JPEG beside the clip, with
/// the clip's shot time moved on by that time and its camera; a second save never overwrites the first.
#[test]
fn save_frame_writes_the_frame_beside_the_clip_with_its_time() {
    if crate::video::ffmpeg().is_none() {
        eprintln!("ffmpeg not found: save_frame not checked");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    crate::testkit::Card::new(t.path()).video("C0001", "2026-10-30T10:00:00+10:00", 3);
    let clip = t.path().join("M4ROOT/CLIP/C0001.MP4");
    let xml = t.path().join("M4ROOT/CLIP/C0001M01.XML");
    let named = std::fs::read_to_string(&xml)
        .unwrap()
        .replace("</NonRealTimeMeta>", "\t<Device manufacturer=\"Sony\" modelName=\"ILCE-7M4\" serialNo=\"1\"/>\n</NonRealTimeMeta>");
    std::fs::write(&xml, named).unwrap();
    if crate::video::frame(&clip, 64).is_none() {
        eprintln!("the test clip couldn't be made (no libx264?): save_frame not checked");
        return;
    }
    let f = save_frame(&clip, 2.5).unwrap();
    assert_eq!(f.parent(), clip.parent(), "beside the clip");
    assert_eq!(f.file_name().unwrap().to_string_lossy(), "C0001_frame_0m02-500s.jpg");
    assert_eq!(dims(&f), (1280, 720), "the frame at its full size");
    let m = crate::media::read_meta(&f).expect("metadata");
    let clip_time = chrono::NaiveDateTime::parse_from_str("2026-10-30 10:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    assert_eq!(m.taken, Some(clip_time + chrono::Duration::seconds(2)), "the clip's (camera-local) time, 2.5 s on");
    assert_eq!(m.subsec_ms, Some(500));
    assert_eq!((m.make.as_deref(), m.model.as_deref()), (Some("Sony"), Some("ILCE-7M4")), "the clip's camera");
    // Another frame from the same moment: a new name, the first kept.
    let g = save_frame(&clip, 2.5).unwrap();
    assert_ne!(f, g);
    assert!(f.exists() && g.exists());
    // Later in the clip, a different picture (testsrc2 moves).
    let h = save_frame(&clip, 5.0).unwrap();
    let (a, b) = (image::open(&f).unwrap().to_rgb8(), image::open(&h).unwrap().to_rgb8());
    let diff = a.pixels().zip(b.pixels()).filter(|(p, q)| p.0.iter().zip(q.0).any(|(x, y)| x.abs_diff(y) > 40)).count();
    assert!(diff > 1000, "the frame at 5 s isn't the one at 2.5 s: {diff} pixels differ");
}

/// Your watermarks are Shotseer's own copies: a PNG logo is copied byte for byte (its transparency
/// kept) under its BLAKE3 name, a JPEG becomes a PNG, an SVG is kept as SVG, anything else is
/// refused, and storing the same picture twice keeps one copy.
#[test]
fn saved_watermark_is_copied_into_the_data_dir() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("data").join("watermarks");
    let downloads = t.path().join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let logo = downloads.join("logo.png");
    let mut rgba = image::RgbaImage::from_pixel(40, 16, image::Rgba([255, 0, 0, 255]));
    rgba.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
    rgba.save(&logo).unwrap();
    let bytes = std::fs::read(&logo).unwrap();
    let kept = watermark::store_picture(&logo, &store).unwrap();
    assert_eq!(kept, store.join(format!("{}.png", blake3::hash(&bytes).to_hex())));
    assert_eq!(std::fs::read(&kept).unwrap(), bytes, "the PNG byte for byte");
    assert_eq!(image::open(&kept).unwrap().to_rgba8().get_pixel(0, 0)[3], 0, "transparency kept");
    assert_eq!(watermark::store_picture(&logo, &store).unwrap(), kept, "the same picture, the same copy");
    assert_eq!(watermark::store_picture(&kept, &store).unwrap(), kept, "a copy already there stays");
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 1);
    let jpg = downloads.join("mark.jpg");
    std::fs::write(&jpg, crate::preview::encode_jpeg(&RgbImage::from_pixel(30, 10, Rgb([0, 0, 255])), 95).unwrap()).unwrap();
    let k2 = watermark::store_picture(&jpg, &store).unwrap();
    assert_eq!(image::guess_format(&std::fs::read(&k2).unwrap()).unwrap(), image::ImageFormat::Png);
    let svg = downloads.join("festival.svg");
    std::fs::write(&svg, GLOW_SVG).unwrap();
    let k3 = watermark::store_picture(&svg, &store).unwrap();
    assert_eq!((k3.extension().unwrap(), std::fs::read(&k3).unwrap()), (std::ffi::OsStr::new("svg"), GLOW_SVG.as_bytes().to_vec()));
    let gif = downloads.join("logo.gif");
    std::fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    let e = watermark::store_picture(&gif, &store).unwrap_err().to_string();
    assert!(e.contains("isn't a PNG, JPEG or SVG"), "{e}");
    std::fs::write(downloads.join("bad.svg"), "<svg not closed").unwrap();
    assert!(watermark::store_picture(&downloads.join("bad.svg"), &store).is_err());
    std::fs::write(downloads.join("logo.txt"), "not a picture").unwrap();
    assert!(watermark::store_picture(&downloads.join("logo.txt"), &store).is_err());
}

/// An SVG logo like an event's: a gradient, a mask and a Gaussian-blur glow (feGaussianBlur + feMerge).
const GLOW_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="400" height="200">
  <defs>
    <linearGradient id="neon" x1="0" y1="0" x2="0" y2="100" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#00E7FF"/><stop offset="1" stop-color="#FF2BD6"/>
    </linearGradient>
    <filter id="glow" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur stdDeviation="6" result="b"/>
      <feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
    <mask id="m"><rect width="200" height="100" fill="white"/><circle cx="100" cy="50" r="12" fill="black"/></mask>
  </defs>
  <g filter="url(#glow)" mask="url(#m)"><rect x="40" y="25" width="120" height="50" rx="8" fill="url(#neon)"/></g>
</svg>"##;

/// The SVG is drawn at the export's size: its gradient top to bottom, the mask's hole, and a soft
/// glow outside the shape (the blur filter rendered, not dropped).
#[test]
fn svg_watermark_renders_its_filters_at_the_export_size() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("grey.jpg");
    std::fs::write(&src, crate::preview::encode_jpeg(&RgbImage::from_pixel(1000, 500, Rgb([0, 0, 0])), 95).unwrap()).unwrap();
    let svg = t.path().join("festival.svg");
    std::fs::write(&svg, GLOW_SVG).unwrap();
    // 0.4 of 1000 px = 400 px wide, centred: the SVG's 200×100 box at 2×.
    let w = Watermark { image: svg.display().to_string(), text: None, corner: Corner::Centre, size: 0.4, opacity: 1.0, shadow: false };
    let f = written(
        export(&src, &Edit::default(), &t.path().join("out"), &Options { watermarks: vec![w], quality: 100, ..Options::default() }, 0)
            .unwrap(),
    );
    let img = image::open(&f).unwrap().to_rgb8();
    assert_eq!(img.dimensions(), (1000, 500), "the photo's size, not the SVG's");
    let (x0, y0) = (300, 150); // the mark's top-left (400×200)
    let at = |x: u32, y: u32| *img.get_pixel(x0 + x * 2, y0 + y * 2);
    let (top, bottom) = (at(100, 30), at(60, 70));
    assert!(top[2] > 150 && top[1] > 120 && top[0] < 120, "cyan near the top: {top:?}");
    assert!(bottom[0] > 150 && bottom[2] > 120, "magenta near the bottom: {bottom:?}");
    let hole = at(100, 50);
    assert!(hole.0.iter().all(|&c| c < 40), "the mask's hole: {hole:?}");
    let glow = at(100, 20); // 5 units above the shape: only the blur reaches there
    assert!(glow.0.iter().any(|&c| c > 20), "the blur's glow outside the shape: {glow:?}");
    let far = at(100, 2);
    assert!(far.0.iter().all(|&c| c < 15), "and fades out: {far:?}");
}

/// Two of your watermarks on one export (a logo bottom left, an event's SVG bottom right), from
/// copies that outlive the files they were made from: only those two corners change.
#[test]
fn saved_watermarks_land_in_their_two_corners_after_the_sources_are_deleted() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("grey.jpg");
    std::fs::write(&src, crate::preview::encode_jpeg(&RgbImage::from_pixel(600, 400, Rgb([128, 128, 128])), 95).unwrap()).unwrap();
    let downloads = t.path().join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let logo = downloads.join("logo.png");
    image::RgbaImage::from_pixel(50, 20, image::Rgba([255, 0, 0, 255])).save(&logo).unwrap();
    let svg = downloads.join("festival.svg");
    std::fs::write(&svg, GLOW_SVG).unwrap();
    let store = t.path().join("watermarks");
    let (k1, k2) = (watermark::store_picture(&logo, &store).unwrap(), watermark::store_picture(&svg, &store).unwrap());
    std::fs::remove_dir_all(&downloads).unwrap();
    let saved = |image: &Path, corner| watermark::SavedWatermark {
        image: image.display().to_string(),
        corner,
        size: 0.2,
        opacity: 1.0,
        ..Default::default()
    };
    let mut list = vec![saved(&k1, Corner::BottomLeft), saved(&k2, Corner::BottomRight)];
    list.push(watermark::SavedWatermark { on: false, text: Some("OFF".into()), corner: Corner::TopLeft, ..Default::default() });
    let marks = watermark::active(&list).unwrap();
    assert_eq!(marks.len(), 2, "the one that's off isn't laid");
    let run = |dir: &str, watermarks| {
        let f = written(
            export(&src, &Edit::default(), &t.path().join(dir), &Options { watermarks, quality: 100, ..Options::default() }, 0).unwrap(),
        );
        image::open(&f).unwrap().to_rgb8()
    };
    let (a, b) = (run("a", marks), run("b", vec![]));
    let (mut left, mut right, mut elsewhere) = (0, 0, 0);
    for (x, y, p) in a.enumerate_pixels() {
        if (0..3).any(|k| (p[k] as i32 - b.get_pixel(x, y)[k] as i32).abs() > 30) {
            match (x, y) {
                (x, y) if y > 400 * 2 / 3 && x < 600 / 3 => left += 1,
                (x, y) if y > 400 * 2 / 3 && x > 600 * 2 / 3 => right += 1,
                _ => elsewhere += 1,
            }
        }
    }
    assert!(left > 500 && right > 500 && elsewhere == 0, "bottom left {left}, bottom right {right}, elsewhere {elsewhere}");
    // Without its picture (the data folder wiped) a mark says so rather than exporting without it.
    std::fs::remove_file(&k1).unwrap();
    assert!(watermark::active(&list).is_err());
    // A text watermark needs no picture and is named by its text; text the font can't draw is refused.
    let text = watermark::SavedWatermark { text: Some("© Test 2026".into()), ..Default::default() }.checked().unwrap();
    assert_eq!(text.name, "© Test 2026");
    assert!(watermark::SavedWatermark { text: Some("张".into()), ..text.clone() }.checked().is_err());
    assert_eq!(watermark::find(&list, "2"), Some(1));
    assert_eq!(watermark::find(&[text], "© TEST 2026"), Some(0));
}

#[test]
fn corners_by_name() {
    assert_eq!(Corner::parse("bottom-left"), Some(Corner::BottomLeft));
    assert_eq!(Corner::parse("Bottom_Right"), Some(Corner::BottomRight));
    assert_eq!(Corner::parse("center"), Some(Corner::Centre));
    assert_eq!(Corner::parse("middle"), None);
    for c in Corner::ALL {
        assert_eq!(Corner::parse(c.id()), Some(c));
    }
}
