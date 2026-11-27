//! The face-identity models and where they run (ADR 0018).
//!
//! * **ArcFace** (InsightFace `buffalo_l` recognition model, IResNet-50 trained on WebFace600K):
//!   the most accurate; its weights are licensed for non-commercial research only, so it's used
//!   only by people who said they don't use siftshot for paid work, and downloaded from
//!   InsightFace's own release (never hosted by siftshot).
//! * **SFace** (OpenCV Zoo, Apache-2.0): for everyone else, and the fallback.
//!
//! Both take the same 112×112 aligned crop (`align`). macOS runs them on the GPU through MLX
//! (`mlx_net`), elsewhere ONNX Runtime (the AI runtime component).

use super::align::SIDE;
use anyhow::{Context, Result, anyhow, bail};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    ArcFace,
    SFace,
}

impl Model {
    /// The component it's downloaded as.
    pub fn component(self) -> &'static str {
        match self {
            Model::ArcFace => crate::components::PEOPLE_ARCFACE,
            Model::SFace => crate::components::PEOPLE_SFACE,
        }
    }
    /// The model file inside its component folder.
    pub fn file(self) -> &'static str {
        match self {
            Model::ArcFace => "w600k_r50.onnx",
            Model::SFace => "face_recognition_sface.onnx",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Model::ArcFace => "ArcFace (InsightFace)",
            Model::SFace => "SFace (OpenCV)",
        }
    }
    pub fn dim(self) -> usize {
        match self {
            Model::ArcFace => 512,
            Model::SFace => 128,
        }
    }
    /// A pixel value (0..255) as the model's input: SFace normalises inside its graph; ArcFace
    /// takes (x − 127.5) / 127.5. Both RGB.
    fn input(self, v: u8) -> f32 {
        match self {
            Model::SFace => v as f32,
            Model::ArcFace => (v as f32 - 127.5) / 127.5,
        }
    }
    /// Two of this model's faces at least this similar (cosine) are the same person: the
    /// clustering threshold, tuned on LFW (docs/research/people.md).
    pub fn join(self) -> f32 {
        match self {
            Model::ArcFace => 0.48,
            Model::SFace => 0.60,
        }
    }
    pub fn path(self) -> PathBuf {
        let c = crate::components::dir(self.component()).join(self.file());
        if c.is_file() { c } else { crate::ml::models_dir().join(self.file()) }
    }
    /// The installed copy's version (the component's), part of the cache key.
    pub fn version(self) -> String {
        crate::components::installed(self.component()).map(|i| i.version).unwrap_or_else(|| "local".into())
    }
}

/// Which model the user's answer asks for: ArcFace unless they use siftshot commercially (or
/// haven't accepted its licence).
pub fn wanted(people: &crate::config::PeopleSettings) -> Model {
    if people.commercial == Some(false) && people.arcface_terms.is_some() { Model::ArcFace } else { Model::SFace }
}

/// A loaded identity model.
pub struct Recognizer {
    pub model: Model,
    /// The cache key: model, its installed version, and the alignment rules (`RULES`).
    pub key: String,
    /// Where it runs, for the UI and the evaluation ("MLX (Apple GPU)", "ONNX Runtime (CPU)").
    pub backend: String,
    run: Runner,
}

enum Runner {
    #[cfg(target_os = "macos")]
    Mlx(super::mlx_net::Net),
    Onnx(Box<ort::session::Session>),
}

/// Alignment and crop rules: part of every key, so a change re-embeds (ADR 0001).
pub const RULES: &str = "a1";

fn e<T: std::fmt::Display>(x: T) -> anyhow::Error {
    anyhow!("{x}")
}

impl Recognizer {
    /// Load `model` on the best route here: MLX on a Mac (`SIFTSHOT_EP=onnx` forces ONNX Runtime),
    /// ONNX Runtime elsewhere.
    pub fn load(model: Model) -> Result<Recognizer> {
        let path = model.path();
        if !path.is_file() {
            bail!("{} isn't installed", model.name());
        }
        let key = format!("{}:{}:{RULES}", model.file(), model.version());
        #[cfg(target_os = "macos")]
        if std::env::var("SIFTSHOT_EP").as_deref() != Ok("onnx") {
            let net = super::mlx_net::Net::load(&path, false)?;
            return Ok(Recognizer { model, key, backend: "MLX (Apple GPU)".into(), run: Runner::Mlx(net) });
        }
        let env = crate::ml::init_runtime()?;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        let session = ort::session::Session::builder(env)
            .map_err(e)?
            .with_intra_threads(threads)
            .map_err(e)?
            .commit_from_file(&path)
            .map_err(e)
            .with_context(|| format!("loading {}", path.display()))?;
        Ok(Recognizer { model, key, backend: "ONNX Runtime (CPU)".into(), run: Runner::Onnx(Box::new(session)) })
    }

    /// A recognizer for an ONNX graph already in memory, on MLX (tests: a made-up model).
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn from_graph(model: Model, key: &str, g: super::onnxpb::Graph) -> Result<Recognizer> {
        let net = super::mlx_net::Net::from_graph(g, mlx_rs::Dtype::Float32)?;
        Ok(Recognizer { model, key: key.into(), backend: "MLX (test)".into(), run: Runner::Mlx(net) })
    }

