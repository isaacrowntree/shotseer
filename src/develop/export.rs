//! Export: an edited photo as a JPEG at a chosen size and quality, named and with the metadata the
//! user chose, optionally sharpened for screens and watermarked with a picture or a line of text, with
//! the colour profile of its pixels' space embedded (`icc`). One render path for
//! the Export sheet, the CLI and Publish's rendered JPEGs ([`super::render_sized`]).

use super::{Edit, render_sized, render_sized_hdr};
use anyhow::{Context, Result};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How big the exported JPEG is. Always of the **cropped** photo, never enlarged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Size {
    /// Every pixel the crop has.
    Full,
    /// The long edge at most `px`.
    LongEdge { px: u32 },
    /// Inside a `w`×`h` box (Instagram's 1080×1350 portrait).
    Fit { w: u32, h: u32 },
}

impl Size {
    /// The longest edge this size can produce (None: no limit).
    pub fn long_edge(&self) -> Option<u32> {
        match *self {
            Size::Full => None,
            Size::LongEdge { px } => Some(px.max(1)),
            Size::Fit { w, h } => Some(w.max(h).max(1)),
        }
    }

    /// The output size for a `w`×`h` render: scaled down to fit, never up.
    pub fn fit(&self, w: u32, h: u32) -> (u32, u32) {
        let (fw, fh) = (w.max(1) as f64, h.max(1) as f64);
        let s = match *self {
            Size::Full => 1.0,
            Size::LongEdge { px } => px.max(1) as f64 / fw.max(fh),
            Size::Fit { w: bw, h: bh } => (bw.max(1) as f64 / fw).min(bh.max(1) as f64 / fh),
        };
        if s >= 1.0 { (w, h) } else { (((fw * s).round() as u32).max(1), ((fh * s).round() as u32).max(1)) }
    }
}

/// What happens when a file of that name is already in the folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Clash {
    /// Write `name_1.jpg` beside it.
    #[default]
    KeepBoth,
    Replace,
    /// Leave the existing file; this photo isn't exported again.
    Skip,
}

/// How exported files are named.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Naming {
    /// The photo's own name (`DSC09811.jpg`).
    #[default]
    Original,
    /// The photo's name and a suffix (`DSC09811-web.jpg`).
    Suffix { text: String },
    /// A name and a number in export order (`Fiesta del Sol-001.jpg`), counting from `start`.
    Sequence { name: String, start: u32 },
}

/// Which metadata goes into the file. The shot time always does: it links an export to its original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Include {
    /// Camera, lens and exposure settings.
    pub camera: bool,
    /// Title, caption, creator and copyright (the photo's IPTC in Siftshot).
    pub caption: bool,
    pub keywords: bool,
    /// The IPTC place (sublocation, city, state, country). Siftshot never writes GPS into exports.
    pub location: bool,
}

impl Default for Include {
    fn default() -> Include {
        Include { camera: true, caption: true, keywords: true, location: false }
    }
}

/// Where a watermark sits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
    Centre,
}

impl Corner {
    pub const ALL: [Corner; 5] = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight, Corner::Centre];
    /// Its name on the command line ("bottom-left"; "bottom_left" and "center" are taken too).
    pub fn id(self) -> &'static str {
        match self {
            Corner::TopLeft => "top-left",
            Corner::TopRight => "top-right",
            Corner::BottomLeft => "bottom-left",
            Corner::BottomRight => "bottom-right",
            Corner::Centre => "centre",
        }
    }
    pub fn parse(s: &str) -> Option<Corner> {
        let s = s.trim().to_ascii_lowercase().replace('_', "-");
        let s = if s == "center" { "centre".to_string() } else { s };
        Corner::ALL.into_iter().find(|c| c.id() == s)
    }
}

