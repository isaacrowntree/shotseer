//! Synthetic camera cards for tests and the UI test fixture (`examples/fixture_card.rs`).
//!
//! Files have the real structures siftshot reads: TIFF-based RAWs with EXIF (Make, Model,
//! DateTimeOriginal) and, for [`Card::photo`], an embedded full-size JPEG preview like a Sony ARW;
//! camera JPEGs with an EXIF APP1; Sony clips with `M01.XML` sidecars and THMBNL thumbnails.
//! [`Card::shot`] makes tiny structural files (fast); [`Card::photo`] and [`Card::video`] make
//! real pictures and footage (for previews, develop and the UI).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "builds test fixtures: a panic is the failing test's report")]
#![doc(hidden)]

use image::RgbImage;
use std::fs;
use std::path::{Path, PathBuf};

/// Little-endian TIFF: IFD0 { Make, Model, Orientation, ExifIFD[, JPEG preview] } → Exif { DateTimeOriginal },
/// then the preview JPEG (if any), then `payload`.
pub fn raw_bytes(taken: &str, preview: Option<&[u8]>, payload: &[u8]) -> Vec<u8> {
    let make = b"SONY\0";
    let model = b"ILCE-7M5\0";
    let n_ifd0: usize = if preview.is_some() { 6 } else { 4 };
    let ifd0_len = 2 + 12 * n_ifd0 + 4;
    let exif_off = 8 + ifd0_len;
    let exif_len = 2 + 12 + 4;
    let make_off = exif_off + exif_len;
    let model_off = make_off + make.len();
    let dt_off = model_off + model.len();
    let preview_off = dt_off + 20;
    let mut b: Vec<u8> = b"II*\0".to_vec();
    b.extend(8u32.to_le_bytes());
    let entry = |b: &mut Vec<u8>, tag: u16, ty: u16, count: u32, val: u32| {
        b.extend(tag.to_le_bytes());
        b.extend(ty.to_le_bytes());
        b.extend(count.to_le_bytes());
        b.extend(val.to_le_bytes());
    };
    b.extend((n_ifd0 as u16).to_le_bytes());
    entry(&mut b, 0x010F, 2, make.len() as u32, make_off as u32);
    entry(&mut b, 0x0110, 2, model.len() as u32, model_off as u32);
    entry(&mut b, 0x0112, 3, 1, 1);
    if let Some(p) = preview {
        entry(&mut b, 0x0201, 4, 1, preview_off as u32); // JPEGInterchangeFormat
        entry(&mut b, 0x0202, 4, 1, p.len() as u32); // JPEGInterchangeFormatLength
    }
    entry(&mut b, 0x8769, 4, 1, exif_off as u32);
    b.extend(0u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    entry(&mut b, 0x9003, 2, 20, dt_off as u32);
    b.extend(0u32.to_le_bytes());
    b.extend(make);
    b.extend(model);
    let mut dt = taken.as_bytes().to_vec();
    dt.push(0);
    assert_eq!(dt.len(), 20, "taken is \"YYYY:MM:DD HH:MM:SS\"");
    b.extend(dt);
    if let Some(p) = preview {
        b.extend(p);
    }
    b.extend(payload);
    b
}

/// A structural RAW (no picture).
pub fn tiff_bytes(taken: &str, payload: &[u8]) -> Vec<u8> {
    raw_bytes(taken, None, payload)
}

/// Put an EXIF APP1 (shot time, camera) into a JPEG right after its SOI.
pub fn with_exif(jpeg: &[u8], taken: &str) -> Vec<u8> {
    let tiff = tiff_bytes(taken, &[]);
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE1];
    b.extend(((tiff.len() + 8) as u16).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(tiff);
    b.extend(&jpeg[2..]);
    b
}

/// A structural JPEG: SOI + EXIF + a comment carrying `payload` (so contents differ) + EOI.
pub fn jpeg_bytes(taken: &str, payload: &[u8]) -> Vec<u8> {
    let mut b = with_exif(&[0xFF, 0xD8], taken);
    b.extend([0xFF, 0xFE]);
    b.extend(((payload.len() + 2) as u16).to_be_bytes());
    b.extend(payload);
    b.extend([0xFF, 0xD9]);
    b
}

/// A believable outdoor picture (sky, sun, hills, houses, grain), different for every seed.
pub fn picture(seed: u64, w: u32, h: u32) -> RgbImage {
    let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let mut rnd = move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((s >> 33) as f32) / (1u64 << 31) as f32
    };
    let (sun_x, sun_y) = (0.2 + 0.6 * rnd(), 0.1 + 0.25 * rnd());
    let hill = [0.55 + 0.1 * rnd(), 2.0 + 3.0 * rnd(), 0.04 + 0.04 * rnd()];
    let warm = rnd();
    let houses: Vec<[f32; 5]> = (0..6).map(|_| [rnd(), 0.05 + 0.08 * rnd(), 0.05 + 0.1 * rnd(), rnd(), rnd()]).collect();
    let mut img = RgbImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let ground = hill[0] + hill[2] * (u * hill[1] * std::f32::consts::TAU).sin();
        let mut c = if v < ground {
            let t = v / ground;
            [0.25 + 0.5 * t + 0.2 * warm, 0.45 + 0.35 * t, 0.85 - 0.25 * t]
        } else {
            let t = (v - ground) / (1.0 - ground);
            [0.25 + 0.2 * t, 0.45 - 0.15 * t + 0.1 * warm, 0.2]
        };
        let d = ((u - sun_x).powi(2) + ((v - sun_y) * h as f32 / w as f32).powi(2)).sqrt();
        let glow = (1.0 - d / 0.08).clamp(0.0, 1.0);
        for (k, g) in [1.0f32, 0.95, 0.75].into_iter().enumerate() {
            c[k] += glow * g;
        }
        for hs in &houses {
            let (hx, hw, hh) = (hs[0], hs[1], hs[2]);
            if u > hx && u < hx + hw && v > ground - hh && v < ground + 0.02 {
                c = [0.5 + 0.4 * hs[3], 0.3 + 0.3 * hs[4], 0.25 + 0.2 * hs[3]];
            }
        }
        let n = ((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663) ^ seed as u32) % 1000) as f32 / 1000.0 - 0.5;
        *p = image::Rgb(c.map(|v| ((v + 0.03 * n).clamp(0.0, 1.0) * 255.0) as u8));
    }
    img
}

