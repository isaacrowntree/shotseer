//! Entry points for the fuzz targets (`fuzz/`, `cargo xtask fuzz <target> [secs]`): each feeds untrusted
//! bytes to one parser the way shotseer meets them (sidecars from anywhere, files on cards, models
//! downloaded from the web, requests from the LAN). Built only for fuzzing and tests; any panic is a bug.
//! `tests::entry_points_take_their_seeds` runs every seed in `fuzz/seeds/` through them in `cargo test`.

use std::io::BufReader;
use std::path::PathBuf;

/// A Lightroom XMP sidecar: parsed, written back (byte for byte when it parses), and merged with marks.
pub fn xmp(data: &[u8]) {
    let Ok(s) = std::str::from_utf8(data) else { return };
    if let Ok(d) = crate::xmp::doc::Doc::parse(s) {
        assert_eq!(d.write(), s, "a parsed sidecar must write back unchanged");
        let _ = d.descriptions();
    }
    let want = crate::xmp::Want { rating: Some(3), flag: Some("pick".into()), label: Some("Red".into()), ..Default::default() };
    let _ = crate::xmp::merge(Some(s), "ARW", &want, crate::xmp::Force::default(), "2026-11-28T12:00:00");
}

/// An ONNX model's protobuf (People's identity models on MLX).
pub fn onnx(data: &[u8]) {
    let _ = crate::people::onnxpb::parse(data);
}

