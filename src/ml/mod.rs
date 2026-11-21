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

mod embed;
mod index;
mod store;
mod tags;
mod taste;
pub use embed::*;
pub use index::*;
pub use store::*;
pub use tags::*;
pub use taste::*;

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
        [("tags.json", &include_bytes!("../../models/tags.json")[..]), ("tags.f32", &include_bytes!("../../models/tags.f32")[..])]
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

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
