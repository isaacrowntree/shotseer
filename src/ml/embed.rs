//! The SigLIP 2 image encoder: loading it on the best engine (CUDA, DirectML, MLX, CPU) and embedding photos.

use super::*;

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
    /// Most images per model run: lowered when the accelerator fails a full batch.
    max_batch: usize,
    /// Running on an accelerator that can still fall back to the CPU.
    gpu: bool,
}

/// Images per run after the accelerator has failed a full batch (likely out of memory).
const SMALL_BATCH: usize = 4;

/// An ONNX Runtime session for the model on these execution providers (none: the CPU).
fn build_session(env: &ort::environment::Environment, eps: Vec<ort::ep::ExecutionProviderDispatch>) -> Result<Session> {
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
        .commit_from_file(model_path())
        .map_err(e)
}

/// The output holding the embedding: "embedding" (our export) or "pooler_output" (onnx-community).
fn output_name(s: &Session) -> String {
    let names: Vec<String> = s.outputs().iter().map(|o| o.name().to_string()).collect();
    names.iter().find(|n| *n == "embedding").or(names.iter().find(|n| *n == "pooler_output")).cloned().unwrap_or_else(|| names[0].clone())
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
                max_batch: usize::MAX,
                gpu: false,
            });
        }
        let env = init_runtime()?;
        let model = model_path();
        // Prefer the GPU; fall back to the CPU if the accelerator isn't usable.
        #[cfg(windows)]
        let gpu = if runtime_has_cuda() {
            ("CUDA", vec![ort::ep::CUDA::default().build().error_on_failure()])
        } else {
            use ort::ep::directml::{DeviceFilter, PerformancePreference};
            // The discrete GPU, not an integrated one that happens to drive the display.
            let dml = ort::ep::DirectML::default()
                .with_performance_preference(PerformancePreference::HighPerformance)
                .with_device_filter(DeviceFilter::Gpu);
            ("DirectML", vec![dml.build().error_on_failure()])
        };
        #[cfg(target_os = "macos")]
        let gpu = ("Core ML", vec![ort::ep::CoreML::default().build()]);
        #[cfg(all(unix, not(target_os = "macos")))]
        let gpu = ("CUDA", vec![ort::ep::CUDA::default().build().error_on_failure()]);
        if std::env::var("SHOTSEER_EP").as_deref() != Ok("cpu")
            && let Ok(session) = build_session(env, gpu.1)
        {
            return Ok(Embedder {
                output: output_name(&session),
                session: Some(session),
                #[cfg(target_os = "macos")]
                mlx: None,
                backend: Backend { name: gpu.0.into() },
                max_batch: usize::MAX,
                gpu: true,
            });
        }
        let session = build_session(env, vec![]).with_context(|| format!("loading {}", model.display()))?;
        Ok(Embedder {
            output: output_name(&session),
            session: Some(session),
            #[cfg(target_os = "macos")]
            mlx: None,
            backend: Backend { name: "CPU".into() },
            max_batch: usize::MAX,
            gpu: false,
        })
    }

    /// The accelerator failed even on small batches: carry on with the model on the CPU.
    fn fall_back_to_cpu(&mut self, why: &anyhow::Error) -> Result<()> {
        let session = build_session(init_runtime()?, vec![]).context("loading the model on the CPU")?;
        self.output = output_name(&session);
        self.session = Some(session);
        self.backend = Backend { name: format!("CPU ({} failed: {why:#})", self.backend.name) };
        self.max_batch = usize::MAX;
        self.gpu = false;
        Ok(())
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

    /// Embed photos (any kind shotseer can preview). Returns one unit vector per path (None if unreadable).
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
        let k = batch.ok.len();
        let emb = match self.run(&batch.data, k) {
            Ok(emb) => emb,
            // The accelerator failed at run time (out of video memory, a provider library that
            // only fails now): first try smaller batches on it, then the CPU.
            Err(first) if self.gpu => {
                let small = if self.max_batch > SMALL_BATCH {
                    self.max_batch = SMALL_BATCH;
                    self.run(&batch.data, k).ok()
                } else {
                    None
                };
                match small {
                    Some(emb) => emb,
                    None => {
                        self.fall_back_to_cpu(&first)?;
                        self.run(&batch.data, k)?
                    }
                }
            }
            Err(err) => return Err(err),
        };
        out = Self::unit(&emb, &batch.ok, batch.n);
        Ok(out)
    }

    /// Run the ONNX model on `k` prepared images, at most `max_batch` per run; their embeddings, row after row.
    fn run(&mut self, data: &[f32], k: usize) -> Result<Vec<f32>> {
        let Some(session) = self.session.as_mut() else { bail!("no model loaded") };
        let per = 3 * (SIZE * SIZE) as usize;
        let mut emb = Vec::with_capacity(k * DIM);
        // Only fetch the embedding (the onnx-community model also returns every patch's hidden state).
        let opts =
            ort::session::RunOptions::new().map_err(e)?.with_outputs(ort::session::OutputSelector::no_default().with(self.output.as_str()));
        for chunk in data[..k * per].chunks(self.max_batch.min(k).max(1) * per) {
            let n = chunk.len() / per;
            let input = ort::value::TensorRef::from_array_view(([n, 3, SIZE as usize, SIZE as usize], chunk)).map_err(e)?;
            let outputs = session.run_with_options(ort::inputs!["pixel_values" => input], &opts).map_err(e)?;
            let (_, rows) = outputs[self.output.as_str()].try_extract_tensor::<f32>().map_err(e)?;
            if rows.len() != n * DIM {
                bail!("the model returned {} values for {n} images", rows.len());
            }
            emb.extend_from_slice(rows);
        }
        Ok(emb)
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
            // A decoder that panics on one odd file must not take the whole index run down with it.
            let img = std::panic::catch_unwind(|| {
                crate::preview::decode(p, 1024).map(|i| crate::preview::resize(&i, SIZE, SIZE, fast_image_resize::FilterType::Bilinear))
            })
            .ok()
            .flatten()?;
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

/// A batch from frames already at the model's size: `SIZE`×`SIZE` RGB, row after row (clip frames
/// scaled by ffmpeg, `clips`). A frame of any other length is left out (None in the results).
pub fn batch_from_rgb(frames: &[Vec<u8>]) -> Batch {
    let plane = (SIZE * SIZE) as usize;
    let ok: Vec<usize> = (0..frames.len()).filter(|&i| frames[i].len() == 3 * plane).collect();
    let mut data = vec![0f32; ok.len() * 3 * plane];
    for (b, &i) in ok.iter().enumerate() {
        let d = &mut data[b * 3 * plane..(b + 1) * 3 * plane];
        for (k, px) in frames[i].as_chunks::<3>().0.iter().enumerate() {
            for c in 0..3 {
                // The same normalisation as `prepare`.
                d[c * plane + k] = px[c] as f32 / 127.5 - 1.0;
            }
        }
    }
    Batch { n: frames.len(), ok, data }
}