/// A watermark laid over each export: a picture (a PNG or SVG logo with transparency, or a JPEG) or,
/// when `text` is set, a line of text in the bundled font (`watermark`). Both take the same options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Watermark {
    /// The picture's path (a picture watermark; unused when `text` is set).
    #[serde(default)]
    pub image: String,
    /// The text to write ("© Ana Silva 2026"; `\n` starts another line). Set: a text watermark.
    #[serde(default)]
    pub text: Option<String>,
    pub corner: Corner,
    /// Its width as a share of the export's width (0.02…0.6).
    pub size: f32,
    /// 0…1.
    pub opacity: f32,
    /// A soft dark shadow under it, so it reads on light and dark parts alike.
    #[serde(default)]
    pub shadow: bool,
}

/// Everything about one export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Options {
    pub size: Size,
    /// JPEG quality, 30…100.
    pub quality: u8,
    /// A light unsharp mask after resizing, for screens (CPU only: it's an export step, not a develop tool).
    pub sharpen: bool,
    pub include: Include,
    /// Laid in order (several can share a photo: a studio logo bottom left, an event's bottom right).
    pub watermarks: Vec<Watermark>,
    pub naming: Naming,
    pub clash: Clash,
    /// HDR (ADR 0029): a photo developed from its raw is written with a gain map (`gainmap`), so HDR
    /// screens show its highlights above white; other photos, and SDR viewers, get the SDR picture.
    pub hdr: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            size: Size::Full,
            quality: 92,
            sharpen: false,
            include: Include::default(),
            watermarks: vec![],
            naming: Naming::Original,
            clash: Clash::KeepBoth,
            hdr: false,
        }
    }
}

impl Options {
    /// A plain render (Publish): this size and quality, the camera's info and the shot time only.
    pub fn render(size: Size, quality: u8) -> Options {
        Options { size, quality, include: Include { camera: true, caption: false, keywords: false, location: false }, ..Options::default() }
    }
}

/// A named export preset: a real job, its size and quality. The sheet's list is generated from this
/// (`EXPORT_PRESETS` in bindings.ts).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub size: Size,
    pub quality: u8,
    pub sharpen: bool,
    pub location: bool,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "sharing",
        label: "Sharing",
        note: "Email and messages: small files, place left out",
        size: Size::LongEdge { px: 2048 },
        quality: 80,
        sharpen: true,
        location: false,
    },
    Preset {
        id: "instagram",
        label: "Instagram",
        note: "Fits 1080 × 1350 (4:5 portrait)",
        size: Size::Fit { w: 1080, h: 1350 },
        quality: 85,
        sharpen: true,
        location: false,
    },
    Preset {
        id: "web",
        label: "Web",
        note: "Websites and galleries",
        size: Size::LongEdge { px: 2560 },
        quality: 85,
        sharpen: true,
        location: true,
    },
    Preset {
        id: "full",
        label: "Full size",
        note: "Every pixel, for keeping",
        size: Size::Full,
        quality: 92,
        sharpen: false,
        location: true,
    },
    Preset {
        id: "print",
        label: "Print",
        note: "Every pixel, best quality",
        size: Size::Full,
        quality: 95,
        sharpen: false,
        location: true,
    },
];

/// What one export did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Written(PathBuf),
    /// A file of that name was there and `Clash::Skip` kept it.
    Skipped(PathBuf),
}

/// A file name without characters Windows or macOS refuse (or that would make a folder).
fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).collect();
    let t = t.trim().trim_matches('.').trim();
    if t.is_empty() { "photo".into() } else { t.chars().take(180).collect() }
}

/// The file name (no extension) for the `index`th photo of an export.
pub fn stem_for(naming: &Naming, photo: &Path, index: usize) -> String {
    let own = photo.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    safe_name(&match naming {
        Naming::Original => own,
        Naming::Suffix { text } if text.trim().is_empty() => own,
        Naming::Suffix { text } => format!("{own}-{}", text.trim()),
        Naming::Sequence { name, start } => {
            let n = *start as usize + index;
            format!("{}-{n:03}", if name.trim().is_empty() { "Photo" } else { name.trim() })
        }
    })
}

