//! SigLIP 2 image and text encoders on Apple Silicon through MLX (Apple's ML framework, on the GPU).
//!
//! Measured on an M3 Pro (2026-11-21, docs/adr/0004): MLX ~24 images/s, ONNX Runtime ~2.3/s
//! (its Core ML backend falls back to the CPU for this model), and Core ML conversion of the
//! model fails. So on a Mac the model runs here, from Google's original weights: the vision
//! half of `google/siglip2-base-patch16-512`'s `model.safetensors` (see `components`).
//!
//! The maths is the reference SigLIP vision tower: 16×16 patches → 12 pre-norm transformer
//! layers (12 heads, GELU-tanh MLP) → post-LayerNorm → attention-pooling head with a learned
//! probe. Output matches the PyTorch/ONNX model (cosine > 0.9999).

use anyhow::{Context, Result, anyhow};
use mlx_rs::{Array, Dtype, fast, nn};
use std::collections::HashMap;
use std::path::Path;

const D: i32 = 768;
const HEADS: i32 = 12;
const HD: i32 = D / HEADS;
const LAYERS: usize = 12;
const PATCH: i32 = 16;
const GRID: i32 = 512 / PATCH;
const EPS: f32 = 1e-6;

pub struct Siglip {
    w: HashMap<String, Array>,
}

fn e<E: std::fmt::Debug>(x: E) -> anyhow::Error {
    anyhow!("mlx: {x:?}")
}

impl Siglip {
    /// Load `vision_model.*` weights (any float type) and lay them out for fast fp16 inference.
    pub fn load(path: &Path) -> Result<Siglip> {
        let raw = Array::load_safetensors(path).map_err(e).with_context(|| format!("loading {}", path.display()))?;
        let mut w: HashMap<String, Array> = HashMap::new();
        let get = |k: &str| raw.get(&format!("vision_model.{k}")).cloned().ok_or_else(|| anyhow!("weights missing {k}"));
        let f16 = |a: &Array| a.as_dtype(Dtype::Float16).map_err(e);
        // Linear layers as (in, out) so x @ W needs no transpose per call.
        let lin = |w: &mut HashMap<String, Array>, name: &str, weight: Array, bias: Array| -> Result<()> {
            w.insert(format!("{name}.w"), f16(&weight.t())?);
            w.insert(format!("{name}.b"), f16(&bias)?);
            Ok(())
        };
        // Patch embedding: conv(16×16, stride 16) == linear on flattened (c, ky, kx) patches.
        let pw = get("embeddings.patch_embedding.weight")?.reshape(&[D, 3 * PATCH * PATCH]).map_err(e)?;
        lin(&mut w, "patch", pw, get("embeddings.patch_embedding.bias")?.clone())?;
        w.insert("pos".into(), f16(&get("embeddings.position_embedding.weight")?)?);
        load_layers(&mut w, &get)?;
        for n in ["post_layernorm", "head.layernorm"] {
            w.insert(format!("{n}.w"), f16(&get(&format!("{n}.weight"))?)?);
            w.insert(format!("{n}.b"), f16(&get(&format!("{n}.bias"))?)?);
        }
        // Pooling head: one multi-head attention with packed q/k/v projections.
        let ipw = get("head.attention.in_proj_weight")?;
        let ipb = get("head.attention.in_proj_bias")?;
        let ws = ipw.split_equal(3, 0).map_err(e)?;
        let bs = ipb.split_equal(3, 0).map_err(e)?;
        for (k, n) in ["q", "k", "v"].iter().enumerate() {
            lin(&mut w, &format!("head.{n}"), ws[k].clone(), bs[k].clone())?;
        }
        lin(&mut w, "head.out", get("head.attention.out_proj.weight")?.clone(), get("head.attention.out_proj.bias")?.clone())?;
        lin(&mut w, "head.fc1", get("head.mlp.fc1.weight")?.clone(), get("head.mlp.fc1.bias")?.clone())?;
        lin(&mut w, "head.fc2", get("head.mlp.fc2.weight")?.clone(), get("head.mlp.fc2.bias")?.clone())?;
        w.insert("probe".into(), f16(&get("head.probe")?)?);
        let all: Vec<&Array> = w.values().collect();
        mlx_rs::transforms::eval(all).map_err(e)?;
        Ok(Siglip { w })
    }

