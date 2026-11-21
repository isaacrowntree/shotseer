//! Local AI: SigLIP 2 image embeddings through ONNX Runtime, and what they power —
//! zero-shot tags and a personal taste model trained on your own picks.
//!
//! ONNX Runtime is loaded at runtime (not linked), so one build runs everywhere:
//! DirectML on Windows (any DirectX 12 GPU), Core ML on macOS, CUDA on Linux, CPU otherwise.
//! Models and the runtime live in the app's data folder (`models_dir()`).

use anyhow::{Context, Result, bail};
use ort::session::Session;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use ts_rs::TS;

pub const DIM: usize = 768;
pub const SIZE: u32 = 512;
/// The model's identity (recorded with each embedding). Several builds of it may be installed:
pub const MODEL_FILE: &str = "siglip2-base-512-vision.onnx";
/// fp16 with fused attention (ONNX Runtime contrib ops): ~5× faster on DirectML, same embeddings.
pub const MODEL_FILE_FAST: &str = "siglip2-base-512-vision-fp16-fused.onnx";

/// The fastest installed build of the model for this platform: a locally exported fused build if
/// there is one, else the downloaded component (same weights and embeddings), else the fp32 export.
pub fn model_path() -> PathBuf {
    let d = models_dir();
    let fast = d.join(MODEL_FILE_FAST);
    if cfg!(windows) && fast.is_file() && std::env::var("SIFTSHOT_EP").as_deref() != Ok("cpu") {
        return fast;
    }
    if let Some(m) = crate::components::model_file() {
        return m;
    }
    if d.join(MODEL_FILE).is_file() { d.join(MODEL_FILE) } else { fast }
}

/// The ONNX Runtime library: the downloaded component, else one placed in the models folder.
fn runtime_path() -> PathBuf {
    crate::components::runtime_dir()
        .map(|d| d.join(runtime_file()))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| models_dir().join(runtime_file()))
}

/// Is this the CUDA build (NVIDIA)?
#[cfg_attr(not(windows), allow(dead_code))]
fn runtime_has_cuda() -> bool {
    let lib = runtime_path();
    let dir = lib.parent().unwrap_or(Path::new("."));
    ["onnxruntime_providers_cuda.dll", "libonnxruntime_providers_cuda.so"].iter().any(|f| dir.join(f).is_file())
}

/// The tag vocabulary ships inside siftshot; written next to the models on first use.
fn ensure_tags() {
    let d = models_dir();
    for (name, bytes) in
        [("tags.json", &include_bytes!("../models/tags.json")[..]), ("tags.f32", &include_bytes!("../models/tags.f32")[..])]
    {
        let p = d.join(name);
        if !p.is_file() {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(&p, bytes);
        }
    }
}