pub struct Card {
    pub root: PathBuf,
}

impl Card {
    pub fn new(root: &Path) -> Card {
        fs::create_dir_all(root.join("DCIM/100MSDCF")).unwrap();
        Card { root: root.to_path_buf() }
    }

    fn dcim(&self) -> PathBuf {
        self.root.join("DCIM/100MSDCF")
    }

    /// A structural RAW (+ optional JPEG twin). `taken` is "YYYY:MM:DD HH:MM:SS"; `seed` makes content unique.
    pub fn shot(&self, name: &str, taken: &str, jpeg: bool, seed: &str) -> &Self {
        fs::write(self.dcim().join(format!("{name}.ARW")), tiff_bytes(taken, format!("raw-{seed}").repeat(50).as_bytes())).unwrap();
        if jpeg {
            fs::write(self.dcim().join(format!("{name}.JPG")), jpeg_bytes(taken, format!("jpg-{seed}").as_bytes())).unwrap();
        }
        self
    }

    pub fn lone_jpeg(&self, name: &str, taken: &str, seed: &str) -> &Self {
        fs::write(self.dcim().join(format!("{name}.JPG")), jpeg_bytes(taken, seed.as_bytes())).unwrap();
        self
    }

    /// A real photo: RAW (TIFF with an embedded full-size JPEG preview and `raw_mb` of sensor-ish
    /// data) + its camera JPEG twin, both `w`×`h`.
    pub fn photo(&self, name: &str, taken: &str, seed: u64, (w, h): (u32, u32), raw_mb: usize) -> &Self {
        let jpg = with_exif(&crate::preview::encode_jpeg(&picture(seed, w, h), 90).expect("encode"), taken);
        let sensor: Vec<u8> = (0..raw_mb << 20).map(|i| (i as u64 ^ seed).wrapping_mul(2654435761) as u8).collect();
        fs::write(self.dcim().join(format!("{name}.ARW")), raw_bytes(taken, Some(&jpg), &sensor)).unwrap();
        fs::write(self.dcim().join(format!("{name}.JPG")), &jpg).unwrap();
        self
    }