    /// The 12 pre-norm transformer layers, shared by both towers.
    fn layers(&self, mut x: Array, bi: i32, n: i32) -> Result<Array> {
        for i in 0..LAYERS {
            let h = self.norm(&x, &format!("{i}.layer_norm1"))?;
            let q = Self::heads(&self.linear(&h, &format!("{i}.self_attn.q_proj"))?, bi, n)?;
            let k = Self::heads(&self.linear(&h, &format!("{i}.self_attn.k_proj"))?, bi, n)?;
            let v = Self::heads(&self.linear(&h, &format!("{i}.self_attn.v_proj"))?, bi, n)?;
            let a = Self::attend(&q, &k, &v, bi, n)?;
            x = x.add(&self.linear(&a, &format!("{i}.self_attn.out_proj"))?).map_err(e)?;
            let h = self.norm(&x, &format!("{i}.layer_norm2"))?;
            let m = nn::gelu_approximate(self.linear(&h, &format!("{i}.mlp.fc1"))?).map_err(e)?;
            x = x.add(&self.linear(&m, &format!("{i}.mlp.fc2"))?).map_err(e)?;
        }
        Ok(x)
    }

    fn p(&self, k: &str) -> &Array {
        &self.w[k]
    }

    fn linear(&self, x: &Array, name: &str) -> Result<Array> {
        x.matmul(self.p(&format!("{name}.w"))).map_err(e)?.add(self.p(&format!("{name}.b"))).map_err(e)
    }

    fn norm(&self, x: &Array, name: &str) -> Result<Array> {
        fast::layer_norm(x, self.p(&format!("{name}.w")), self.p(&format!("{name}.b")), EPS).map_err(e)
    }

    /// (b, n, D) → (b, heads, n, hd)
    fn heads(x: &Array, b: i32, n: i32) -> Result<Array> {
        x.reshape(&[b, n, HEADS, HD]).map_err(e)?.transpose_axes(&[0, 2, 1, 3]).map_err(e)
    }

    fn attend(q: &Array, k: &Array, v: &Array, b: i32, n: i32) -> Result<Array> {
        let o = fast::scaled_dot_product_attention(
            q,
            k,
            v,
            (HD as f32).powf(-0.5),
            None::<fast::ScaledDotProductAttentionMask>,
            None::<&Array>,
        )
        .map_err(e)?;
        o.transpose_axes(&[0, 2, 1, 3]).map_err(e)?.reshape(&[b, n, D]).map_err(e)
    }

    /// Embed a batch laid out as (b, 3, 512, 512) f32, normalised to −1…1. Returns b × 768.
    pub fn embed(&self, data: &[f32], b: usize) -> Result<Vec<f32>> {
        let bi = b as i32;
        let n = GRID * GRID;
        let x = Array::from_slice(data, &[bi, 3, 512, 512]).as_dtype(Dtype::Float16).map_err(e)?;
        // Patches in (gy, gx) order, each flattened as (c, ky, kx) like the conv weight.
        let x = x
            .reshape(&[bi, 3, GRID, PATCH, GRID, PATCH])
            .map_err(e)?
            .transpose_axes(&[0, 2, 4, 1, 3, 5])
            .map_err(e)?
            .reshape(&[bi, n, 3 * PATCH * PATCH])
            .map_err(e)?;
        let x = self.linear(&x, "patch")?.add(self.p("pos")).map_err(e)?;
        let x = self.layers(x, bi, n)?;
        let x = self.norm(&x, "post_layernorm")?;
        // Attention pooling: the learned probe attends over all patches.
        let probe = mlx_rs::ops::broadcast_to(self.p("probe"), &[bi, 1, D]).map_err(e)?;
        let q = Self::heads(&self.linear(&probe, "head.q")?, bi, 1)?;
        let k = Self::heads(&self.linear(&x, "head.k")?, bi, n)?;
        let v = Self::heads(&self.linear(&x, "head.v")?, bi, n)?;
        let o = self.linear(&Self::attend(&q, &k, &v, bi, 1)?, "head.out")?;
        let m = self.linear(&nn::gelu_approximate(self.linear(&self.norm(&o, "head.layernorm")?, "head.fc1")?).map_err(e)?, "head.fc2")?;
        let out = o.add(&m).map_err(e)?.reshape(&[bi, D]).map_err(e)?.as_dtype(Dtype::Float32).map_err(e)?;
        out.eval().map_err(e)?;
        Ok(out.as_slice::<f32>().to_vec())
    }
}

