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

/// Camera metadata for [`tiff_with`]: what bursts, brackets and multi-camera timelines are read from.
#[derive(Debug, Clone, Default)]
pub struct Exif {
    /// "YYYY:MM:DD HH:MM:SS"
    pub taken: String,
    /// SubSecTimeOriginal ("123" = 123 ms).
    pub subsec: Option<String>,
    /// ExposureBiasValue in EV (a bracket steps it).
    pub ev: Option<f64>,
    /// Camera model (make is "SONY"); default "ILCE-7M5".
    pub model: Option<String>,
    /// BodySerialNumber.
    pub serial: Option<String>,
    /// Where it was taken: [latitude, longitude] (an EXIF GPS block).
    pub gps: Option<[f64; 2]>,
}

impl Exif {
    pub fn at(taken: &str) -> Exif {
        Exif { taken: taken.into(), ..Default::default() }
    }
    pub fn ms(mut self, ms: u32) -> Exif {
        self.subsec = Some(format!("{ms:03}"));
        self
    }
    pub fn ev(mut self, ev: f64) -> Exif {
        self.ev = Some(ev);
        self
    }
    pub fn gps(mut self, lat: f64, lon: f64) -> Exif {
        self.gps = Some([lat, lon]);
        self
    }
    pub fn body(mut self, model: &str, serial: &str) -> Exif {
        self.model = Some(model.into());
        self.serial = Some(serial.into());
        self
    }
}

/// Like [`raw_bytes`] with any of [`Exif`]'s tags: a little-endian TIFF laid out by entry list.
pub fn tiff_with(exif: &Exif, preview: Option<&[u8]>, payload: &[u8]) -> Vec<u8> {
    enum V {
        Ascii(Vec<u8>),
        Short(u16),
        Long(u32),
        SRational(i32, i32),
        Rationals(Vec<(u32, u32)>),
    }
    let ascii = |s: &str| {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        V::Ascii(b)
    };
    let model = exif.model.clone().unwrap_or_else(|| "ILCE-7M5".into());
    let mut ifd0: Vec<(u16, V)> = vec![(0x010F, ascii("SONY")), (0x0110, ascii(&model)), (0x0112, V::Short(1))];
    let has_preview = preview.is_some();
    if let Some(p) = preview {
        ifd0.push((0x0201, V::Long(0))); // patched below
        ifd0.push((0x0202, V::Long(p.len() as u32)));
    }
    ifd0.push((0x8769, V::Long(0))); // patched below
    let mut ex: Vec<(u16, V)> = vec![(0x9003, ascii(&exif.taken))];
    if let Some(ev) = exif.ev {
        ex.push((0x9204, V::SRational((ev * 100.0).round() as i32, 100)));
    }
    if let Some(ss) = &exif.subsec {
        ex.push((0x9291, ascii(ss)));
    }
    if let Some(sn) = &exif.serial {
        ex.push((0xA431, ascii(sn)));
    }
    // GPS as degrees, minutes and seconds (1/1000 s), with N/S and E/W.
    let mut gps: Vec<(u16, V)> = vec![];
    if let Some([lat, lon]) = exif.gps {
        ifd0.push((0x8825, V::Long(0))); // patched below
        let dms = |v: f64| {
            let v = v.abs();
            let (d, m) = (v.trunc(), (v.fract() * 60.0).trunc());
            let s = ((v * 3600.0) - d * 3600.0 - m * 60.0) * 1000.0;
            V::Rationals(vec![(d as u32, 1), (m as u32, 1), (s.round() as u32, 1000)])
        };
        gps = vec![
            (0x0001, ascii(if lat < 0.0 { "S" } else { "N" })),
            (0x0002, dms(lat)),
            (0x0003, ascii(if lon < 0.0 { "W" } else { "E" })),
            (0x0004, dms(lon)),
        ];
    }
    let ifd_len = |n: usize| 2 + 12 * n + 4;
    let ifd0_off = 8usize;
    let ex_off = ifd0_off + ifd_len(ifd0.len());
    let gps_off = ex_off + ifd_len(ex.len());
    let mut data_off = gps_off + if gps.is_empty() { 0 } else { ifd_len(gps.len()) };
    let mut data: Vec<u8> = vec![];
    let write_ifd =
        |entries: &[(u16, V)], out: &mut Vec<u8>, data: &mut Vec<u8>, data_off: &mut usize, patch: &dyn Fn(u16) -> Option<u32>| {
            out.extend((entries.len() as u16).to_le_bytes());
            for (tag, v) in entries {
                out.extend(tag.to_le_bytes());
                let (ty, count, val): (u16, u32, [u8; 4]) = match v {
                    V::Short(x) => (3, 1, [x.to_le_bytes()[0], x.to_le_bytes()[1], 0, 0]),
                    V::Long(x) => (4, 1, patch(*tag).unwrap_or(*x).to_le_bytes()),
                    V::Ascii(b) if b.len() <= 4 => {
                        let mut v = [0u8; 4];
                        v[..b.len()].copy_from_slice(b);
                        (2, b.len() as u32, v)
                    }
                    V::Ascii(b) => {
                        let at = (*data_off + data.len()) as u32;
                        data.extend(b);
                        (2, b.len() as u32, at.to_le_bytes())
                    }
                    V::SRational(n, d) => {
                        let at = (*data_off + data.len()) as u32;
                        data.extend(n.to_le_bytes());
                        data.extend(d.to_le_bytes());
                        (10, 1, at.to_le_bytes())
                    }
                    V::Rationals(v) => {
                        let at = (*data_off + data.len()) as u32;
                        for (n, d) in v {
                            data.extend(n.to_le_bytes());
                            data.extend(d.to_le_bytes());
                        }
                        (5, v.len() as u32, at.to_le_bytes())
                    }
                };
                out.extend(ty.to_le_bytes());
                out.extend(count.to_le_bytes());
                out.extend(val);
            }
            out.extend(0u32.to_le_bytes());
        };
    // Lay out the data area first to know where the preview goes.
    let mut probe = vec![];
    let mut probe_data = vec![];
    let mut probe_off = data_off;
    write_ifd(&ifd0, &mut probe, &mut probe_data, &mut probe_off, &|_| None);
    write_ifd(&ex, &mut probe, &mut probe_data, &mut probe_off, &|_| None);
    if !gps.is_empty() {
        write_ifd(&gps, &mut probe, &mut probe_data, &mut probe_off, &|_| None);
    }
    let preview_off = (data_off + probe_data.len()) as u32;
    let mut b: Vec<u8> = b"II*\0".to_vec();
    b.extend((ifd0_off as u32).to_le_bytes());
    let patch = move |tag: u16| match tag {
        0x8769 => Some(ex_off as u32),
        0x8825 => Some(gps_off as u32),
        0x0201 if has_preview => Some(preview_off),
        _ => None,
    };
    write_ifd(&ifd0, &mut b, &mut data, &mut data_off, &patch);
    write_ifd(&ex, &mut b, &mut data, &mut data_off, &patch);
    if !gps.is_empty() {
        write_ifd(&gps, &mut b, &mut data, &mut data_off, &patch);
    }
    b.extend(data);
    if let Some(p) = preview {
        b.extend(p);
    }
    b.extend(payload);
    b
}