/// Export one photo (the `index`th of the batch, for sequence names) into `dest_dir`.
pub fn export(photo: &Path, edit: &Edit, dest_dir: &Path, opts: &Options, index: usize) -> Result<Outcome> {
    std::fs::create_dir_all(dest_dir).with_context(|| format!("creating {}", dest_dir.display()))?;
    let stem = stem_for(&opts.naming, photo, index);
    let mut out = dest_dir.join(format!("{stem}.jpg"));
    if out.exists() {
        match opts.clash {
            Clash::Skip => return Ok(Outcome::Skipped(out)),
            Clash::Replace => {}
            Clash::KeepBoth => {
                let mut n = 1;
                while out.exists() {
                    out = dest_dir.join(format!("{stem}_{n}.jpg"));
                    n += 1;
                }
            }
        }
    }
    let buf = encode(photo, edit, opts)?;
    // An exported JPEG, not library state: a temporary name then a rename, so Replace never leaves
    // half a file where the old one was.
    let part = dest_dir.join(format!(".{stem}.jpg.part"));
    std::fs::write(&part, &buf).with_context(|| format!("writing {}", part.display()))?;
    std::fs::rename(&part, &out).with_context(|| format!("writing {}", out.display()))?; // an export, not library state
    Ok(Outcome::Written(out))
}

/// The file an export writes for `photo`: rendered, sharpened, watermarked, encoded with its metadata
/// and, with [`Options::hdr`] and a raw develop, its gain map (`gainmap`).
pub fn encode(photo: &Path, edit: &Edit, opts: &Options) -> Result<Vec<u8>> {
    let (mut img, mut gains) = if opts.hdr {
        let r = render_sized_hdr(photo, edit, &opts.size).context("could not read the photo")?;
        (r.image, r.gain)
    } else {
        (render_sized(photo, edit, &opts.size).context("could not read the photo")?, None)
    };
    if opts.sharpen {
        img = image::imageops::unsharpen(&img, 0.7, 2);
    }
    let before = (gains.is_some() && !opts.watermarks.is_empty()).then(|| img.clone());
    for w in &opts.watermarks {
        watermark::apply(&mut img, w)?;
    }
    // What's drawn over the photo stays SDR: no gain where a watermark changed a pixel.
    if let (Some(g), Some(before)) = (gains.as_mut(), &before) {
        for ((g, a), b) in g.iter_mut().zip(img.pixels()).zip(before.pixels()) {
            if a != b {
                *g = 1.0;
            }
        }
    }
    let quality = opts.quality.clamp(30, 100);
    let gain = gains.and_then(|g| gainmap::gain_image(&img, &g, quality));
    let mut buf = encode_jpeg(&img, quality, icc::of_source(photo)).context("encoding the JPEG")?;
    exif(photo, opts.include).write_to_vec(&mut buf, little_exif::filetype::FileExtension::JPEG).context("writing metadata")?;
    let own = xmp_packet(photo, opts.include);
    let xmp = match &gain {
        Some((g, _)) => Some(gainmap::primary_xmp(own.as_deref(), g.len())),
        None => own,
    };
    if let Some(x) = xmp {
        insert_xmp(&mut buf, &x);
    }
    match gain {
        Some((g, _)) => gainmap::assemble(buf, &g).context("adding the HDR gain map"),
        None => Ok(buf),
    }
}