    /// A Sony clip: CLIP/<name>.MP4 + <name>M01.XML (+ THMBNL/<name>T01.JPG). `created` is ISO-8601 with offset.
    pub fn clip(&self, name: &str, created: &str, seed: &str) -> &Self {
        self.clip_with(name, created, format!("mp4-{seed}").repeat(100).into_bytes(), jpeg_bytes("2026:10:30 10:00:00", b"thumb"))
    }

    /// A Sony clip with real footage (ffmpeg's test pattern and a tone, 6 s of H.264) when ffmpeg is installed.
    pub fn video(&self, name: &str, created: &str, seed: u64) -> &Self {
        self.video_as(name, created, seed, false)
    }

    /// Like [`Card::video`], optionally as 10-bit 4:2:2 HEVC like a Sony A7 V (no browser plays it).
    pub fn video_as(&self, name: &str, created: &str, seed: u64, sony_422: bool) -> &Self {
        let tmp = std::env::temp_dir().join(format!("siftshot-testkit-{}-{name}.mp4", std::process::id()));
        let codec: &[&str] = if sony_422 {
            &["-c:v", "libx265", "-pix_fmt", "yuv422p10le", "-x265-params", "log-level=error"]
        } else {
            &["-c:v", "libx264", "-pix_fmt", "yuv420p"]
        };
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=1280x720:rate=25:duration=6,hue=h={}", seed % 360))
            .args(["-f", "lavfi", "-i", &format!("sine=frequency={}:duration=6", 220 + seed % 600)])
            .args(codec)
            .args(["-c:a", "aac", "-shortest", "-movflags", "+faststart"])
            .arg(&tmp)
            .status()
            .is_ok_and(|s| s.success());
        let mp4 = if made { fs::read(&tmp).unwrap() } else { format!("mp4-{seed}").repeat(100).into_bytes() };
        let _ = fs::remove_file(&tmp);
        let thumb = with_exif(&crate::preview::encode_jpeg(&picture(seed, 320, 180), 85).expect("encode"), "2026:10:30 10:00:00");
        self.clip_with(name, created, mp4, thumb)
    }

    fn clip_with(&self, name: &str, created: &str, mp4: Vec<u8>, thumb: Vec<u8>) -> &Self {
        let clip = self.root.join("M4ROOT/CLIP");
        let th = self.root.join("M4ROOT/THMBNL");
        fs::create_dir_all(&clip).unwrap();
        fs::create_dir_all(&th).unwrap();
        fs::write(clip.join(format!("{name}.MP4")), mp4).unwrap();
        fs::write(
            clip.join(format!("{name}M01.XML")),
            format!(
                "<?xml version=\"1.0\"?>\n<NonRealTimeMeta>\n\t<Duration value=\"48\"/>\n\t<CreationDate value=\"{created}\"/>\n</NonRealTimeMeta>\n"
            ),
        )
        .unwrap();
        fs::write(th.join(format!("{name}T01.JPG")), thumb).unwrap();
        self
    }

    /// Every byte on the card, for "the card was not modified" checks.
    pub fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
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

/// A local download site for component tests (`SIFTSHOT_TEST_COMPONENTS`): plain HTTP/1.1 on
/// 127.0.0.1, files served fast, slowly, or stalling midway. Never the internet.
pub mod downloads {
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// How a file is sent.
    #[derive(Clone, Copy, Debug)]
    pub enum Serve {
        /// All at once.
        Fast,
        /// `chunk` bytes every `every` (a download that takes a while).
        Slow { chunk: usize, every: Duration },
        /// The headers and the first `after` bytes, then nothing, ever (a dropped connection).
        Stall { after: usize },
    }

