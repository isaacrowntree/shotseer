#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests: a panic is the failure report")]

use super::*;
use crate::testkit::{Exif, jpeg_with, tiff_with};

/// The tiny GeoNames dump of [`crate::testkit::geonames`] (never the real download).
pub(crate) fn fixture() -> (String, String, String) {
    crate::testkit::geonames()
}

pub(crate) fn gazetteer() -> Gazetteer {
    let (c, a, n) = fixture();
    Gazetteer::from_geonames(&c, &a, &n).unwrap()
}

#[test]
fn the_nearest_place_comes_with_its_state_and_country() {
    let g = gazetteer();
    assert_eq!(g.len(), 8, "the broken row is skipped");
    // On Bondi's sand: the nearest place is Bondi Beach, a part of Sydney 7 km from its centre.
    let near = g.nearest([-33.8915, 151.2767], TAG_KM).unwrap();
    assert_eq!(near.name, "Bondi Beach");
    assert!(near.km < 0.5, "{}", near.km);
    // As Lightroom names it: the town Sydney, Bondi Beach its sublocation.
    let p = g.locate([-33.8915, 151.2767], TAG_KM).unwrap();
    assert_eq!((p.name.as_str(), p.sublocation.as_deref()), ("Sydney", Some("Bondi Beach")));
    assert_eq!(p.state.as_deref(), Some("New South Wales"));
    assert_eq!((p.country.as_str(), p.country_code.as_str()), ("Australia", "AU"));
    assert_eq!(p.label(), "Bondi Beach, Sydney, New South Wales, Australia");
    // Lisbon's division is Lisbon: said once. Nearer Lisbon's centre than the Baixa: no sublocation.
    assert_eq!(g.locate([38.72, -9.14], TAG_KM).unwrap().label(), "Lisbon, Portugal");
    assert_eq!(g.locate([38.711, -9.1375], TAG_KM).unwrap().label(), "Baixa, Lisbon, Portugal");
    // The Circular Quay: Sydney, and Bondi Beach is too far (over 3 km) to be its part of town.
    let quay = g.locate([-33.861, 151.211], TAG_KM).unwrap();
    assert_eq!((quay.name.as_str(), quay.sublocation), ("Sydney", None));
}

#[test]
fn far_from_any_place_is_no_place_and_the_dateline_is_crossed() {
    let g = gazetteer();
    assert_eq!(g.nearest([-40.0, 160.0], TAG_KM), None, "the Tasman Sea");
    assert_eq!(g.nearest([0.0, 0.0], 20_000.0).map(|p| p.km < 20_000.0), Some(true), "a wide search finds something");
    // Just west of the dateline (-179.97) is 8 km from a town just east of it (179.95).
    let p = g.nearest([-16.5, -179.97], TAG_KM).unwrap();
    assert_eq!(p.name, "Dateline Town");
    assert!(p.km < 10.0, "{}", p.km);
    assert_eq!(g.nearest([f64::NAN, 0.0], TAG_KM), None);
}

#[test]
fn places_are_found_by_name_without_accents_biggest_first() {
    let g = gazetteer();
    let p = g.find("sao paulo").unwrap();
    assert_eq!((p.name.as_str(), p.country_code.as_str()), ("São Paulo", "BR"));
    assert_eq!(g.find("São Paulo").unwrap().name, "São Paulo");
    assert_eq!(g.find("REYKJAVIK").unwrap().name, "Reykjavík");
    // Two Lisbons: Portugal's (517 802 people), not Maine's.
    assert_eq!(g.find("Lisbon").unwrap().country_code, "PT");
    assert_eq!(g.find("Atlantis"), None);
    assert_eq!(g.find("  "), None);
    assert_eq!(g.country("portugal"), Some(("PT".into(), "Portugal".into())));
}