/// The encoder layers' weights (`encoder.layers.N.…` under the tower's prefix) as (in, out) fp16.
fn load_layers(w: &mut HashMap<String, Array>, get: &dyn Fn(&str) -> Result<Array>) -> Result<()> {
    for i in 0..LAYERS {
        let p = format!("encoder.layers.{i}");
        for n in ["self_attn.q_proj", "self_attn.k_proj", "self_attn.v_proj", "self_attn.out_proj", "mlp.fc1", "mlp.fc2"] {
            let (wt, b) = (get(&format!("{p}.{n}.weight"))?, get(&format!("{p}.{n}.bias"))?);
            let wt = wt.t();
            w.insert(format!("{i}.{n}.w"), wt.as_dtype(Dtype::Float16).map_err(e)?);
            w.insert(format!("{i}.{n}.b"), b.as_dtype(Dtype::Float16).map_err(e)?);
        }
        for n in ["layer_norm1", "layer_norm2"] {
            w.insert(format!("{i}.{n}.w"), get(&format!("{p}.{n}.weight"))?.as_dtype(Dtype::Float16).map_err(e)?);
            w.insert(format!("{i}.{n}.b"), get(&format!("{p}.{n}.bias"))?.as_dtype(Dtype::Float16).map_err(e)?);
        }
    }
    Ok(())
}

/// The text tower: token + position embeddings → the same 12 layers → final LayerNorm → the last
/// position (SigLIP pools there; inputs are padded to 64) → a linear head.
pub struct SiglipText(Siglip);

/// Positions the text tower reads.
const TEXT_LEN: i32 = 64;

impl SiglipText {
    /// Load `text_model.*` weights (any float type).
    pub fn load(path: &Path) -> Result<SiglipText> {
        let raw = Array::load_safetensors(path).map_err(e).with_context(|| format!("loading {}", path.display()))?;
        let mut w: HashMap<String, Array> = HashMap::new();
        let get = |k: &str| raw.get(&format!("text_model.{k}")).cloned().ok_or_else(|| anyhow!("weights missing {k}"));
        let f16 = |a: &Array| a.as_dtype(Dtype::Float16).map_err(e);
        w.insert("tok".into(), f16(&get("embeddings.token_embedding.weight")?)?);
        w.insert("pos".into(), f16(&get("embeddings.position_embedding.weight")?)?);
        load_layers(&mut w, &get)?;
        w.insert("final.w".into(), f16(&get("final_layer_norm.weight")?)?);
        w.insert("final.b".into(), f16(&get("final_layer_norm.bias")?)?);
        w.insert("head.w".into(), f16(&get("head.weight")?.t())?);
        w.insert("head.b".into(), f16(&get("head.bias")?)?);
        let all: Vec<&Array> = w.values().collect();
        mlx_rs::transforms::eval(all).map_err(e)?;
        Ok(SiglipText(Siglip { w }))
    }

    /// Embed `b` inputs of 64 token ids each. Returns b × 768 (not normalised).
    pub fn embed(&self, ids: &[i32], b: usize) -> Result<Vec<f32>> {
        let m = &self.0;
        let bi = b as i32;
        let idx = Array::from_slice(ids, &[bi, TEXT_LEN]);
        let x = m.p("tok").take_axis(&idx, 0).map_err(e)?.add(m.p("pos")).map_err(e)?;
        let x = m.layers(x, bi, TEXT_LEN)?;
        let x = m.norm(&x, "final")?;
        let last = Array::from_slice(&[TEXT_LEN - 1], &[1]);
        let x = x.take_axis(&last, 1).map_err(e)?.reshape(&[bi, D]).map_err(e)?;
        let out = m.linear(&x, "head")?.as_dtype(Dtype::Float32).map_err(e)?;
        out.eval().map_err(e)?;
        Ok(out.as_slice::<f32>().to_vec())
    }
}