pub fn models_dir() -> PathBuf {
    std::env::var_os("SIFTSHOT_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("siftshot").join("models"))
}

fn runtime_file() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

/// Is everything needed for local AI on disk?
pub fn available() -> bool {
    ensure_tags();
    let tags = models_dir().join("tags.json").is_file();
    #[cfg(target_os = "macos")]
    if mlx_model().is_some() {
        return tags;
    }
    runtime_path().is_file() && model_path().is_file() && tags
}

/// macOS: Google's SigLIP 2 vision weights for MLX (the `ai-model` component).
#[cfg(target_os = "macos")]
fn mlx_model() -> Option<PathBuf> {
    let p = crate::components::dir(crate::components::MODEL).join(crate::components::MAC_MODEL_FILE);
    (p.is_file() && std::env::var("SIFTSHOT_EP").as_deref() != Ok("onnx")).then_some(p)
}

/// Has ONNX Runtime been loaded in this process (so a new runtime needs a restart)?
pub fn runtime_loaded() -> bool {
    ENV.get().is_some()
}

static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> = OnceLock::new();

fn init_runtime() -> Result<&'static ort::environment::Environment> {
    let r = ENV.get_or_init(|| {
        let lib = runtime_path();
        // The CUDA provider finds cuDNN / cuBLAS / the CUDA runtime beside it through PATH.
        if let Some(dir) = lib.parent() {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut parts: Vec<PathBuf> = vec![dir.to_path_buf()];
            parts.extend(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(parts) {
                // SAFETY: set once, before ONNX Runtime (or anything else of ours) loads libraries.
                unsafe { std::env::set_var("PATH", joined) };
            }
        }
        ort::init_from(&lib)
            .map_err(|e| format!("loading {}: {e}", lib.display()))
            .and_then(|b| b.with_name("siftshot").build().map_err(|e| e.to_string()))
    });
    r.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
}

fn e<T: std::fmt::Display>(x: T) -> anyhow::Error {
    anyhow::anyhow!("{x}")
}

/// Which accelerator a session ended up on, for the UI.
#[derive(Debug, Clone, Serialize)]
pub struct Backend {
    pub name: String,
}

pub struct Embedder {
    /// ONNX Runtime (Windows, Linux; macOS fallback).
    session: Option<Session>,
    /// MLX on the Apple GPU (macOS).
    #[cfg(target_os = "macos")]
    mlx: Option<crate::mlx_siglip::Siglip>,
    /// "embedding" (our export, unit length) or "pooler_output" (onnx-community export).
    output: String,
    pub backend: Backend,
}

impl Embedder {
    pub fn load() -> Result<Embedder> {
        #[cfg(target_os = "macos")]
        if let Some(p) = mlx_model() {
            let m = crate::mlx_siglip::Siglip::load(&p)?;
            return Ok(Embedder {
                session: None,
                mlx: Some(m),
                output: String::new(),
                backend: Backend { name: "MLX (Apple GPU)".into() },
            });
        }
        let env = init_runtime()?;
        let model = model_path();
        let try_ep = |eps: Vec<ort::ep::ExecutionProviderDispatch>| -> Result<Session> {
            Session::builder(env)
                .map_err(e)?
                .with_execution_providers(eps)
                .map_err(e)?
                .with_memory_pattern(false)
                .map_err(e)?
                .with_parallel_execution(false)
                .map_err(e)?
                .with_intra_threads(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4))
                .map_err(e)?
                .commit_from_file(&model)
                .map_err(e)
        };
        // Prefer the GPU; fall back to the CPU if the accelerator isn't usable.
        #[cfg(windows)]
        let gpu = if runtime_has_cuda() {
            ("CUDA", vec![ort::ep::CUDA::default().build()])
        } else {
            use ort::ep::directml::{DeviceFilter, PerformancePreference};
            // The discrete GPU, not an integrated one that happens to drive the display.
            let dml = ort::ep::DirectML::default()
                .with_performance_preference(PerformancePreference::HighPerformance)
                .with_device_filter(DeviceFilter::Gpu);
            ("DirectML", vec![dml.build()])
        };
        #[cfg(target_os = "macos")]
        let gpu = ("Core ML", vec![ort::ep::CoreML::default().build()]);
        #[cfg(all(unix, not(target_os = "macos")))]
        let gpu = ("CUDA", vec![ort::ep::CUDA::default().build()]);
        let output = |s: &Session| {
            let names: Vec<String> = s.outputs().iter().map(|o| o.name().to_string()).collect();
            names
                .iter()
                .find(|n| *n == "embedding")
                .or(names.iter().find(|n| *n == "pooler_output"))
                .cloned()
                .unwrap_or_else(|| names[0].clone())
        };
        if std::env::var("SIFTSHOT_EP").as_deref() != Ok("cpu")
            && let Ok(session) = try_ep(gpu.1)
        {
            return Ok(Embedder {
                output: output(&session),
                session: Some(session),
                #[cfg(target_os = "macos")]
                mlx: None,
                backend: Backend { name: gpu.0.into() },
            });
        }
        let session = try_ep(vec![]).with_context(|| format!("loading {}", model.display()))?;
        Ok(Embedder {
            output: output(&session),
            session: Some(session),
            #[cfg(target_os = "macos")]
            mlx: None,
            backend: Backend { name: "CPU".into() },
        })
    }

    /// Inference only, on a blank batch (for benchmarks).
    pub fn infer_blank(&mut self, n: usize) -> Result<()> {
        let data = vec![0f32; n * 3 * (SIZE * SIZE) as usize];
        #[cfg(target_os = "macos")]
        if let Some(m) = &self.mlx {
            m.embed(&data, n)?;
            return Ok(());
        }
        let Some(session) = self.session.as_mut() else { bail!("no model loaded") };
        let input = ort::value::Tensor::from_array(([n, 3, SIZE as usize, SIZE as usize], data.into_boxed_slice())).map_err(e)?;
        session.run(ort::inputs!["pixel_values" => input]).map_err(e)?;
        Ok(())
    }

    /// Embed photos (any kind siftshot can preview). Returns one unit vector per path (None if unreadable).
    pub fn embed(&mut self, paths: &[PathBuf]) -> Result<Vec<Option<Vec<f32>>>> {
        self.infer(prepare(paths))
    }

    /// Run the model on a batch made by [`prepare`] (the GPU half of [`Embedder::embed`]).
    pub fn infer(&mut self, batch: Batch) -> Result<Vec<Option<Vec<f32>>>> {
        let mut out = vec![None; batch.n];
        if batch.ok.is_empty() {
            return Ok(out);
        }
        #[cfg(target_os = "macos")]
        if let Some(m) = &self.mlx {
            let emb = m.embed(&batch.data, batch.ok.len())?;
            return Ok(Self::unit(&emb, &batch.ok, batch.n));
        }
        let Some(session) = self.session.as_mut() else { bail!("no model loaded") };
        let input = ort::value::Tensor::from_array(([batch.ok.len(), 3, SIZE as usize, SIZE as usize], batch.data.into_boxed_slice()))
            .map_err(e)?;
        // Only fetch the embedding (the onnx-community model also returns every patch's hidden state).
        let opts =
            ort::session::RunOptions::new().map_err(e)?.with_outputs(ort::session::OutputSelector::no_default().with(self.output.as_str()));
        let outputs = session.run_with_options(ort::inputs!["pixel_values" => input], &opts).map_err(e)?;
        let (_, emb) = outputs[self.output.as_str()].try_extract_tensor::<f32>().map_err(e)?;
        out = Self::unit(emb, &batch.ok, batch.n);
        Ok(out)
    }

    /// Rows of `emb` as unit vectors, placed at the batch positions that decoded.
    fn unit(emb: &[f32], ok: &[usize], n: usize) -> Vec<Option<Vec<f32>>> {
        let mut out = vec![None; n];
        for (b, &i) in ok.iter().enumerate() {
            let mut v = emb[b * DIM..(b + 1) * DIM].to_vec();
            // fp16 models give unit length to ~1e-4 (or, pooler outputs, any length): make it exact.
            let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.iter_mut().for_each(|x| *x /= l);
            out[i] = Some(v);
        }
        out
    }
}