#[test]
fn the_index_round_trips_and_a_damaged_file_is_refused_not_a_panic() {
    let g = gazetteer();
    let b = g.to_bytes();
    let back = Gazetteer::from_bytes(&b).unwrap();
    assert_eq!(back.nearest([-33.8915, 151.2767], TAG_KM), g.nearest([-33.8915, 151.2767], TAG_KM));
    assert_eq!(back.find("Lisbon"), g.find("Lisbon"));
    for cut in [0, 8, 40, b.len() / 2, b.len() - 1] {
        assert!(Gazetteer::from_bytes(&b[..cut]).is_err(), "cut at {cut}");
    }
    let mut bad = b.clone();
    let n = bad.len();
    bad[n - 4..].copy_from_slice(&999u32.to_le_bytes()); // the last cell points past the places
    assert!(Gazetteer::from_bytes(&bad).is_err());
    assert!(Gazetteer::from_geonames("", "", "").is_err(), "no countries");
    let (_, a, n) = fixture();
    assert!(Gazetteer::from_geonames("nothing here", &a, &n).is_err(), "no places");
}

#[test]
fn the_component_is_built_from_the_downloads_and_keeps_only_the_index() {
    let d = tempfile::tempdir().unwrap();
    let (c, a, n) = fixture();
    // GeoNames ships the cities as a zip.
    {
        let mut z = zip::ZipWriter::new(std::fs::File::create(d.path().join("cities1000.zip")).unwrap());
        z.start_file("cities1000.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, c.as_bytes()).unwrap();
        z.finish().unwrap();
    }
    std::fs::write(d.path().join("admin1CodesASCII.txt"), a).unwrap();
    std::fs::write(d.path().join("countryInfo.txt"), n).unwrap();
    let kept = index::build_in(d.path()).unwrap();
    assert_eq!(kept, [index::FILE, "ATTRIBUTION.txt"]);
    let mut left: Vec<String> =
        std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["ATTRIBUTION.txt", index::FILE]);
    assert!(std::fs::read_to_string(d.path().join("ATTRIBUTION.txt")).unwrap().contains("CC BY 4.0"));
    let g = Gazetteer::load(&d.path().join(index::FILE)).unwrap();
    assert_eq!(g.find("Sydney").unwrap().state.as_deref(), Some("New South Wales"));
}

// ---------- where a file was taken ----------

#[test]
fn exif_gps_is_read_from_raws_and_jpegs() {
    let d = tempfile::tempdir().unwrap();
    let exif = Exif::at("2026:11:08 14:00:00").gps(-33.8915, 151.2767);
    let raw = d.path().join("A.ARW");
    std::fs::write(&raw, tiff_with(&exif, None, b"sensor")).unwrap();
    let jpg = d.path().join("B.JPG");
    std::fs::write(&jpg, jpeg_with(&crate::preview::encode_jpeg(&image::RgbImage::new(8, 8), 80).unwrap(), &exif)).unwrap();
    for p in [&raw, &jpg] {
        let g = crate::media::read_meta(p).unwrap().gps.unwrap();
        assert!((g[0] + 33.8915).abs() < 1e-5 && (g[1] - 151.2767).abs() < 1e-5, "{p:?}: {g:?}");
        assert_eq!(gps_of(p), Some(g));
    }
    // West and north.
    let w = d.path().join("C.ARW");
    std::fs::write(&w, tiff_with(&Exif::at("2026:11:08 14:00:00").gps(38.72, -9.14), None, b"x")).unwrap();
    let g = gps_of(&w).unwrap();
    assert!((g[0] - 38.72).abs() < 1e-5 && (g[1] + 9.14).abs() < 1e-5, "{g:?}");
    // No GPS block, and a camera's 0,0 without a fix.
    let none = d.path().join("D.ARW");
    std::fs::write(&none, tiff_with(&Exif::at("2026:11:08 14:00:00"), None, b"x")).unwrap();
    assert_eq!(gps_of(&none), None);
    let zero = d.path().join("E.ARW");
    std::fs::write(&zero, tiff_with(&Exif::at("2026:11:08 14:00:00").gps(0.0, 0.0), None, b"x")).unwrap();
    assert_eq!(gps_of(&zero), None);
}