/// "Save frame" (J5-18): the clip's frame at `at` seconds as a JPEG beside the clip
/// (`<clip>_frame_<m>m<ss.fff>s.jpg`, never over another file), with the clip's metadata: its shot
/// time moved on by `at`, the camera, and the library's caption, creator, copyright and keywords
/// for the clip, as an export carries them. Returns the file written.
pub fn save_frame(clip: &Path, at: f64) -> Result<PathBuf> {
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    let img = crate::video::frame_at(clip, at)
        .context("couldn't read that frame (video support may need installing: Settings › Updates & components)")?;
    let dir = clip.parent().context("the clip has no folder")?;
    let stem = clip.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "clip".into());
    let base = format!("{stem}_frame_{}m{:06.3}s", (at / 60.0).floor() as u64, at % 60.0).replace('.', "-");
    let mut out = dir.join(format!("{base}.jpg"));
    let mut n = 2;
    while out.exists() {
        out = dir.join(format!("{base}_{n}.jpg"));
        n += 1;
    }
    let inc = Include { location: true, ..Include::default() };
    let mut md = exif(clip, inc);
    // A Sony clip names its camera in its XML (`<Device manufacturer="Sony" modelName="ILCE-7M4" …/>`).
    if let Some(xml) = crate::media::sidecar_for(clip).and_then(|x| std::fs::read_to_string(x).ok()) {
        let attr = |name: &str| {
            let i = xml.find("<Device ")?;
            let tag = &xml[i..i + xml[i..].find('>')?];
            let j = tag.find(&format!("{name}=\""))? + name.len() + 2;
            Some(tag[j..j + tag[j..].find('"')?].to_string()).filter(|v| !v.trim().is_empty())
        };
        if let Some(v) = attr("manufacturer") {
            md.set_tag(little_exif::exif_tag::ExifTag::Make(v));
        }
        if let Some(v) = attr("modelName") {
            md.set_tag(little_exif::exif_tag::ExifTag::Model(v));
        }
    }
    // The clip's own start (Sony XML, DJI name, the MP4's time), moved on to the frame.
    if let Some(t) = crate::media::Item::from_path(clip).filter(|i| i.taken_exact).map(|i| i.taken) {
        let t = t + chrono::Duration::milliseconds((at * 1000.0).round() as i64);
        md.set_tag(little_exif::exif_tag::ExifTag::DateTimeOriginal(t.format("%Y:%m:%d %H:%M:%S").to_string()));
        md.set_tag(little_exif::exif_tag::ExifTag::SubSecTimeOriginal(format!("{:03}", t.and_utc().timestamp_subsec_millis())));
    }
    let mut buf = encode_jpeg(&img, 92, icc::Space::Srgb).context("encoding the JPEG")?;
    md.write_to_vec(&mut buf, little_exif::filetype::FileExtension::JPEG).context("writing metadata")?;
    if let Some(x) = xmp_packet(clip, inc) {
        insert_xmp(&mut buf, &x);
    }
    // A new photo in the library: written whole under a temporary name, then renamed (never half a file).
    let part = dir.join(format!(".{base}.jpg.part"));
    std::fs::write(&part, &buf).with_context(|| format!("writing {}", part.display()))?;
    std::fs::rename(&part, &out).with_context(|| format!("writing {}", out.display()))?;
    Ok(out)
}

/// The export's JPEG, with the colour profile of the space its pixels are in (`icc`).
fn encode_jpeg(img: &RgbImage, quality: u8, space: icc::Space) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(img.as_raw().len() / 8);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    enc.add_icc_profile(space.profile()).ok()?;
    enc.encode(img.as_raw(), u16::try_from(img.width()).ok()?, u16::try_from(img.height()).ok()?, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(out)
}

/// The pixel size an export of `photo` with `edit` at `size` will have, without rendering it (None
/// when the photo's size can't be read cheaply). Also tells whether it comes from a RAW's built-in
/// preview (whose size is what the camera embedded).
pub fn planned_size(photo: &Path, edit: &Edit, size: &Size) -> Option<(u32, u32)> {
    let (w, h) = source_size(&super::pixels_of(photo))?;
    let g = edit.sanitize();
    let (w, h) = if g.quarter % 2 == 1 { (h, w) } else { (w, h) };
    let [_, _, cw, ch] = g.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (ow, oh) = (((w as f32 * cw).round() as u32).max(1), ((h as f32 * ch).round() as u32).max(1));
    Some(size.fit(ow, oh))
}