/// A batch of photos decoded and laid out for the model (the CPU half of [`Embedder::embed`]).
pub struct Batch {
    n: usize,
    ok: Vec<usize>,
    data: Vec<f32>,
}

/// Decode and normalise photos for the model, on all cores.
pub fn prepare(paths: &[PathBuf]) -> Batch {
    use rayon::prelude::*;
    let plane = (SIZE * SIZE) as usize;
    let imgs: Vec<Option<Vec<f32>>> = paths
        .par_iter()
        .map(|p| {
            let img =
                crate::preview::decode(p, 1024).map(|i| crate::preview::resize(&i, SIZE, SIZE, fast_image_resize::FilterType::Bilinear))?;
            let mut d = vec![0f32; 3 * plane];
            for (k, px) in img.pixels().enumerate() {
                for c in 0..3 {
                    // SigLIP: rescale to 0..1, normalise with mean 0.5 / std 0.5.
                    d[c * plane + k] = px[c] as f32 / 127.5 - 1.0;
                }
            }
            Some(d)
        })
        .collect();
    let ok: Vec<usize> = (0..imgs.len()).filter(|&i| imgs[i].is_some()).collect();
    let mut data = Vec::with_capacity(ok.len() * 3 * plane);
    for d in imgs.into_iter().flatten() {
        data.extend_from_slice(&d);
    }
    Batch { n: paths.len(), ok, data }
}

// ---------- tags ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagDef {
    pub group: String,
    pub tag: String,
}

#[derive(Deserialize)]
struct TagFile {
    logit_scale: f32,
    logit_bias: f32,
    tags: Vec<TagDef>,
    dim: usize,
}