    #[derive(Default)]
    struct Shared {
        routes: Mutex<HashMap<String, (Vec<u8>, Serve)>>,
        hits: Mutex<HashMap<String, usize>>,
        stop: AtomicBool,
        open: AtomicUsize,
    }

    /// The site; stops when dropped.
    pub struct Site {
        pub port: u16,
        shared: Arc<Shared>,
    }

    /// A URL nothing answers (a computer that's offline): port 1 on loopback refuses connections.
    pub const OFFLINE: &str = "http://127.0.0.1:1";

    impl Site {
        pub fn start() -> Site {
            let l = TcpListener::bind("127.0.0.1:0").expect("bind the test download site");
            let port = l.local_addr().unwrap().port();
            let shared = Arc::new(Shared::default());
            let sh = shared.clone();
            std::thread::spawn(move || {
                for c in l.incoming() {
                    if sh.stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(c) = c else { continue };
                    let sh = sh.clone();
                    std::thread::spawn(move || serve(c, &sh));
                }
            });
            Site { port, shared }
        }

        pub fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }

        pub fn put(&self, path: &str, body: impl Into<Vec<u8>>, how: Serve) {
            self.shared.routes.lock().unwrap().insert(path.to_string(), (body.into(), how));
        }

        /// How many times `path` was requested.
        pub fn hits(&self, path: &str) -> usize {
            self.shared.hits.lock().unwrap().get(path).copied().unwrap_or(0)
        }

        /// A component of the test feed: its check answer at `/<id>.json` and its files at
        /// `/<id>/<name>` (served as given). Returns the feed row.
        pub fn component(&self, id: &str, title: &str, version: &str, files: &[(&str, Vec<u8>, Serve)]) -> Value {
            use sha2::Digest;
            let mut list = vec![];
            let mut size = 0;
            for (name, body, how) in files {
                let path = format!("/{id}/{name}");
                self.put(&path, body.clone(), *how);
                size += body.len();
                let sha: String = sha2::Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
                list.push(json!({ "url": self.url(&path), "name": name, "sha256": sha }));
            }
            self.put(&format!("/{id}.json"), json!({ "version": version, "size": size, "files": list }).to_string(), Serve::Fast);
            json!({ "id": id, "title": title, "purpose": format!("{title} for the test"), "without": format!("Without it: no {title}."), "check": self.url(&format!("/{id}.json")) })
        }
    }

    /// Write the feed file `SIFTSHOT_TEST_COMPONENTS` names.
    pub fn write_feed(path: &Path, rows: &[Value]) {
        std::fs::write(path, Value::Array(rows.to_vec()).to_string()).unwrap();
    }

    impl Drop for Site {
        fn drop(&mut self) {
            self.shared.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(("127.0.0.1", self.port)); // wake the accept loop
        }
    }

    fn serve(c: TcpStream, sh: &Shared) {
        sh.open.fetch_add(1, Ordering::SeqCst);
        let _ = (|| -> std::io::Result<()> {
            let mut r = BufReader::new(c.try_clone()?);
            let mut line = String::new();
            r.read_line(&mut line)?;
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h)? == 0 || h == "\r\n" {
                    break;
                }
            }
            *sh.hits.lock().unwrap().entry(path.clone()).or_default() += 1;
            let mut w = c;
            let Some((body, how)) = sh.routes.lock().unwrap().get(&path).cloned() else {
                return w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            };
            write!(w, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
            match how {
                Serve::Fast => w.write_all(&body)?,
                Serve::Slow { chunk, every } => {
                    for part in body.chunks(chunk.max(1)) {
                        if sh.stop.load(Ordering::SeqCst) {
                            return Ok(());
                        }
                        w.write_all(part)?;
                        w.flush()?;
                        std::thread::sleep(every);
                    }
                }
                Serve::Stall { after } => {
                    w.write_all(&body[..after.min(body.len())])?;
                    w.flush()?;
                    // Hold the connection open, sending nothing, until the site stops.
                    while !sh.stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
            w.flush()
        })();
        sh.open.fetch_sub(1, Ordering::SeqCst);
    }
}
