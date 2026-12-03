//! The gain map file, read back byte by byte, by `craft-gainmap`'s reader and (on a Mac) by Apple's
//! decoder, and its HDR rendition rebuilt.

use super::*;

/// The JPEG's APP segments before its first non-APP marker: (marker, payload).
fn apps(jpeg: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = vec![];
    let mut at = 2;
    while at + 4 <= jpeg.len() && jpeg[at] == 0xFF && (0xE0..=0xEF).contains(&jpeg[at + 1]) {
        let len = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
        out.push((jpeg[at + 1], &jpeg[at + 4..at + 2 + len]));
        at += 2 + len;
    }
    out
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

/// A 48×32 picture with a light at (30, 10) whose HDR rendition is four times brighter, and its gains.
fn scene() -> (RgbImage, Vec<f32>) {
    let lit = |x: u32, y: u32| (26..34).contains(&x) && (6..14).contains(&y);
    let img = RgbImage::from_fn(48, 32, |x, y| image::Rgb(if lit(x, y) { [255, 250, 240] } else { [40, 60, 80] }));
    let gains = (0..32).flat_map(|y| (0..48).map(move |x| if lit(x, y) { 4.0 } else { 1.0 })).collect();
    (img, gains)
}

/// A file as `export::encode` makes it: the SDR JPEG with an XMP packet of its own (a keyword), the
/// gain map's directory added to it, then [`assemble`].
fn hdr_file() -> Vec<u8> {
    let (img, gains) = scene();
    let (gain, meta) = gain_image(&img, &gains, 90).expect("a gain map");
    assert!((meta.max[0] - 2.0).abs() < 0.02, "two stops: {:?}", meta.max);
    let mut primary = vec![];
    jpeg_encoder::Encoder::new(&mut primary, 90).encode(img.as_raw(), 48, 32, jpeg_encoder::ColorType::Rgb).unwrap();
    let own = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:subject><rdf:Bag><rdf:li>dance</rdf:li></rdf:Bag></dc:subject></rdf:Description>\
</rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>";
    let seg = segment(0xE1, &[XMP_NS, primary_xmp(Some(own), gain.len()).as_bytes()].concat()).unwrap();
    primary.splice(2..2, seg);
    assemble(primary, &gain).expect("assembled")
}

/// The MPF index points at the gain map image exactly (offset from its byte-order mark, sizes); the
/// primary has one XMP packet with both its own metadata and the directory; the gain map's ISO and
/// `hdrgm` metadata read back alike.
#[test]
fn the_file_is_laid_out_as_ultra_hdr() {
    let file = hdr_file();
    let segs = apps(&file);
    let xmps: Vec<&str> = segs
        .iter()
        .filter(|(m, p)| *m == 0xE1 && p.starts_with(XMP_NS))
        .map(|(_, p)| std::str::from_utf8(&p[XMP_NS.len()..]).unwrap())
        .collect();
    assert_eq!(xmps.len(), 1, "one XMP packet");
    assert!(xmps[0].contains("<rdf:li>dance</rdf:li>"), "the export's own metadata stays");
    assert!(xmps[0].contains("hdrgm:Version=\"1.0\"") && xmps[0].contains("Item:Semantic=\"GainMap\""));
    let iso = segs.iter().find(|(m, p)| *m == 0xE2 && p.starts_with(craft_gainmap::ISO_URN)).expect("primary ISO").1;
    assert_eq!(&iso[craft_gainmap::ISO_URN.len()..], &[0, 0, 0, 0], "the primary's ISO block is the version only");
    let mpf_at = file.windows(8).position(|w| w[0..2] == [0xFF, 0xE2] && &w[4..8] == b"MPF\0").expect("MPF");
    let base = mpf_at + 8;
    assert_eq!(&file[base..base + 4], b"MM\0*");
    let entries = base + 50;
    let (primary_len, gain_len, gain_off) =
        (be32(&file, entries + 4) as usize, be32(&file, entries + 20) as usize, be32(&file, entries + 24) as usize);
    assert_eq!(primary_len + gain_len, file.len(), "the two images are the whole file");
    assert_eq!(base + gain_off, primary_len, "the gain map starts where the primary ends");
    assert!(xmps[0].contains(&format!("Item:Length=\"{gain_len}\"")));
    let gain = &file[primary_len..];
    let gsegs = apps(gain);
    let iso = gsegs.iter().find(|(m, p)| *m == 0xE2 && p.starts_with(craft_gainmap::ISO_URN)).unwrap().1;
    let from_iso = craft_gainmap::GainMapMeta::from_iso(&iso[craft_gainmap::ISO_URN.len()..]).expect("ISO 21496-1 reads back");
    let gx = std::str::from_utf8(&gsegs.iter().find(|(m, _)| *m == 0xE1).unwrap().1[XMP_NS.len()..]).unwrap();
    let from_xmp = craft_gainmap::GainMapMeta::from_hdrgm_xmp(gx).expect("hdrgm reads back");
    assert!(!from_iso.multichannel && (from_iso.max[0] - 2.0).abs() < 0.02 && from_iso.base_headroom == 0.0);
    assert!((from_xmp.max[0] - from_iso.max[0]).abs() < 1e-3 && (from_xmp.alternate_headroom - from_iso.alternate_headroom).abs() < 1e-3);
    assert!(has_gain_map(&file), "recognised as a gain map file");
    assert!(!has_gain_map(&file[primary_len..]), "the gain map image alone isn't one");
    // Any JPEG reader sees the SDR picture.
    let sdr = image::load_from_memory(&file).unwrap().to_rgb8();
    assert_eq!(sdr.dimensions(), (48, 32));
}

/// Read back and applied in full, the gain map rebuilds the HDR rendition asked for: the light four
/// times brighter, the rest as it was.
#[test]
fn the_hdr_rendition_comes_back() {
    let file = hdr_file();
    let primary_len = file.windows(2).enumerate().skip(2).find(|(_, w)| *w == [0xFF, 0xD8]).map(|(i, _)| i).unwrap();
    let gain = &file[primary_len..];
    let iso = apps(gain).into_iter().find(|(m, p)| *m == 0xE2 && p.starts_with(craft_gainmap::ISO_URN)).unwrap().1;
    let meta = craft_gainmap::GainMapMeta::from_iso(&iso[craft_gainmap::ISO_URN.len()..]).unwrap();
    let g = image::load_from_memory(gain).unwrap().to_luma8();
    let map = craft_gainmap::GainImage { width: g.width() as usize, height: g.height() as usize, channels: 1, data: g.into_raw() };
    let sdr = image::load_from_memory(&file).unwrap().to_rgb8();
    let lin = |c: u8| crate::develop::srgb_to_lin(c as f32 / 255.0);
    let mut px: Vec<[f32; 3]> = sdr.pixels().map(|p| p.0.map(lin)).collect();
    let before = px.clone();
    craft_gainmap::apply(&mut px, 48, 32, &map, &meta, 1.0).unwrap();
    let y = |p: [f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let ratio = |x: usize, yy: usize| (y(px[yy * 48 + x]) + 1.0 / 64.0) / (y(before[yy * 48 + x]) + 1.0 / 64.0);
    assert!((ratio(30, 10) - 4.0).abs() < 0.25, "the light: x{}", ratio(30, 10));
    assert!((ratio(5, 25) - 1.0).abs() < 0.05, "the rest: x{}", ratio(5, 25));
}

/// A picture with nothing above white gets no gain map: the export stays a plain JPEG.
#[test]
fn nothing_above_white_writes_no_gain_map() {
    let (img, _) = scene();
    assert!(gain_image(&img, &vec![1.0; 48 * 32], 90).is_none());
    assert!(gain_image(&img, &vec![1.01; 48 * 32], 90).is_none(), "below MIN_STOPS");
    assert!(gain_image(&img, &[2.0; 10], 90).is_none(), "gains of another size");
}

/// Apple's own decoder finds the ISO 21496-1 gain map in the file.
#[cfg(target_os = "macos")]
#[test]
fn imageio_reads_the_gain_map() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("hdr.jpg");
    std::fs::write(&p, hdr_file()).unwrap();
    assert!(crate::apple::imageio::has_gain_map(&p));
    let plain = d.path().join("sdr.jpg");
    let (img, _) = scene();
    img.save(&plain).unwrap();
    assert!(!crate::apple::imageio::has_gain_map(&plain));
}