pub struct Tagger {
    pub tags: Vec<TagDef>,
    vecs: Vec<f32>,
    scale: f32,
    bias: f32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct TagScore {
    pub tag: String,
    pub group: String,
    /// SigLIP's sigmoid probability that the tag applies.
    pub p: f32,
}

impl Tagger {
    pub fn load() -> Result<Tagger> {
        let d = models_dir();
        let f: TagFile = serde_json::from_slice(&std::fs::read(d.join("tags.json"))?)?;
        let raw = std::fs::read(d.join("tags.f32"))?;
        if raw.len() != f.tags.len() * f.dim * 4 || f.dim != DIM {
            bail!("tags.f32 does not match tags.json");
        }
        let vecs = raw.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        Ok(Tagger { tags: f.tags, vecs, scale: f.logit_scale, bias: f.logit_bias })
    }

    /// The tags that describe a photo: its strongest tags, relative to its best one.
    /// SigLIP's absolute probabilities are low for broad concepts ("portrait" ~1%) and high for
    /// specific ones ("bodyboarding" ~60%), so a fixed threshold fails; rank within the photo instead.
    pub fn describe(&self, emb: &[f32]) -> Vec<TagScore> {
        // Rank against the best tag that can be shown: a hidden tag winning shouldn't leave the photo bare.
        let all: Vec<TagScore> = self.raw(emb, 0.0).into_iter().filter(|t| !HIDDEN.contains(&t.tag.as_str())).collect();
        let Some(top) = all.first().map(|t| t.p) else { return vec![] };
        let near: Vec<TagScore> = all.into_iter().filter(|t| t.p >= 0.004 && t.p >= 0.25 * top).take(5).collect();
        presentable(near)
    }

    /// Tags that apply to an embedding, most likely first (only the ones worth showing).
    pub fn tag(&self, emb: &[f32], min_p: f32) -> Vec<TagScore> {
        presentable(self.raw(emb, min_p))
    }

    /// Every tag's score, including the ones never shown (they still compete in describe()).
    fn raw(&self, emb: &[f32], min_p: f32) -> Vec<TagScore> {
        let mut out: Vec<TagScore> = self
            .tags
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let v = &self.vecs[i * DIM..(i + 1) * DIM];
                let cos: f32 = v.iter().zip(emb).map(|(a, b)| a * b).sum();
                let p = 1.0 / (1.0 + (-(self.scale * cos + self.bias)).exp());
                TagScore { tag: t.tag.clone(), group: t.group.clone(), p }
            })
            .filter(|s| s.p >= min_p)
            .collect();
        out.sort_by(|a, b| b.p.partial_cmp(&a.p).unwrap());
        out
    }
}

/// Measured by eye on 4 random photos per tag across the library (Nov 2026): these were wrong on
/// 3 or 4 of 4 (dancers on stage read as DJs and singers, photos taken by someone else as
/// selfies, the sea as a lake, blur is better measured by the culling's sharpness). They still
/// take part in scoring, so they keep drawing photos away from other wrong tags, but are never shown.
const HIDDEN: &[&str] = &["DJ performing", "singer on stage", "selfie", "motion blur", "lake", "dance class"];
/// SigLIP can't tell salsa from bachata from kizomba in a still (nor can a person, usually):
/// one honest tag instead of three confident guesses.
const MERGED: &[(&str, &str)] = &[
    ("salsa dancing", "partner dancing"),
    ("bachata dancing", "partner dancing"),
    ("kizomba dancing", "partner dancing"),
    ("ballroom dancing", "partner dancing"),
    ("couple dancing", "partner dancing"),
];

fn presentable(tags: Vec<TagScore>) -> Vec<TagScore> {
    let mut out: Vec<TagScore> = vec![];
    for mut t in tags {
        if HIDDEN.contains(&t.tag.as_str()) {
            continue;
        }
        if let Some((_, to)) = MERGED.iter().find(|(from, _)| *from == t.tag) {
            t.tag = to.to_string();
        }
        match out.iter_mut().find(|o| o.tag == t.tag) {
            Some(o) => o.p = o.p.max(t.p),
            None => out.push(t),
        }
    }
    out
}