/// A JPEG with [`tiff_with`]'s EXIF.
pub fn jpeg_with(jpeg: &[u8], exif: &Exif) -> Vec<u8> {
    let tiff = tiff_with(exif, None, &[]);
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE1];
    b.extend(((tiff.len() + 8) as u16).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(tiff);
    b.extend(&jpeg[2..]);
    b
}

/// A photo pair (`<name>.ARW` with an embedded preview + `<name>.JPG`) of `img` in `dir`, with `exif`.
pub fn photo_in(dir: &Path, name: &str, img: &RgbImage, exif: &Exif) {
    fs::create_dir_all(dir).unwrap();
    let jpg = jpeg_with(&crate::preview::encode_jpeg(img, 90).expect("encode"), exif);
    fs::write(dir.join(format!("{name}.ARW")), tiff_with(exif, Some(&jpg), b"sensor")).unwrap();
    fs::write(dir.join(format!("{name}.JPG")), &jpg).unwrap();
}

/// The same picture a little later in a burst: shifted by `dx` pixels and, with `blur` > 0, out of focus
/// (a burst's frames look alike; a missed one is soft).
pub fn burst_frame(seed: u64, w: u32, h: u32, dx: u32, blur: f32) -> RgbImage {
    let base = picture(seed, w + dx, h);
    let img = image::imageops::crop_imm(&base, dx, 0, w, h).to_image();
    if blur > 0.0 { image::imageops::blur(&img, blur) } else { img }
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

/// ffmpeg's video codec arguments for a card's clip: H.264 4:2:0, or 10-bit 4:2:2 HEVC like a Sony A7 V.
fn clip_codec(sony_422: bool) -> &'static [&'static str] {
    if sony_422 {
        &["-c:v", "libx265", "-pix_fmt", "yuv422p10le", "-x265-params", "log-level=error"]
    } else {
        &["-c:v", "libx264", "-pix_fmt", "yuv420p"]
    }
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

    /// Like [`Card::photo`], taken at `gps` ([latitude, longitude]): both files carry an EXIF GPS block.
    pub fn photo_at(&self, name: &str, taken: &str, seed: u64, (w, h): (u32, u32), raw_mb: usize, gps: [f64; 2]) -> &Self {
        let exif = Exif::at(taken).gps(gps[0], gps[1]);
        let jpg = jpeg_with(&crate::preview::encode_jpeg(&picture(seed, w, h), 90).expect("encode"), &exif);
        let sensor: Vec<u8> = (0..raw_mb << 20).map(|i| (i as u64 ^ seed).wrapping_mul(2654435761) as u8).collect();
        fs::write(self.dcim().join(format!("{name}.ARW")), tiff_with(&exif, Some(&jpg), &sensor)).unwrap();
        fs::write(self.dcim().join(format!("{name}.JPG")), &jpg).unwrap();
        self
    }

    /// Like [`Card::photo_at`] with a given picture (a real photograph) and [`Exif`]: RAW (with `img` as its
    /// embedded preview and `raw_mb` of sensor-ish data seeded by `seed`) + its JPEG twin.
    pub fn photo_of(&self, name: &str, img: &RgbImage, exif: &Exif, seed: u64, raw_mb: usize) -> &Self {
        let jpg = jpeg_with(&crate::preview::encode_jpeg(img, 90).expect("encode"), exif);
        let sensor: Vec<u8> = (0..raw_mb << 20).map(|i| (i as u64 ^ seed).wrapping_mul(2654435761) as u8).collect();
        fs::write(self.dcim().join(format!("{name}.ARW")), tiff_with(exif, Some(&jpg), &sensor)).unwrap();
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
        self.video_with(name, created, seed, sony_422, "")
    }

    /// Like [`Card::video`], all red from `secs` on (clip search, G-X5: a moment to find by look).
    pub fn video_red_after(&self, name: &str, created: &str, seed: u64, secs: u32) -> &Self {
        self.video_with(name, created, seed, false, &format!(",drawbox=enable='gte(t,{secs})':x=0:y=0:w=iw:h=ih:color=red:t=fill"))
    }

    fn video_with(&self, name: &str, created: &str, seed: u64, sony_422: bool, filter: &str) -> &Self {
        let tmp = std::env::temp_dir().join(format!("siftshot-testkit-{}-{name}.mp4", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=1280x720:rate=25:duration=6,hue=h={}{filter}", seed % 360))
            .args(["-f", "lavfi", "-i", &format!("sine=frequency={}:duration=6", 220 + seed % 600)])
            .args(clip_codec(sony_422))
            .args(["-c:a", "aac", "-shortest", "-movflags", "+faststart"])
            .arg(&tmp)
            .status()
            .is_ok_and(|s| s.success());
        let mp4 = if made { fs::read(&tmp).unwrap() } else { format!("mp4-{seed}").repeat(100).into_bytes() };
        let _ = fs::remove_file(&tmp);
        let thumb = with_exif(&crate::preview::encode_jpeg(&picture(seed, 320, 180), 85).expect("encode"), "2026:10:30 10:00:00");
        self.clip_with(name, created, mp4, thumb)
    }

    /// A Sony clip made from real footage (the website's screenshots: an excerpt of a film): `secs` seconds of
    /// `source` from `from` seconds in, filled to 1280×720 at 25 fps (cropped to 16:9, its centre `centre_y` of
    /// the way down the frame), encoded as [`Card::video_as`] encodes, with the source's sound or silence.
    /// The THMBNL thumbnail is the clip's first frame. Needs ffmpeg: panics without it (no stand-in for real footage).
    #[allow(clippy::too_many_arguments, reason = "one call per clip in the fixture, each argument named there")]
    pub fn video_from(&self, name: &str, created: &str, source: &Path, from: f64, secs: f64, centre_y: f64, sony_422: bool) -> &Self {
        let tmp = std::env::temp_dir().join(format!("siftshot-testkit-{}-{name}.mp4", std::process::id()));
        let fill =
            format!("scale=1280:720:force_original_aspect_ratio=increase,crop=1280:720:(iw-1280)/2:(ih-720)*{centre_y:.3},setsar=1,fps=25");
        // The source's own sound when it has any, else silence (a camera always records some).
        let has_sound = std::process::Command::new("ffprobe")
            .args(["-v", "quiet", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0"])
            .arg(source)
            .output()
            .is_ok_and(|o| !o.stdout.trim_ascii().is_empty());
        // A cut-out excerpt ends mid-file ("File ended prematurely"): only fatal errors are worth printing.
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "fatal", "-y", "-i"])
            .arg(source)
            .args(["-f", "lavfi", "-i", "anullsrc=channel_layout=stereo:sample_rate=48000"])
            .args(["-ss", &format!("{from:.3}"), "-t", &format!("{secs:.3}"), "-map", "0:v:0"])
            .args(["-map", if has_sound { "0:a:0" } else { "1:a" }])
            .args(["-map_metadata", "-1", "-map_chapters", "-1", "-write_tmcd", "0", "-vf", &fill])
            .args(clip_codec(sony_422))
            .args(["-c:a", "aac", "-ac", "2", "-ar", "48000", "-shortest", "-movflags", "+faststart"])
            .arg(&tmp)
            .status()
            .is_ok_and(|s| s.success());
        assert!(made, "ffmpeg couldn't make {name} from {}", source.display());
        let mp4 = fs::read(&tmp).unwrap();
        let first = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&tmp)
            .args(["-frames:v", "1", "-s", "320x180", "-f", "image2pipe", "-c:v", "png", "-"])
            .output()
            .expect("ffmpeg");
        let _ = fs::remove_file(&tmp);
        let frame = image::load_from_memory(&first.stdout).unwrap_or_else(|e| panic!("{name}'s first frame: {e}")).to_rgb8();
        let thumb = with_exif(&crate::preview::encode_jpeg(&frame, 85).expect("encode"), "2026:10:30 10:00:00");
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

/// A tiny GeoNames dump for tests (cities, `admin1CodesASCII.txt`, `countryInfo.txt`): Sydney with
/// Bondi Beach (a part of it), Lisbon with its Baixa (and a smaller Lisbon in Maine), São Paulo,
/// Reykjavík and a town beside the dateline.
pub fn geonames() -> (String, String, String) {
    // (id, name, ASCII name, latitude, longitude, country, admin1, population) as GeoNames' 19 columns.
    type Row<'a> = (u32, &'a str, &'a str, f64, f64, &'a str, &'a str, u32);
    // Bondi Beach and Baixa are parts of towns (GeoNames' PPLX), the rest towns.
    let row = |(id, name, ascii, lat, lon, cc, admin1, pop): Row| {
        let code = if matches!(name, "Bondi Beach" | "Baixa") { "PPLX" } else { "PPL" };
        format!("{id}\t{name}\t{ascii}\t\t{lat}\t{lon}\tP\t{code}\t{cc}\t\t{admin1}\t\t\t\t{pop}\t\t10\tAustralia/Sydney\t2026-01-01")
    };
    let cities = [
        row((1, "Sydney", "Sydney", -33.86785, 151.20732, "AU", "02", 4_627_345)),
        row((2, "Bondi Beach", "Bondi Beach", -33.89106, 151.27793, "AU", "02", 11_656)),
        row((3, "Lisbon", "Lisbon", 38.71667, -9.13333, "PT", "14", 517_802)),
        row((4, "São Paulo", "Sao Paulo", -23.5475, -46.63611, "BR", "27", 10_021_295)),
        row((5, "Reykjavík", "Reykjavik", 64.13548, -21.89541, "IS", "39", 118_918)),
        row((6, "Dateline Town", "Dateline Town", -16.5, 179.95, "FJ", "01", 2_000)),
        row((7, "Lisbon", "Lisbon", 44.0, -70.1, "US", "ME", 9_000)),
        row((8, "Baixa", "Baixa", 38.71139, -9.13722, "PT", "14", 3_000)),
        "broken\trow".to_string(),
    ]
    .join("\n");
    let admin1 = "AU.02\tNew South Wales\tNew South Wales\t2155400\nPT.14\tLisbon\tLisbon\t2267056\nBR.27\tSão Paulo\tSao Paulo\t3448433\nIS.39\tCapital Region\tCapital Region\t3426182\nFJ.01\tCentral\tCentral\t2205218\nUS.ME\tMaine\tMaine\t4971068\n".to_string();
    let countries = "#ISO\tISO3\tISO-Numeric\tfips\tCountry\tCapital\n\
AU\tAUS\t036\tAS\tAustralia\tCanberra\n\
PT\tPRT\t620\tPO\tPortugal\tLisbon\n\
BR\tBRA\t076\tBR\tBrazil\tBrasilia\n\
IS\tISL\t352\tIC\tIceland\tReykjavik\n\
FJ\tFJI\t242\tFJ\tFiji\tSuva\n\
US\tUSA\t840\tUS\tUnited States\tWashington\n"
        .to_string();
    (cities, admin1, countries)
}