/// A file on a card, as a photo (EXIF in JPEG, TIFF RAWs, HEIF), a clip (`moov/mvhd`) and a Sony XML sidecar.
pub fn media(data: &[u8]) {
    thread_local! {
        static DIR: PathBuf = {
            let d = std::env::temp_dir().join(format!("shotseer-fuzz-media-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&d);
            d
        };
    }
    DIR.with(|d| {
        for name in ["C0001.ARW", "C0001.MP4", "C0001M01.XML"] {
            let p = d.join(name);
            if std::fs::write(&p, data).is_err() {
                return;
            }
            let _ = crate::media::read_meta(&p);
            let _ = crate::media::mp4_time(&p);
            let _ = crate::media::sony_xml_time(&p);
        }
    });
}

/// A sync request as it arrives on port 47821: request line and headers, the query of an upload, then
/// the body as each JSON call's request type.
pub fn sync_request(data: &[u8]) {
    let mut r = BufReader::new(data);
    if !crate::sync::fuzz_head(&mut r) {
        return;
    }
    let body = std::io::BufRead::fill_buf(&mut r).unwrap_or_default();
    let _ = serde_json::from_slice::<crate::sync::PairStart>(body);
    let _ = serde_json::from_slice::<crate::sync::PairFinish>(body);
    let _ = serde_json::from_slice::<crate::sync::HaveRequest>(body);
    let _ = serde_json::from_slice::<crate::sync::Meta>(body);
    let _ = serde_json::from_slice::<crate::sync::VerifyRequest>(body);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn seeds(target: &str) -> Vec<Vec<u8>> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/seeds").join(target);
        let mut v: Vec<Vec<u8>> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| std::fs::read(e.path()).unwrap()).collect();
        assert!(!v.is_empty(), "no seeds in {}", dir.display());
        v.push(vec![]);
        v
    }

    /// Every fuzz target's seeds go through its entry point without a panic (the fuzzers start from these).
    #[test]
    fn entry_points_take_their_seeds() {
        seeds("xmp").iter().for_each(|s| super::xmp(s));
        seeds("onnx").iter().for_each(|s| super::onnx(s));
        seeds("media").iter().for_each(|s| super::media(s));
        seeds("sync_request").iter().for_each(|s| super::sync_request(s));
    }

    /// The seeds reach past the first check of each parser (a seed that's rejected at once teaches the fuzzer little).
    #[test]
    fn seeds_are_valid_inputs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/seeds");
        let s = std::fs::read_to_string(dir.join("xmp/lightroom-arw.xmp")).unwrap();
        assert!(crate::xmp::doc::Doc::parse(&s).is_ok());
        assert!(crate::people::onnxpb::parse(&std::fs::read(dir.join("onnx/toy.onnx")).unwrap()).is_ok());
        let m = dir.join("media");
        for f in ["raw.arw", "photo.jpg", "plain.tif"] {
            assert!(crate::media::read_meta(&m.join(f)).and_then(|m| m.taken).is_some(), "{f}");
        }
        assert!(crate::media::mp4_time(&m.join("clip.mp4")).is_some());
        assert!(crate::media::sony_xml_time(&m.join("sidecar.xml")).is_some());
        for f in std::fs::read_dir(dir.join("sync_request")).unwrap().flatten() {
            let b = std::fs::read(f.path()).unwrap();
            assert!(crate::sync::fuzz_head(&mut std::io::BufReader::new(&b[..])), "{}", f.path().display());
        }
    }

    /// Writes the seeds that come from code (`cargo test --lib fuzz::tests::write_seeds -- --ignored`).
    #[test]
    #[ignore]
    fn write_seeds() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/seeds");
        let put = |t: &str, name: &str, b: &[u8]| {
            std::fs::create_dir_all(root.join(t)).unwrap();
            std::fs::write(root.join(t).join(name), b).unwrap();
        };
        use crate::people::onnxpb::tests::{int, ints, model, node};
        let m = model(
            &[("w", vec![2, 3, 2, 2], vec![0.5; 24]), ("g", vec![2, 8], vec![0.25; 16])],
            &[
                node("Conv", &["data", "w"], "c", &[ints("strides", &[2, 2])]),
                node("Flatten", &["c"], "f", &[]),
                node("Gemm", &["f", "g"], "out", &[int("transB", 1)]),
            ],
            "data",
            "out",
        );
        put("onnx", "toy.onnx", &m);
        put(
            "media",
            "raw.arw",
            &crate::testkit::raw_bytes("2026:11:08 10:00:00", Some(&crate::testkit::jpeg_bytes("2026:11:08 10:00:00", b"p")), b"raw"),
        );
        put("media", "photo.jpg", &crate::testkit::jpeg_bytes("2026:11:08 10:00:01", b"payload"));
        put("media", "plain.tif", &crate::testkit::tiff_bytes("2026:11:08 10:00:02", b"payload"));
        // ftyp, then moov holding a version-0 mvhd (2026-11-08 as seconds since 1904).
        let secs: u32 = (1_794_134_400u64 + 2_082_844_800) as u32;
        let mut mvhd = vec![0u8; 4];
        mvhd.extend(secs.to_be_bytes());
        mvhd.extend(secs.to_be_bytes());
        mvhd.extend([0u8; 88]);
        let bx = |t: &[u8; 4], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], t, body].concat();
        let mp4 = [bx(b"ftyp", b"isom\0\0\0\0isom"), bx(b"moov", &bx(b"mvhd", &mvhd))].concat();
        put("media", "clip.mp4", &mp4);
        put(
            "media",
            "sidecar.xml",
            br#"<?xml version="1.0"?><NonRealTimeMeta><CreationDate value="2026-11-08T10:00:00+10:00"/></NonRealTimeMeta>"#,
        );
        put("sync_request", "hello.http", b"GET /v2/hello HTTP/1.1\r\nHost: main\r\n\r\n");
        put(
            "sync_request",
            "have.http",
            b"POST /v2/have HTTP/1.1\r\nContent-Length: 40\r\nX-Shotseer-Device: abc\r\n\r\n{\"stream\":\"photos\",\"files\":[]}",
        );
        put(
            "sync_request",
            "file.http",
            b"PUT /v2/file?stream=photos&rel=2026%2F2026-11-08%2FDSC0001.ARW&hash=00&size=3&mtime=1 HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc",
        );
        put("sync_request", "pair.http", b"POST /v2/pair/start HTTP/1.1\r\nContent-Length: 30\r\n\r\n{\"device_id\":\"d\",\"name\":\"n\"}");
    }
}