/// The shown tag a search query refers to.
pub fn shown_name_for(t: &Tagger, q: &str) -> Option<String> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    t.tags
        .iter()
        .map(|d| d.tag.as_str())
        .filter(|n| shown_tag(n))
        .find(|n| n.to_lowercase().contains(&q))
        .map(String::from)
        .or_else(|| MERGED.iter().find(|(f, to)| f.contains(&q) || to.contains(&q)).map(|(_, to)| to.to_string()))
}

/// Whether a tag name can be searched for / shown (search box suggestions).
pub fn shown_tag(name: &str) -> bool {
    !HIDDEN.contains(&name) && !MERGED.iter().any(|(f, _)| *f == name)
}

// ---------- taste: a logistic model trained on your own picks ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Taste {
    pub w: Vec<f32>,
    pub b: f32,
    pub trained_on: usize,
    pub picks: usize,
}

impl Taste {
    /// Fit on (embedding, picked) with class balancing and L2, by plain gradient descent.
    pub fn train(x: &[Vec<f32>], y: &[bool]) -> Taste {
        let n = x.len().max(1) as f32;
        let pos = y.iter().filter(|v| **v).count().max(1) as f32;
        let (wp, wn) = (0.5 * n / pos, 0.5 * n / (n - pos).max(1.0));
        let mut w = vec![0f32; DIM];
        let mut b = 0f32;
        let (lr, l2) = (0.5f32, 1e-3f32);
        for _ in 0..300 {
            let mut gw = vec![0f32; DIM];
            let mut gb = 0f32;
            for (xi, &yi) in x.iter().zip(y) {
                let z: f32 = xi.iter().zip(&w).map(|(a, b)| a * b).sum::<f32>() + b;
                let p = 1.0 / (1.0 + (-z).exp());
                let g = (p - yi as u8 as f32) * if yi { wp } else { wn };
                for (gwj, xij) in gw.iter_mut().zip(xi) {
                    *gwj += g * xij;
                }
                gb += g;
            }
            for (wj, gj) in w.iter_mut().zip(&gw) {
                *wj -= lr * (gj / n + l2 * *wj);
            }
            b -= lr * gb / n;
        }
        Taste { w, b, trained_on: x.len(), picks: y.iter().filter(|v| **v).count() }
    }

    pub fn score(&self, emb: &[f32]) -> f32 {
        emb.iter().zip(&self.w).map(|(a, b)| a * b).sum::<f32>() + self.b
    }

    pub fn path(library: &Path) -> PathBuf {
        library.join(crate::library::STATE_DIR).join("taste.json")
    }
    pub fn load(library: &Path) -> Option<Taste> {
        serde_json::from_slice(&std::fs::read(Self::path(library)).ok()?).ok()
    }
    pub fn save(&self, library: &Path) -> Result<()> {
        Ok(std::fs::write(Self::path(library), serde_json::to_vec(self)?)?)
    }
}

// ---------- embedding store (per library, SQLite) ----------

pub struct Store {
    conn: rusqlite::Connection,
    root: PathBuf,
}

fn file_stamp(p: &Path) -> (i64, i64) {
    let md = std::fs::metadata(p).ok();
    let size = md.as_ref().map(|m| m.len() as i64).unwrap_or(0);
    let mt = md
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (size, mt)
}

