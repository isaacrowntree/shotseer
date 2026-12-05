//! A photo made ready to publish: which file goes (the original, its JPEG twin, or a render with
//! its edit in a temporary folder), its idempotency key, and the metadata the user agreed to send,
//! read from Shotseer's own stores: shot time and offset (EXIF), keywords and captions (the
//! per-photo records), people's names and face boxes (People's store, else the cull's faces),
//! quality (Apple Vision's aesthetics score, where the face engine has it). Nothing here writes to
//! the library.

use super::{FaceBox, Faces, Metadata, Prepared, SendAs, Share};
use crate::library;
use crate::relpath::RelPath;
use anyhow::{Context as _, Result, anyhow};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Formats a destination shows as they are.
const AS_IS: &[(&str, &str)] = &[("jpg", "image/jpeg"), ("jpeg", "image/jpeg"), ("png", "image/png"), ("webp", "image/webp")];

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn mime_of(p: &Path) -> Option<&'static str> {
    let e = ext(p);
    AS_IS.iter().find(|(x, _)| *x == e).map(|(_, m)| *m)
}

/// The JPEG beside a RAW with the same name (a RAW+JPEG shot), if any.
pub fn jpeg_twin(p: &Path) -> Option<PathBuf> {
    if mime_of(p).is_some() {
        return None;
    }
    let stem = p.file_stem()?.to_string_lossy().to_string();
    let dir = p.parent()?;
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|q| q.file_stem().is_some_and(|s| s.to_string_lossy() == stem) && matches!(ext(q).as_str(), "jpg" | "jpeg"))
}

/// BLAKE3 of a file, streamed.
pub fn hash_file(p: &Path) -> Result<blake3::Hash> {
    let mut f = std::fs::File::open(p).with_context(|| format!("reading {}", p.display()))?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize())
}

/// The file that goes as it is (None: a render), the idempotency key [`Context::prepare`] gives
/// `photo` sent as `send` with `watermarks`, and the edit a render uses, without rendering:
/// `blake3:` of the file sent as it is, or of the photo + how it's rendered + its effective edit
/// (+ the watermarks). A new edit is a new key, which is how a re-edited photo is told apart
/// from the one already in a gallery (replacing, contract v1.2).
pub fn content_key(
    photo: &Path,
    send: SendAs,
    watermarks: &[crate::develop::export::Watermark],
) -> Result<(Option<PathBuf>, String, Option<crate::develop::Edit>)> {
    let as_is = match send {
        SendAs::Original => {
            if mime_of(photo).is_some() {
                Some(photo.to_path_buf())
            } else {
                jpeg_twin(photo)
            }
        }
        _ => None,
    };
    if let Some(f) = as_is {
        let h = hash_file(&f)?;
        return Ok((Some(f), format!("blake3:{}", h.to_hex()), None));
    }
    // A render: keyed by the photo, how it's rendered and its edit, so the same render is
    // recognised without rendering it again… but rendered anyway to send it.
    // The effective edit (Shotseer's, else Lightroom's read-back), as every render.
    let (edit, source, not_carried) = crate::develop::initial_edit(photo);
    if let Some(n) = crate::develop::approximate_note(source, &not_carried) {
        tracing::info!("{}: {n}", photo.display());
    }
    let mut h = blake3::Hasher::new();
    h.update(b"shotseer publish render v1\0");
    // What renders it: a change to the develop maths makes a new file to send (and replace).
    h.update(crate::develop::RENDER_VERSION.to_le_bytes().as_slice());
    h.update(hash_file(photo)?.as_bytes());
    h.update(send.id().as_bytes());
    h.update(&serde_json::to_vec(&edit)?);
    if !watermarks.is_empty() {
        // A picture's copy is named by its content, so its path stands for it.
        h.update(b"\0watermarks\0");
        h.update(&serde_json::to_vec(watermarks)?);
    }
    Ok((None, format!("blake3:{}", h.finalize().to_hex()), Some(edit)))
}