    /// Unit-length identity vectors for aligned 112×112 crops.
    pub fn embed(&mut self, crops: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        let mut out = Vec::with_capacity(crops.len());
        // Batches keep the GPU busy; ONNX Runtime runs one face per call (SFace's graph has a fixed batch of 1).
        let batch = match self.run {
            #[cfg(target_os = "macos")]
            Runner::Mlx(_) => 32,
            Runner::Onnx(_) if self.model == Model::ArcFace => 16,
            Runner::Onnx(_) => 1,
        };
        for chunk in crops.chunks(batch) {
            let rows = self.infer(chunk)?;
            let dim = self.model.dim();
            if rows.len() != chunk.len() * dim {
                bail!("the identity model returned {} values for {} faces", rows.len(), chunk.len());
            }
            for r in rows.chunks(dim) {
                let l = r.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                out.push(r.iter().map(|x| x / l).collect());
            }
        }
        Ok(out)
    }

    fn infer(&mut self, crops: &[RgbImage]) -> Result<Vec<f32>> {
        let side = SIDE as usize;
        match &mut self.run {
            #[cfg(target_os = "macos")]
            Runner::Mlx(net) => {
                // NHWC.
                let data: Vec<f32> = crops.iter().flat_map(|c| c.as_raw().iter().map(|&v| self.model.input(v))).collect();
                net.run(&data, crops.len(), side)
            }
            Runner::Onnx(session) => {
                let plane = side * side;
                let mut data = vec![0f32; crops.len() * 3 * plane];
                for (k, c) in crops.iter().enumerate() {
                    for (i, px) in c.pixels().enumerate() {
                        for ch in 0..3 {
                            data[k * 3 * plane + ch * plane + i] = self.model.input(px[ch]);
                        }
                    }
                }
                let input = ort::value::TensorRef::from_array_view(([crops.len(), 3, side, side], &data[..])).map_err(e)?;
                let out = session.run(ort::inputs![input]).map_err(e)?;
                let (_, rows) = out[0].try_extract_tensor::<f32>().map_err(e)?;
                Ok(rows.to_vec())
            }
        }
    }
}

/// What the fallback chain settled on: the model that runs, and why it isn't the one asked for.
pub struct Choice<R> {
    pub got: Option<R>,
    pub note: Option<String>,
}

/// The chain: the model the user's answer asks for, else SFace with a sentence why, else off.
/// `force` (`SIFTSHOT_PEOPLE_MODEL=arcface|sface|off`) picks one step, for tests and comparisons.
pub fn chain<R>(want: Model, force: Option<&str>, mut load: impl FnMut(Model) -> Result<R>) -> Choice<R> {
    let off = |why: String| Choice { got: None, note: Some(why) };
    let want = match force {
        Some("off") => return off("People is switched off (SIFTSHOT_PEOPLE_MODEL=off).".into()),
        Some("arcface") => Model::ArcFace,
        Some("sface") => Model::SFace,
        _ => want,
    };
    match load(want) {
        Ok(r) => Choice { got: Some(r), note: None },
        Err(first) if want == Model::ArcFace && force.is_none() => match load(Model::SFace) {
            Ok(r) => Choice { got: Some(r), note: Some(format!("Using SFace: ArcFace couldn't load ({first:#}).")) },
            Err(_) => off(INSTALL.into()),
        },
        Err(_) if force.is_some() => off(format!("{} isn't installed (forced by SIFTSHOT_PEOPLE_MODEL).", want.name())),
        Err(_) => off(INSTALL.into()),
    }
}

/// The sentence when no identity model runs.
pub const INSTALL: &str = "People is off until the face recognition model is installed (Settings → Updates & components → Install).";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_falls_back_and_can_be_forced() {
        let both = |m: Model| -> Result<Model> { Ok(m) };
        let sface_only = |m: Model| -> Result<Model> { if m == Model::SFace { Ok(m) } else { bail!("missing") } };
        let none = |_: Model| -> Result<Model> { bail!("missing") };
        assert_eq!(chain(Model::ArcFace, None, both).got, Some(Model::ArcFace));
        assert_eq!(chain(Model::SFace, None, both).got, Some(Model::SFace));
        let c = chain(Model::ArcFace, None, sface_only);
        assert_eq!(c.got, Some(Model::SFace));
        assert!(c.note.unwrap().starts_with("Using SFace: ArcFace couldn't load"));
        // Someone who uses siftshot commercially never falls "up" to ArcFace.
        let c = chain(Model::SFace, None, |m: Model| -> Result<Model> {
            if m == Model::ArcFace { Ok(m) } else { bail!("no") }
        });
        assert_eq!(c.got, None);
        assert_eq!(c.note.as_deref(), Some(INSTALL));
        assert_eq!(chain(Model::ArcFace, None, none).got, None);
        // Forced steps never fall back.
        assert_eq!(chain(Model::ArcFace, Some("sface"), both).got, Some(Model::SFace));
        assert_eq!(chain(Model::SFace, Some("arcface"), both).got, Some(Model::ArcFace));
        assert!(chain(Model::SFace, Some("arcface"), sface_only).got.is_none());
        let off = chain(Model::ArcFace, Some("off"), both);
        assert!(off.got.is_none() && off.note.unwrap().contains("switched off"));
    }

    #[test]
    fn the_answer_picks_the_model() {
        let mut p = crate::config::PeopleSettings::default();
        assert_eq!(wanted(&p), Model::SFace, "not asked yet");
        p.commercial = Some(true);
        assert_eq!(wanted(&p), Model::SFace);
        p.commercial = Some(false);
        assert_eq!(wanted(&p), Model::SFace, "no licence accepted yet");
        p.arcface_terms = Some("insightface-models-2024".into());
        assert_eq!(wanted(&p), Model::ArcFace);
    }
}