#[test]
fn a_lightroom_location_in_the_sidecar_wins_over_the_cameras() {
    let d = tempfile::tempdir().unwrap();
    let raw = d.path().join("DSC1.ARW");
    std::fs::write(&raw, tiff_with(&Exif::at("2026:11:08 14:00:00").gps(-33.8915, 151.2767), None, b"x")).unwrap();
    std::fs::write(
        d.path().join("DSC1.xmp"),
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" exif:GPSLatitude=\"38,43.2N\" exif:GPSLongitude=\"9,8.4W\"/>\
         </rdf:RDF></x:xmpmeta>",
    )
    .unwrap();
    let g = gps_of(&raw).unwrap();
    assert!((g[0] - 38.72).abs() < 1e-9 && (g[1] + 9.14).abs() < 1e-9, "{g:?}");
    assert_eq!(gazetteer().nearest(g, TAG_KM).unwrap().name, "Lisbon");
}

#[test]
fn xmp_coordinates_in_both_forms() {
    assert_eq!(crate::xmp::parse_gps_coord("33,52.5S"), Some(-33.875));
    assert!(crate::xmp::parse_gps_coord("151,12,36E").is_some_and(|v| (v - 151.21).abs() < 1e-9));
    assert_eq!(crate::xmp::parse_gps_coord("9,8.4W"), Some(-9.14));
    assert_eq!(crate::xmp::parse_gps_coord("33.5"), None);
    assert_eq!(crate::xmp::parse_gps_coord("a,bN"), None);
    assert_eq!(crate::xmp::parse_gps_coord(""), None);
}

#[test]
fn clips_say_where_in_sony_xml_or_iso_6709() {
    let sony = "<NonRealTimeMeta><AcquisitionRecord><Group name=\"ExifGPS\">\
        <Item name=\"LatitudeRef\" value=\"S\"/><Item name=\"Latitude\" value=\"33:53:29.400\"/>\
        <Item name=\"LongitudeRef\" value=\"E\"/><Item name=\"Longitude\" value=\"151:16:36.120\"/>\
        </Group></AcquisitionRecord></NonRealTimeMeta>";
    let g = sony_xml_gps(sony).unwrap();
    assert!((g[0] + 33.8915).abs() < 1e-6 && (g[1] - 151.2767).abs() < 1e-6, "{g:?}");
    assert_eq!(sony_xml_gps("<NonRealTimeMeta/>"), None);
    assert_eq!(parse_iso6709("+38.7200-009.1400/"), Some([38.72, -9.14]));
    assert_eq!(parse_iso6709("-33.8915+151.2767+012.000/"), Some([-33.8915, 151.2767]));
    assert_eq!(parse_iso6709("38.72-9.14"), None);
    assert_eq!(parse_iso6709("+0.0+0.0/"), None);

    // An MP4 with moov/udta/©xyz (a phone or a DJI drone), and a clip's Sony XML beside it.
    let d = tempfile::tempdir().unwrap();
    let boxed = |kind: &[u8; 4], body: &[u8]| {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(kind);
        b.extend(body);
        b
    };
    let text = b"+38.7200-009.1400/";
    let mut xyz = (text.len() as u16).to_be_bytes().to_vec();
    xyz.extend(0x15c7u16.to_be_bytes());
    xyz.extend(text);
    let moov = boxed(b"moov", &[boxed(b"mvhd", &[0; 100]), boxed(b"udta", &boxed(b"\xA9xyz", &xyz))].concat());
    let mp4 = d.path().join("DJI_0001.MP4");
    std::fs::write(&mp4, [boxed(b"ftyp", b"isom0000"), moov, boxed(b"mdat", &[0; 64])].concat()).unwrap();
    assert_eq!(gps_of(&mp4), Some([38.72, -9.14]));
    let sony_clip = d.path().join("C0001.MP4");
    std::fs::write(&sony_clip, [boxed(b"ftyp", b"XAVC0000"), boxed(b"moov", &boxed(b"mvhd", &[0; 100]))].concat()).unwrap();
    assert_eq!(gps_of(&sony_clip), None);
    std::fs::write(d.path().join("C0001M01.XML"), sony).unwrap();
    assert!(gps_of(&sony_clip).is_some());
}

// ---------- tagging ----------

fn library() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join(crate::library::STATE_DIR)).unwrap();
    std::fs::create_dir_all(d.path().join("2026/2026-11-08")).unwrap();
    d
}