/// The name a photo goes as: its own for a file sent as it is, else the render's (the photo's
/// stem as `.jpg`, as the export names it).
pub fn sent_name(photo: &Path, as_is: Option<&Path>) -> String {
    match as_is {
        Some(f) => f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        None => format!("{}.jpg", photo.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
    }
}

/// Per library: its per-photo records and People's store, read once per job.
struct Lib {
    keywords: HashMap<String, Vec<String>>,
    iptc: HashMap<String, library::Iptc>,
    people: Option<crate::people::Store>,
}

/// What a job reads from the stores, loaded once (the cull cache can be large).
pub struct Context {
    libs: HashMap<PathBuf, Lib>,
    cull: Option<crate::cull::Cache>,
    cull_path: Option<PathBuf>,
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

impl Context {
    /// Reads the user's cull cache (faces, scores) when it's needed.
    pub fn new() -> Context {
        Context { libs: HashMap::new(), cull: None, cull_path: None }
    }
    /// A context reading the cull measurements from this file instead (tests).
    pub fn with_cull_cache(p: PathBuf) -> Context {
        Context { libs: HashMap::new(), cull: None, cull_path: Some(p) }
    }

    fn lib(&mut self, root: &Path) -> &Lib {
        self.libs.entry(root.to_path_buf()).or_insert_with(|| Lib {
            keywords: library::load_keywords(root),
            iptc: library::load_iptc(root),
            // Opened only if People has a store here (opening would make one).
            people: crate::people::Store::path(root).is_file().then(|| crate::people::Store::open(root).ok()).flatten(),
        })
    }

    fn signals(&mut self, p: &Path) -> Option<crate::cull::Signals> {
        let path = self.cull_path.clone();
        let c = self.cull.get_or_insert_with(|| match path {
            Some(f) => crate::cull::Cache::load_from(&f),
            None => crate::cull::Cache::load(),
        });
        c.lookup(&[crate::cull::key_of(p)]).into_iter().next().flatten()
    }

    /// Make `photo` ready to send as `send`, with the metadata `share` allows and `watermarks` on a
    /// render. Renders go into `scratch` (the caller removes them once sent).
    pub fn prepare(
        &mut self,
        photo: &Path,
        send: SendAs,
        share: &Share,
        watermarks: &[crate::develop::export::Watermark],
        scratch: &Path,
    ) -> Result<Prepared> {
        if !photo.is_file() {
            return Err(anyhow!("{} isn't there any more", photo.display()));
        }
        let (as_is, content_hash, edit) = content_key(photo, send, watermarks)?;
        let (file, temporary, content_hash) = match as_is {
            Some(f) => (f, false, content_hash),
            None => {
                let edit = edit.ok_or_else(|| anyhow!("no edit to render {} with", photo.display()))?;
                let key = content_hash;
                let (q, max) = if send == SendAs::Original { SendAs::Full.render() } else { send.render() };
                std::fs::create_dir_all(scratch)?;
                let size = max.map_or(crate::develop::export::Size::Full, |px| crate::develop::export::Size::LongEdge { px });
                let opts =
                    crate::develop::export::Options { watermarks: watermarks.to_vec(), ..crate::develop::export::Options::render(size, q) };
                let out = match crate::develop::export::export(photo, &edit, scratch, &opts, 0).context("rendering the JPEG")? {
                    crate::develop::export::Outcome::Written(p) | crate::develop::export::Outcome::Skipped(p) => p,
                };
                (out, true, key)
            }
        };
        let mime = mime_of(&file).unwrap_or("image/jpeg").to_string();
        let size = std::fs::metadata(&file)?.len();
        let file_name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "photo.jpg".into());
        let mut pr = Prepared {
            photo: photo.to_path_buf(),
            file,
            file_name,
            mime,
            size,
            content_hash,
            title: None,
            description: None,
            metadata: Metadata::default(),
            temporary,
            replaces: None,
        };
        self.fill(&mut pr, share);
        Ok(pr)
    }

    /// The metadata `share` allows, from the stores.
    fn fill(&mut self, pr: &mut Prepared, share: &Share) {
        let photo = pr.photo.clone();
        if share.capture_time
            && let Some(m) = crate::media::read_meta(&photo).or_else(|| crate::media::read_meta(&pr.file))
            && let Some(t) = m.taken
        {
            let ms = m.subsec_ms.unwrap_or(0);
            pr.metadata.captured_at = Some(format!("{}.{ms:03}", t.format("%Y-%m-%dT%H:%M:%S")));
            pr.metadata.capture_offset_minutes = m.offset_minutes;
        }
        let root = library::root_of(&photo);
        let rel = root.as_deref().and_then(|r| RelPath::from_abs(r, &photo));
        let mut people_faces: Option<Vec<(FaceBox, Option<String>)>> = None;
        if let (Some(root), Some(rel)) = (root.as_deref(), rel.as_ref()) {
            let lib = self.lib(root);
            if share.keywords
                && let Some(k) = lib.keywords.get(rel.as_str())
            {
                let mut seen = std::collections::HashSet::new();
                let leaves: Vec<String> = k
                    .iter()
                    .filter_map(|k| k.rsplit('|').next().map(str::trim))
                    .filter(|k| !k.is_empty())
                    .filter(|k| seen.insert(k.to_lowercase()))
                    .map(str::to_string)
                    .collect();
                if !leaves.is_empty() {
                    pr.metadata.keywords = Some(leaves);
                }
            }
            if share.captions
                && let Some(i) = lib.iptc.get(rel.as_str())
            {
                pr.title = i.title.clone().or_else(|| i.headline.clone()).filter(|s| !s.trim().is_empty());
                pr.description = i.caption.clone().filter(|s| !s.trim().is_empty());
            }
            if (share.names || share.faces)
                && let Some(st) = &lib.people
                && let Ok(Some(pf)) = st.export_photo(rel.as_str())
            {
                people_faces = Some(
                    pf.faces
                        .iter()
                        .map(|f| (FaceBox { x: f.rect[0], y: f.rect[1], w: f.rect[2], h: f.rect[3] }, f.person.clone()))
                        .collect(),
                );
            }
        }
        if share.names
            && let Some(pf) = &people_faces
        {
            let mut seen = std::collections::HashSet::new();
            let names: Vec<String> = pf
                .iter()
                .filter_map(|(_, n)| n.as_deref().map(str::trim))
                .filter(|n| !n.is_empty())
                .filter(|n| seen.insert(n.to_lowercase()))
                .map(str::to_string)
                .collect();
            if !names.is_empty() {
                pr.metadata.people = Some(names);
            }
        }
        let need_signals = share.quality || (share.faces && people_faces.is_none());
        let signals = if need_signals { self.signals(&photo) } else { None };
        if share.faces {
            let boxes: Option<Vec<FaceBox>> = match &people_faces {
                Some(pf) => Some(pf.iter().map(|(b, _)| *b).collect()),
                None => signals
                    .as_ref()
                    .and_then(|s| s.faces.as_ref())
                    .map(|fs| fs.faces.iter().map(|f| FaceBox { x: f.x, y: f.y, w: f.w, h: f.h }).collect()),
            };
            if let Some(b) = boxes {
                // A face at the frame's edge can be detected partly outside it; Nexxara takes
                // boxes inside the picture only (and refuses the batch otherwise): clip them.
                let b: Vec<FaceBox> = b.into_iter().filter_map(clip_box).collect();
                pr.metadata.faces = Some(Faces { count: b.len() as u32, boxes: b });
            }
        }
        if share.quality
            && let Some(a) = signals.as_ref().and_then(|s| s.scene.as_ref()).and_then(|sc| sc.aesthetic)
        {
            pr.metadata.quality_score = Some(((a + 1.0) / 2.0).clamp(0.0, 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raw_goes_as_its_jpeg_twin() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("DSC1.ARW"), b"raw").unwrap();
        std::fs::write(d.path().join("DSC1.JPG"), b"jpg").unwrap();
        std::fs::write(d.path().join("DSC2.ARW"), b"raw").unwrap();
        assert_eq!(jpeg_twin(&d.path().join("DSC1.ARW")), Some(d.path().join("DSC1.JPG")));
        assert_eq!(jpeg_twin(&d.path().join("DSC2.ARW")), None);
        assert_eq!(jpeg_twin(&d.path().join("DSC1.JPG")), None);
    }
}

/// A face box clipped to the picture (fractions 0–1); None when nothing of it is inside or it isn't a number.
fn clip_box(b: FaceBox) -> Option<FaceBox> {
    if ![b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite()) {
        return None;
    }
    if b.x >= 0.0 && b.y >= 0.0 && b.x + b.w <= 1.0 && b.y + b.h <= 1.0 && b.w > 0.0 && b.h > 0.0 {
        return Some(b);
    }
    let (x0, y0) = (b.x.max(0.0), b.y.max(0.0));
    let (x1, y1) = ((b.x + b.w).min(1.0), (b.y + b.h).min(1.0));
    (x1 > x0 && y1 > y0).then_some(FaceBox { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

#[cfg(test)]
mod clip_tests {
    use super::*;

    #[test]
    fn a_face_past_the_edge_is_clipped_to_the_picture_and_one_outside_it_dropped() {
        let c = clip_box(FaceBox { x: 0.9, y: -0.05, w: 0.2, h: 0.2 }).unwrap();
        assert!((c.x - 0.9).abs() < 1e-6 && c.y == 0.0 && (c.w - 0.1).abs() < 1e-6 && (c.h - 0.15).abs() < 1e-6);
        assert_eq!(clip_box(FaceBox { x: 1.2, y: 0.5, w: 0.1, h: 0.1 }), None);
        assert_eq!(clip_box(FaceBox { x: f32::NAN, y: 0.5, w: 0.1, h: 0.1 }), None);
        let inside = FaceBox { x: 0.2, y: 0.3, w: 0.1, h: 0.1 };
        assert_eq!(clip_box(inside), Some(inside));
    }
}
