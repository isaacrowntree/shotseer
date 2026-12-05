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

pub mod clips;
mod dupes;
mod embed;
mod index;
pub mod profile;
mod search;
mod store;
mod tags;
mod taste;
mod text;
pub use clips::{ClipHit, ClipIndex, ColourFrames, FrameEmbedder, index_clips, search_tag_clips, search_text_clips};
pub use dupes::*;
pub use embed::*;
pub use index::*;
pub use search::*;
pub use store::*;
pub use tags::*;
pub use taste::*;
pub use text::*;

pub const DIM: usize = 768;
/// What the stored vectors are: bump when the model or preprocessing changes, and every
/// library re-embeds (ADR 0001). All current routes (ONNX fp32/fp16, MLX) give the same vectors.
pub const EMBED_VERSION: &str = MODEL_FILE; // the tag rows already carry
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
    if cfg!(windows) && fast.is_file() && std::env::var("SHOTSEER_EP").as_deref() != Ok("cpu") {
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

/// The tag vocabulary, built into shotseer (small, and tied to this build's model).
const TAGS_JSON: &[u8] = include_bytes!("../../models/tags.json");
const TAGS_F32: &[u8] = include_bytes!("../../models/tags.f32");

/// The tag vocabulary to use: the built-in one, unless `SHOTSEER_TAGS` names a folder holding
/// its own `tags.json` + `tags.f32` (for experimenting). An override that can't be read is an error.
fn tag_files() -> Result<(Vec<u8>, Vec<u8>)> {
    match std::env::var_os("SHOTSEER_TAGS") {
        Some(d) => {
            let d = PathBuf::from(d);
            let read = |n: &str| std::fs::read(d.join(n)).with_context(|| format!("reading {}", d.join(n).display()));
            Ok((read("tags.json")?, read("tags.f32")?))
        }
        None => Ok((TAGS_JSON.to_vec(), TAGS_F32.to_vec())),
    }
}

/// Older builds copied the vocabulary into the models folder and then preferred that copy, so
/// an updated vocabulary never reached existing installs. Remove those copies: only files named
/// exactly `tags.json` / `tags.f32` whose bytes differ from the built-in ones (anything else stays).
fn remove_stale_tag_copies(dir: &Path) {
    for (name, builtin) in [("tags.json", TAGS_JSON), ("tags.f32", TAGS_F32)] {
        let p = dir.join(name);
        if p.is_file() && std::fs::read(&p).is_ok_and(|b| b != builtin) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

pub fn models_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("shotseer").join("models"))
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
    static CLEANED: std::sync::Once = std::sync::Once::new();
    CLEANED.call_once(|| remove_stale_tag_copies(&models_dir()));
    #[cfg(target_os = "macos")]
    if mlx_model().is_some() {
        return true;
    }
    runtime_path().is_file() && model_path().is_file()
}

/// macOS: Google's SigLIP 2 vision weights for MLX (the `ai-model` component).
#[cfg(target_os = "macos")]
fn mlx_model() -> Option<PathBuf> {
    let p = crate::components::dir(crate::components::MODEL).join(crate::components::MAC_MODEL_FILE);
    (p.is_file() && std::env::var("SHOTSEER_EP").as_deref() != Ok("onnx")).then_some(p)
}

/// Has ONNX Runtime been loaded in this process (so a new runtime needs a restart)?
pub fn runtime_loaded() -> bool {
    ENV.get().is_some()
}

static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> = OnceLock::new();

pub(crate) fn init_runtime() -> Result<&'static ort::environment::Environment> {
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
            .and_then(|b| b.with_name("shotseer").build().map_err(|e| e.to_string()))
    });
    r.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
}

/// A CPU ONNX Runtime session for any model file (checks and tools).
pub fn onnx_session(model: &Path) -> Result<Session> {
    Session::builder(init_runtime()?).map_err(e)?.commit_from_file(model).map_err(e).with_context(|| format!("loading {}", model.display()))
}

fn e<T: std::fmt::Display>(x: T) -> anyhow::Error {
    anyhow::anyhow!("{x}")
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_tag_copies_removed_others_kept() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("tags.json"), b"{\"old\": true}").unwrap(); // an old build's copy
        std::fs::write(d.path().join("tags.f32"), TAGS_F32).unwrap(); // identical: left alone
        std::fs::write(d.path().join("tags.json.bak"), b"x").unwrap();
        std::fs::write(d.path().join(MODEL_FILE), b"model").unwrap();
        remove_stale_tag_copies(d.path());
        assert!(!d.path().join("tags.json").exists());
        assert!(d.path().join("tags.f32").exists());
        assert!(d.path().join("tags.json.bak").exists());
        assert!(d.path().join(MODEL_FILE).exists());
    }
}