/// The upright size of what develop renders for a photo: a JPEG's own size, a RAW's largest built-in
/// preview (a DNG without one is developed from its raw data: unknown here).
pub fn source_size(photo: &Path) -> Option<(u32, u32)> {
    use crate::media::{Kind, classify};
    let o = crate::media::read_meta(photo).map(|m| m.orientation).unwrap_or(1);
    let (w, h) = match classify(photo)? {
        Kind::Raw => match crate::preview::embedded(photo, super::FULL)? {
            crate::preview::Preview::Jpeg(b) => crate::preview::jpeg_size(&b)?,
            crate::preview::Preview::Rgb { width, height, .. } => (width, height),
            crate::preview::Preview::Jxl(_) => return None,
        },
        _ => image::image_dimensions(photo).ok()?,
    };
    Some(if (5..=8).contains(&o) { (h, w) } else { (w, h) })
}

/// The library's view of a photo: its stores are keyed by the shot (a RAW+JPEG pair's RAW).
fn stored(photo: &Path) -> (Option<crate::library::Iptc>, Vec<String>) {
    let Some(root) = crate::library::root_of(photo) else { return (None, vec![]) };
    let key = super::edit_key(photo);
    let rels: Vec<String> =
        [key.as_path(), photo].iter().filter_map(|p| crate::relpath::RelPath::from_abs(&root, p).map(String::from)).collect();
    let iptc = crate::library::load_iptc(&root);
    let kw = crate::library::load_keywords(&root);
    (rels.iter().find_map(|r| iptc.get(r).cloned()), rels.iter().find_map(|r| kw.get(r).cloned()).unwrap_or_default())
}

/// The EXIF block: shot time always, camera details when included, creator/copyright/caption from
/// the photo's IPTC when included.
fn exif(photo: &Path, inc: Include) -> little_exif::metadata::Metadata {
    use little_exif::exif_tag::ExifTag;
    use little_exif::rational::uR64;
    let mut md = little_exif::metadata::Metadata::new();
    let r = |v: f64| uR64 { nominator: (v * 10000.0).round() as u32, denominator: 10000 };
    if let Some(m) = crate::media::read_meta(photo) {
        if let Some(t) = m.taken {
            md.set_tag(ExifTag::DateTimeOriginal(t.format("%Y:%m:%d %H:%M:%S").to_string()));
        }
        if inc.camera {
            if let Some(v) = m.make {
                md.set_tag(ExifTag::Make(v));
            }
            if let Some(v) = m.model {
                md.set_tag(ExifTag::Model(v));
            }
            if let Some(v) = m.lens {
                md.set_tag(ExifTag::LensModel(v));
            }
            if let Some(v) = m.iso {
                md.set_tag(ExifTag::ISO(vec![v.min(u16::MAX as u32) as u16]));
            }
            if let Some(v) = m.aperture {
                md.set_tag(ExifTag::FNumber(vec![r(v)]));
            }
            if let Some(v) = m.shutter {
                md.set_tag(ExifTag::ExposureTime(vec![r(v)]));
            }
            if let Some(v) = m.focal {
                md.set_tag(ExifTag::FocalLength(vec![r(v)]));
            }
        }
    }
    if inc.caption
        && let (Some(i), _) = stored(photo)
    {
        let set = |v: &Option<String>| v.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(v) = set(&i.creator) {
            md.set_tag(ExifTag::Artist(v));
        }
        if let Some(v) = set(&i.copyright) {
            md.set_tag(ExifTag::Copyright(v));
        }
        if let Some(v) = set(&i.caption).or_else(|| set(&i.title)) {
            md.set_tag(ExifTag::ImageDescription(v));
        }
    }
    md.set_tag(ExifTag::Software("siftshot".into()));
    md
}

fn esc(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            c => c.to_string(),
        })
        .collect()
}

/// The XMP packet for what EXIF can't carry well: keywords (`dc:subject` leaves and
/// `lr:hierarchicalSubject` paths), title, caption, creator, rights and the IPTC place (an HDR export
/// adds the gain map's directory to it: `gainmap::primary_xmp`). None when there's nothing to say.
fn xmp_packet(photo: &Path, inc: Include) -> Option<String> {
    let own = if inc.caption || inc.keywords || inc.location { own_description(photo, inc) } else { None }?;
    Some(format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{own}</rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    ))
}