fn raw_at(root: &Path, name: &str, gps: Option<[f64; 2]>) -> PathBuf {
    let mut e = Exif::at("2026:11:08 14:00:00");
    if let Some([a, b]) = gps {
        e = e.gps(a, b);
    }
    let p = root.join("2026/2026-11-08").join(name);
    std::fs::write(&p, tiff_with(&e, None, name.as_bytes())).unwrap();
    p
}

#[test]
fn tagging_names_the_place_and_never_replaces_one() {
    let lib = library();
    let root = lib.path();
    let bondi = raw_at(root, "A.ARW", Some([-33.8915, 151.2767]));
    let sea = raw_at(root, "B.ARW", Some([-40.0, 160.0]));
    let none = raw_at(root, "C.ARW", None);
    let lightrooms = raw_at(root, "D.ARW", Some([-33.8915, 151.2767]));
    let sidecar = root.join("2026/2026-11-08/D.xmp");
    let lr = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
        <rdf:Description rdf:about=\"\" xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\" photoshop:SidecarForExtension=\"ARW\" photoshop:City=\"Manly\"/>\
        </rdf:RDF></x:xmpmeta>";
    std::fs::write(&sidecar, lr).unwrap();
    let yours = raw_at(root, "E.ARW", Some([38.72, -9.14]));
    crate::library::set_iptc(&yours, &crate::library::Iptc { location: Some("Alfama".into()), ..Default::default() }).unwrap();
    let g = gazetteer();
    let all = [bondi.clone(), sea, none, lightrooms.clone(), yours.clone()];

    // A dry run says what it would do and writes nothing.
    let before = std::fs::read(root.join(".siftshot/iptc.json")).unwrap();
    let dry = tag_many(&all, &g, true).unwrap();
    let outcomes: Vec<Outcome> = dry.iter().map(|t| t.outcome).collect();
    assert_eq!(outcomes, [Outcome::WouldTag, Outcome::NoPlaceNear, Outcome::NoGps, Outcome::HasPlace, Outcome::HasPlace]);
    assert_eq!(std::fs::read(root.join(".siftshot/iptc.json")).unwrap(), before);
    assert_eq!(dry[3].existing.as_deref(), Some("Manly"));
    assert_eq!(dry[3].existing_from.as_deref(), Some("its sidecar"));
    assert_eq!(dry[4].existing_from.as_deref(), Some("Siftshot"));

    let done = tag_many(&all, &g, false).unwrap();
    assert_eq!(done[0].outcome, Outcome::Tagged);
    let iptc = crate::library::load_iptc(root);
    let a = &iptc["2026/2026-11-08/A.ARW"];
    assert_eq!(
        (a.location.as_deref(), a.city.as_deref(), a.state.as_deref(), a.country.as_deref(), a.country_code.as_deref()),
        (Some("Bondi Beach"), Some("Sydney"), Some("New South Wales"), Some("Australia"), Some("AU"))
    );
    assert!(!iptc.contains_key("2026/2026-11-08/D.ARW"), "Lightroom's place stays Lightroom's");
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), lr, "its sidecar is untouched");
    assert_eq!(iptc["2026/2026-11-08/E.ARW"].city, None, "your own place is kept as you wrote it");
    // Again: everything has its place now.
    assert_eq!(tag_many(&[bondi], &g, false).unwrap()[0].outcome, Outcome::HasPlace);
}

#[test]
fn a_place_goes_into_lightrooms_fields_with_the_country_code() {
    let want = crate::xmp::Want {
        iptc: crate::library::Iptc {
            city: Some("Bondi Beach".into()),
            state: Some("New South Wales".into()),
            country: Some("Australia".into()),
            country_code: Some("AU".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let m = crate::xmp::merge(None, "ARW", &want, crate::xmp::Force::default(), "2026-11-29T10:00:00+11:00").unwrap();
    let xml = m.xml.unwrap();
    for s in [
        "photoshop:City=\"Bondi Beach\"",
        "photoshop:State=\"New South Wales\"",
        "photoshop:Country=\"Australia\"",
        "Iptc4xmpCore:CountryCode=\"AU\"",
    ] {
        assert!(xml.contains(s), "{s} in {xml}");
    }
    let back = crate::xmp::carried(&xml).iptc;
    assert_eq!(back.country_code.as_deref(), Some("AU"));
}