impl Store {
    pub fn open(library: &Path) -> Result<Store> {
        let dir = library.join(crate::library::STATE_DIR);
        std::fs::create_dir_all(&dir)?;
        let conn = rusqlite::Connection::open(dir.join("index.db"))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS embeddings (rel TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, model TEXT, vec BLOB);
             CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);",
        )?;
        // DNGs used to be embedded from their raw (camera-colour) data; redo them from the developed image.
        if conn.query_row("SELECT v FROM meta WHERE k = 'dng-developed'", [], |r| r.get::<_, String>(0)).is_err() {
            conn.execute("DELETE FROM embeddings WHERE lower(rel) LIKE '%.dng'", [])?;
            conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('dng-developed', '1')", [])?;
        }
        Ok(Store { conn, root: library.to_path_buf() })
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }

    /// Cached embedding if the file hasn't changed.
    pub fn get(&self, p: &Path) -> Option<Vec<f32>> {
        let (size, mt) = file_stamp(p);
        let blob: Vec<u8> = self
            .conn
            .query_row(
                "SELECT vec FROM embeddings WHERE rel = ?1 AND size = ?2 AND mtime = ?3",
                rusqlite::params![self.rel(p), size, mt],
                |r| r.get(0),
            )
            .ok()?;
        Some(blob.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }

    pub fn put(&self, p: &Path, v: &[f32]) -> Result<()> {
        let (size, mt) = file_stamp(p);
        let blob: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.conn.execute(
            "INSERT OR REPLACE INTO embeddings (rel, size, mtime, model, vec) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![self.rel(p), size, mt, MODEL_FILE, blob],
        )?;
        Ok(())
    }

    /// Every cached embedding: (relpath, vector).
    pub fn all(&self) -> Vec<(String, Vec<f32>)> {
        let mut st = match self.conn.prepare("SELECT rel, vec FROM embeddings") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map(|rows| {
                rows.flatten()
                    .map(|(rel, b)| (rel, b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A folder was renamed: keep its embeddings (paths are stored relative to the library).
    pub fn rename_prefix(&self, from_rel: &str, to_rel: &str) -> Result<usize> {
        let n = self.conn.execute(
            "UPDATE embeddings SET rel = ?2 || substr(rel, length(?1) + 1) WHERE substr(rel, 1, length(?1)) = ?1",
            rusqlite::params![format!("{from_rel}/"), format!("{to_rel}/")],
        )?;
        Ok(n)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn count(&self) -> usize {
        self.conn.query_row("SELECT count(*) FROM embeddings", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize
    }
}

// ---------- library indexing + taste training ----------

/// One analysable file per shot (RAW preferred), newest day folders first.
pub fn library_shots(library: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(library)
        .min_depth(1)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    dirs.sort();
    dirs.reverse();
    let mut out = vec![];
    for d in dirs {
        let mut by_stem: std::collections::BTreeMap<String, PathBuf> = Default::default();
        for f in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()) {
            let k = crate::media::classify(&f);
            if !matches!(k, Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg)) {
                continue;
            }
            let stem = f.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            let raw = k == Some(crate::media::Kind::Raw);
            match by_stem.get(&stem) {
                Some(prev) if crate::media::classify(prev) == Some(crate::media::Kind::Raw) || !raw => {}
                _ => {
                    by_stem.insert(stem, f);
                }
            }
        }
        out.extend(by_stem.into_values());
    }
    out
}

/// Embed whatever isn't cached yet. `progress(done, total)` is called per batch.
pub fn index_library(library: &Path, limit: Option<usize>, mut progress: impl FnMut(usize, usize)) -> Result<(usize, Backend)> {
    // One indexer per library at a time (the app and the CLI may both try).
    let lock = library.join(crate::library::STATE_DIR).join("index.lock");
    let _guard = match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
        Ok(_) => LockGuard(lock),
        Err(_) if lock.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default().as_secs() > 6 * 3600) => {
            let _ = std::fs::remove_file(&lock); // stale lock from a crash
            std::fs::File::create(&lock)?;
            LockGuard(lock)
        }
        Err(_) => bail!("another siftshot is already indexing this library"),
    };
    let store = Store::open(library)?;
    let mut todo: Vec<PathBuf> = library_shots(library).into_iter().filter(|p| store.get(p).is_none()).collect();
    if let Some(l) = limit {
        todo.truncate(l);
    }
    let mut emb = Embedder::load()?;
    let backend = emb.backend.clone();
    let mut done = 0;
    // Decode the next batch on the CPU while the GPU runs this one.
    const BATCH: usize = 16;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Batch>(2);
    let paths = todo.clone();
    let producer = std::thread::spawn(move || {
        for chunk in paths.chunks(BATCH) {
            if tx.send(prepare(chunk)).is_err() {
                break;
            }
        }
    });
    for (chunk, batch) in todo.chunks(BATCH).zip(rx.iter()) {
        let vecs = emb.infer(batch)?;
        store.conn.execute_batch("BEGIN")?;
        for (p, v) in chunk.iter().zip(vecs) {
            if let Some(v) = v {
                store.put(p, &v)?;
            }
        }
        store.conn.execute_batch("COMMIT")?;
        done += chunk.len();
        progress(done, todo.len());
    }
    drop(rx);
    let _ = producer.join();
    Ok((done, backend))
}

/// Train the taste model from your picks: exported originals and P flags are positives,
/// X flags and unpicked shots from the same days are negatives. Returns (model, held-out top-k precision, random).
pub fn train_taste(library: &Path, picked: &std::collections::HashSet<PathBuf>) -> Result<(Taste, f32, f32)> {
    let store = Store::open(library)?;
    let flags = crate::library::load_flags(library);
    let flag_of = |p: &Path| flags.get(&p.strip_prefix(library).ok()?.to_string_lossy().replace('\\', "/")).cloned();
    let shots = library_shots(library);
    let mut by_day: std::collections::BTreeMap<PathBuf, Vec<(PathBuf, bool)>> = Default::default();
    for p in shots {
        let f = flag_of(&p);
        let is_pick = f.as_deref() == Some("pick") || (f.as_deref() != Some("reject") && picked.contains(&p));
        by_day.entry(p.parent().unwrap().to_path_buf()).or_default().push((p, is_pick));
    }
    // Only days you actually culled teach anything.
    let days: Vec<_> = by_day.into_iter().filter(|(_, v)| v.iter().any(|x| x.1) && !v.iter().all(|x| x.1)).collect();
    let mut x = vec![];
    let mut y = vec![];
    let mut day_of = vec![];
    let mut skipped_siblings = 0usize;
    for (di, (_, v)) in days.iter().enumerate() {
        // Embeddings + shot times for the day.
        let rows: Vec<(Vec<f32>, bool, i64)> = v
            .iter()
            .filter_map(|(p, pk)| {
                let e = store.get(p)?;
                let m = crate::media::read_meta(p);
                let t = m
                    .as_ref()
                    .and_then(|m| m.taken)
                    .map(|t| t.and_utc().timestamp_millis() + m.as_ref().and_then(|m| m.subsec_ms).unwrap_or(0) as i64)
                    .unwrap_or(0);
                Some((e, *pk, t))
            })
            .collect();
        let picks: Vec<&(Vec<f32>, bool, i64)> = rows.iter().filter(|r| r.1).collect();
        for r in &rows {
            if !r.1 {
                // Choosing one frame of a moment doesn't mean its near-identical siblings were bad:
                // only frames from moments you skipped count as "not chosen".
                let sibling = picks.iter().any(|p| (p.2 - r.2).abs() <= 3000 || cosine(&p.0, &r.0) >= 0.92);
                if sibling {
                    skipped_siblings += 1;
                    continue;
                }
            }
            x.push(r.0.clone());
            y.push(r.1);
            day_of.push(di);
        }
    }
    let _ = skipped_siblings;
    if y.iter().filter(|v| **v).count() < 20 {
        bail!("need at least 20 picks with embeddings to learn your taste (have {})", y.iter().filter(|v| **v).count());
    }
    // Hold out every 5th day to report honest quality.
    let test: Vec<bool> = day_of.iter().map(|d| d % 5 == 4).collect();
    let (xt, yt): (Vec<_>, Vec<_>) = x.iter().zip(&y).zip(&test).filter(|(_, t)| !**t).map(|((a, b), _)| (a.clone(), *b)).unzip();
    let m = Taste::train(&xt, &yt);
    let (mut hit, mut tot, mut base) = (0f32, 0f32, 0f32);
    for d in (0..days.len()).filter(|d| d % 5 == 4) {
        let idx: Vec<usize> = (0..x.len()).filter(|&i| day_of[i] == d).collect();
        let k = idx.iter().filter(|&&i| y[i]).count();
        if k == 0 || k == idx.len() {
            continue;
        }
        let mut ranked = idx.clone();
        ranked.sort_by(|&a, &b| m.score(&x[b]).partial_cmp(&m.score(&x[a])).unwrap());
        hit += ranked[..k].iter().filter(|&&i| y[i]).count() as f32;
        tot += k as f32;
        base += k as f32 * k as f32 / idx.len() as f32;
    }
    let full = Taste::train(&x, &y);
    full.save(library)?;
    Ok((full, if tot > 0.0 { hit / tot } else { 0.0 }, if tot > 0.0 { base / tot } else { 0.0 }))
}

struct LockGuard(PathBuf);
impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