/// The library's own metadata for [`xmp_packet`], as one `rdf:Description` (None: nothing to say).
fn own_description(photo: &Path, inc: Include) -> Option<String> {
    let (iptc, keywords) = stored(photo);
    let i = iptc.unwrap_or_default();
    let val = |v: &Option<String>| v.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let alt = |tag: &str, v: &str| format!("<{tag}><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></{tag}>", esc(v));
    let mut props = vec![];
    let mut attrs = vec![];
    if inc.caption {
        if let Some(v) = val(&i.title) {
            props.push(alt("dc:title", &v));
        }
        if let Some(v) = val(&i.caption) {
            props.push(alt("dc:description", &v));
        }
        if let Some(v) = val(&i.copyright) {
            props.push(alt("dc:rights", &v));
        }
        if let Some(v) = val(&i.creator) {
            props.push(format!("<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>", esc(&v)));
        }
        if let Some(v) = val(&i.headline) {
            attrs.push(format!("photoshop:Headline=\"{}\"", esc(&v)));
        }
    }
    if inc.keywords && !keywords.is_empty() {
        let mut seen = std::collections::HashSet::new();
        let leaves: Vec<&str> = keywords
            .iter()
            .filter_map(|k| k.rsplit('|').next().map(str::trim))
            .filter(|k| !k.is_empty() && seen.insert(k.to_lowercase()))
            .collect();
        let li = |v: &[&str]| v.iter().map(|k| format!("<rdf:li>{}</rdf:li>", esc(k))).collect::<String>();
        props.push(format!("<dc:subject><rdf:Bag>{}</rdf:Bag></dc:subject>", li(&leaves)));
        if keywords.iter().any(|k| k.contains('|')) {
            let paths: Vec<&str> = keywords.iter().map(String::as_str).collect();
            props.push(format!("<lr:hierarchicalSubject><rdf:Bag>{}</rdf:Bag></lr:hierarchicalSubject>", li(&paths)));
        }
    }
    if inc.location {
        for (k, v) in [
            ("Iptc4xmpCore:Location", &i.location),
            ("photoshop:City", &i.city),
            ("photoshop:State", &i.state),
            ("photoshop:Country", &i.country),
            ("Iptc4xmpCore:CountryCode", &i.country_code),
        ] {
            if let Some(v) = val(v) {
                attrs.push(format!("{k}=\"{}\"", esc(&v)));
            }
        }
    }
    if props.is_empty() && attrs.is_empty() {
        return None;
    }
    Some(format!(
        "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\" \
xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\" xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\" {}>{}</rdf:Description>",
        attrs.join(" "),
        props.join("")
    ))
}

/// Put an XMP packet in its APP1 segment after the JPEG's leading APP segments (EXIF first). A packet
/// too big for one segment is left out (keywords and captions are far below 64 KB).
fn insert_xmp(buf: &mut Vec<u8>, xmp: &str) {
    const NS: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let len = 2 + NS.len() + xmp.len();
    if len > 0xFFFF || buf.len() < 4 || buf[0..2] != [0xFF, 0xD8] {
        return;
    }
    let mut at = 2;
    while at + 4 <= buf.len() && buf[at] == 0xFF && (0xE0..=0xEF).contains(&buf[at + 1]) {
        at += 2 + u16::from_be_bytes([buf[at + 2], buf[at + 3]]) as usize;
    }
    let at = at.min(buf.len());
    let mut seg = Vec::with_capacity(len + 2);
    seg.extend([0xFF, 0xE1]);
    seg.extend((len as u16).to_be_bytes());
    seg.extend(NS);
    seg.extend(xmp.as_bytes());
    buf.splice(at..at, seg);
}

pub mod gainmap;
pub mod icc;
pub mod watermark;

#[cfg(test)]
mod tests;
