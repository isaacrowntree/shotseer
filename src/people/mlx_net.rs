//! A face-identity model's ONNX graph run on the Apple GPU through MLX (macOS).
//!
//! The identity models are plain convolutional networks (SFace: a MobileFaceNet; ArcFace: an
//! IResNet), so a small interpreter over the ONNX nodes runs them: Conv, BatchNormalization,
//! PRelu/Relu, Add/Sub/Mul, Flatten, Gemm, Dropout/Identity. Activations stay NHWC (MLX's
//! layout); batch normalisation after a convolution is folded into its weights at load time.
//! Measured against ONNX Runtime on the same crops: docs/research/people.md.

use super::onnxpb::{self, Graph, Node, Tensor};
use anyhow::{Context, Result, anyhow, bail};
use mlx_rs::{Array, Dtype};
use std::collections::HashMap;
use std::path::Path;

fn e<E: std::fmt::Debug>(x: E) -> anyhow::Error {
    anyhow!("mlx: {x:?}")
}

/// One prepared step.
enum Step {
    /// NHWC convolution with folded bias; weights OHWI.
    Conv {
        w: Array,
        b: Array,
        stride: (i32, i32),
        pad: (i32, i32),
        groups: i32,
        out: String,
        input: String,
    },
    /// x * scale + shift over the last axis (batch norm not after a conv).
    Affine {
        scale: Array,
        shift: Array,
        out: String,
        input: String,
    },
    PRelu {
        slope: Array,
        out: String,
        input: String,
    },
    Relu {
        out: String,
        input: String,
    },
    /// Elementwise with another value or a constant.
    Binary {
        op: char,
        a: Operand,
        b: Operand,
        out: String,
    },
    /// NHWC → NCHW, then flatten to (n, -1), as ONNX flattens NCHW.
    Flatten {
        out: String,
        input: String,
    },
    /// x @ wᵀ + b.
    Gemm {
        w: Array,
        b: Option<Array>,
        out: String,
        input: String,
    },
    Alias {
        out: String,
        input: String,
    },
}

enum Operand {
    Value(String),
    Const(Array),
}

pub struct Net {
    steps: Vec<Step>,
    input: String,
    output: String,
    dtype: Dtype,
}

fn arr(t: &Tensor) -> Array {
    let dims: Vec<i32> = t.dims.iter().map(|&d| d as i32).collect();
    Array::from_slice(&t.data, &dims)
}

fn vec1(v: &[f32]) -> Array {
    Array::from_slice(v, &[v.len() as i32])
}

impl Net {
    /// Load an ONNX identity model. `half`: run in fp16 (faster; checked against fp32 in tests).
    pub fn load(path: &Path, half: bool) -> Result<Net> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let g = onnxpb::parse(&bytes).with_context(|| format!("parsing {}", path.display()))?;
        Self::from_graph(g, if half { Dtype::Float16 } else { Dtype::Float32 })
    }

    pub fn from_graph(g: Graph, dtype: Dtype) -> Result<Net> {
        let input = g.inputs.first().cloned().ok_or_else(|| anyhow!("the model has no input"))?;
        let output = g.outputs.first().cloned().ok_or_else(|| anyhow!("the model has no output"))?;
        // How many nodes read each value (a conv's output can only absorb a BN that's its sole reader).
        let mut readers: HashMap<&str, usize> = HashMap::new();
        for n in &g.nodes {
            for i in &n.inputs {
                *readers.entry(i.as_str()).or_default() += 1;
            }
        }
        let w = |n: &Node, k: usize| -> Result<&Tensor> {
            let name = n.inputs.get(k).ok_or_else(|| anyhow!("{} is missing input {k}", n.op))?;
            g.weights.get(name).ok_or_else(|| anyhow!("{}: {name} isn't a weight", n.op))
        };
        let cast = |a: Array| a.as_dtype(dtype).map_err(e);
        let mut steps: Vec<Step> = Vec::new();
        let mut k = 0;
        while k < g.nodes.len() {
            let n = &g.nodes[k];
            let out = n.outputs.first().cloned().unwrap_or_default();
            let input = n.inputs.first().cloned().unwrap_or_default();
            match n.op.as_str() {
                "Conv" => {
                    let wt = w(n, 0 + 1)?;
                    let (co, ci, kh, kw) = match wt.dims[..] {
                        [a, b, c, d] => (a as usize, b as usize, c as usize, d as usize),
                        _ => bail!("Conv weights of shape {:?}", wt.dims),
                    };
                    let mut weight = wt.data.clone();
                    let mut bias = match n.inputs.get(2) {
                        Some(b) => g.weights.get(b).ok_or_else(|| anyhow!("Conv bias {b} isn't a weight"))?.data.clone(),
                        None => vec![0.0; co],
                    };
                    let pads = n.ints("pads").unwrap_or(&[0, 0, 0, 0]);
                    if pads.len() == 4 && (pads[0] != pads[2] || pads[1] != pads[3]) {
                        bail!("asymmetric Conv padding {pads:?}");
                    }
                    if n.ints("dilations").is_some_and(|d| d.iter().any(|&x| x != 1)) {
                        bail!("dilated Conv");
                    }
                    let st = n.ints("strides").unwrap_or(&[1, 1]);
                    let mut out_name = out.clone();
                    // Fold a following BatchNormalization that only this conv feeds.
                    if let Some(bn) = g.nodes.get(k + 1)
                        && bn.op == "BatchNormalization"
                        && bn.inputs.first() == Some(&out)
                        && readers.get(out.as_str()) == Some(&1)
                    {
                        let (gamma, beta, mean, var) = (&w(bn, 1)?.data, &w(bn, 2)?.data, &w(bn, 3)?.data, &w(bn, 4)?.data);
                        let eps = bn.float("epsilon").unwrap_or(1e-5);
                        for o in 0..co {
                            let s = gamma[o] / (var[o] + eps).sqrt();
                            for v in &mut weight[o * ci * kh * kw..(o + 1) * ci * kh * kw] {
                                *v *= s;
                            }
                            bias[o] = (bias[o] - mean[o]) * s + beta[o];
                        }
                        out_name = bn.outputs[0].clone();
                        k += 1;
                    }
                    let wa = Array::from_slice(&weight, &[co as i32, ci as i32, kh as i32, kw as i32])
                        .transpose_axes(&[0, 2, 3, 1])
                        .map_err(e)?;
                    steps.push(Step::Conv {
                        w: cast(wa)?,
                        b: cast(vec1(&bias))?,
                        stride: (st[0] as i32, st[1] as i32),
                        pad: (pads.first().copied().unwrap_or(0) as i32, pads.get(1).copied().unwrap_or(0) as i32),
                        groups: n.int("group").unwrap_or(1) as i32,
                        out: out_name,
                        input,
                    });
                }
                "BatchNormalization" => {
                    let (gamma, beta, mean, var) = (&w(n, 1)?.data, &w(n, 2)?.data, &w(n, 3)?.data, &w(n, 4)?.data);
                    let eps = n.float("epsilon").unwrap_or(1e-5);
                    let scale: Vec<f32> = (0..gamma.len()).map(|c| gamma[c] / (var[c] + eps).sqrt()).collect();
                    let shift: Vec<f32> = (0..gamma.len()).map(|c| beta[c] - mean[c] * scale[c]).collect();
                    steps.push(Step::Affine { scale: cast(vec1(&scale))?, shift: cast(vec1(&shift))?, out, input });
                }
                "PRelu" => {
                    // Slopes are stored (C, 1, 1) or (C): per channel, the last axis here.
                    let s = &w(n, 1)?.data;
                    steps.push(Step::PRelu { slope: cast(vec1(s))?, out, input });
                }
                "Relu" => steps.push(Step::Relu { out, input }),
                "Add" | "Sub" | "Mul" => {
                    let operand = |name: &String| -> Result<Operand> {
                        Ok(match g.weights.get(name) {
                            // Constants: scalars, or per channel ((1, C, 1, 1) → C, the last axis).
                            Some(t) => Operand::Const(cast(vec1(&t.data))?),
                            None => Operand::Value(name.clone()),
                        })
                    };
                    let op = match n.op.as_str() {
                        "Add" => '+',
                        "Sub" => '-',
                        _ => '*',
                    };
                    steps.push(Step::Binary { op, a: operand(&n.inputs[0])?, b: operand(&n.inputs[1])?, out });
                }
                "Flatten" => steps.push(Step::Flatten { out, input }),
                "Gemm" => {
                    if n.int("transA").unwrap_or(0) != 0 || n.int("transB").unwrap_or(0) != 1 {
                        bail!("Gemm without transB");
                    }
                    if n.float("alpha").unwrap_or(1.0) != 1.0 || n.float("beta").unwrap_or(1.0) != 1.0 {
                        bail!("scaled Gemm");
                    }
                    let wt = w(n, 1)?;
                    let b = match n.inputs.get(2) {
                        Some(b) => Some(cast(vec1(&g.weights.get(b).ok_or_else(|| anyhow!("Gemm bias {b}"))?.data))?),
                        None => None,
                    };
                    steps.push(Step::Gemm { w: cast(arr(wt).t())?, b, out, input });
                }
                "Dropout" | "Identity" => steps.push(Step::Alias { out, input }),
                op => bail!("the identity model uses {op}, which siftshot's MLX route doesn't run"),
            }
            k += 1;
        }
        let net = Net { steps, input, output, dtype };
        let all: Vec<&Array> = net
            .steps
            .iter()
            .flat_map(|s| match s {
                Step::Conv { w, b, .. } => vec![w, b],
                Step::Affine { scale, shift, .. } => vec![scale, shift],
                Step::PRelu { slope, .. } => vec![slope],
                Step::Gemm { w, b, .. } => std::iter::once(w).chain(b.as_ref()).collect(),
                _ => vec![],
            })
            .collect();
        mlx_rs::transforms::eval(all).map_err(e)?;
        Ok(net)
    }

    /// Run on `n` images laid out (n, 112, 112, 3) as the model's raw input values; returns the
    /// output rows (n × dim, f32).
    pub fn run(&self, data: &[f32], n: usize, side: usize) -> Result<Vec<f32>> {
        let x = Array::from_slice(data, &[n as i32, side as i32, side as i32, 3]).as_dtype(self.dtype).map_err(e)?;
        let mut vals: HashMap<&str, Array> = HashMap::new();
        vals.insert(self.input.as_str(), x);
        let get = |vals: &HashMap<&str, Array>, k: &str| vals.get(k).cloned().ok_or_else(|| anyhow!("value {k} isn't computed"));
        for s in &self.steps {
            let (out, v) = match s {
                Step::Conv { w, b, stride, pad, groups, out, input } => {
                    let y = mlx_rs::ops::conv2d(get(&vals, input)?, w, *stride, *pad, None, *groups).map_err(e)?;
                    (out, y.add(b).map_err(e)?)
                }
                Step::Affine { scale, shift, out, input } => (out, get(&vals, input)?.multiply(scale).map_err(e)?.add(shift).map_err(e)?),
                Step::PRelu { slope, out, input } => {
                    let x = get(&vals, input)?;
                    let neg = mlx_rs::ops::minimum(&x, Array::from_f32(0.0)).map_err(e)?.multiply(slope).map_err(e)?;
                    (out, mlx_rs::ops::maximum(&x, Array::from_f32(0.0)).map_err(e)?.add(&neg).map_err(e)?)
                }
                Step::Relu { out, input } => (out, mlx_rs::ops::maximum(get(&vals, input)?, Array::from_f32(0.0)).map_err(e)?),
                Step::Binary { op, a, b, out } => {
                    let val = |o: &Operand| -> Result<Array> {
                        match o {
                            Operand::Value(k) => get(&vals, k),
                            Operand::Const(c) => Ok(c.clone()),
                        }
                    };
                    let (a, b) = (val(a)?, val(b)?);
                    let y = match op {
                        '+' => a.add(&b),
                        '-' => a.subtract(&b),
                        _ => a.multiply(&b),
                    }
                    .map_err(e)?;
                    (out, y)
                }
                Step::Flatten { out, input } => {
                    let x = get(&vals, input)?;
                    let x = if x.ndim() == 4 { x.transpose_axes(&[0, 3, 1, 2]).map_err(e)? } else { x };
                    (out, x.reshape(&[n as i32, -1]).map_err(e)?)
                }
                Step::Gemm { w, b, out, input } => {
                    let y = get(&vals, input)?.matmul(w).map_err(e)?;
                    (
                        out,
                        match b {
                            Some(b) => y.add(b).map_err(e)?,
                            None => y,
                        },
                    )
                }
                Step::Alias { out, input } => (out, get(&vals, input)?),
            };
            vals.insert(out.as_str(), v);
        }
        let y = get(&vals, &self.output)?.as_dtype(Dtype::Float32).map_err(e)?;
        y.eval().map_err(e)?;
        Ok(y.as_slice::<f32>().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::super::onnxpb::tests::{bytes, int, ints, node, tensor};
    use super::*;

    fn vals(n: usize, seed: u32) -> Vec<f32> {
        (0..n).map(|k| (((k as u32).wrapping_mul(2654435761u32) ^ seed) % 1000) as f32 / 500.0 - 1.0).collect()
    }

    /// NCHW convolution, the plain way.
    #[allow(clippy::too_many_arguments)]
    fn conv(
        x: &[f32],
        c: usize,
        h: usize,
        w: &[f32],
        b: &[f32],
        co: usize,
        k: usize,
        stride: usize,
        pad: usize,
        groups: usize,
    ) -> (Vec<f32>, usize) {
        let oh = (h + 2 * pad - k) / stride + 1;
        let cig = c / groups;
        let cog = co / groups;
        let mut y = vec![0f32; co * oh * oh];
        for o in 0..co {
            let g = o / cog;
            for i in 0..oh {
                for j in 0..oh {
                    let mut s = b[o];
                    for ci in 0..cig {
                        for ky in 0..k {
                            for kx in 0..k {
                                let (yy, xx) = ((i * stride + ky) as i64 - pad as i64, (j * stride + kx) as i64 - pad as i64);
                                if yy < 0 || xx < 0 || yy >= h as i64 || xx >= h as i64 {
                                    continue;
                                }
                                s += x[(g * cig + ci) * h * h + yy as usize * h + xx as usize] * w[((o * cig + ci) * k + ky) * k + kx];
                            }
                        }
                    }
                    y[o * oh * oh + i * oh + j] = s;
                }
            }
        }
        (y, oh)
    }

    /// A small graph with every op the identity models use (conv + folded batch norm, PReLU,
    /// depthwise conv, a residual add, flatten, gemm) gives what a plain implementation gives.
    #[test]
    fn interpreter_matches_a_plain_implementation() {
        let (w1, b1) = (vals(3 * 3 * 9, 1), vals(3, 2));
        let (gamma, beta, mean, var) = (vals(3, 3), vals(3, 4), vals(3, 5), vals(3, 6).iter().map(|v| v.abs() + 0.5).collect::<Vec<_>>());
        let slope = vals(3, 7);
        let (w2, b2) = (vals(3 * 9, 8), vals(3, 9));
        let (w3, b3) = (vals(9, 10), vals(3, 11));
        let (wg, bg) = (vals(4 * 12, 12), vals(4, 13));
        let mut g = vec![];
        for (n, d, v) in [
            ("w1", vec![3, 3, 3, 3], &w1),
            ("b1", vec![3], &b1),
            ("g", vec![3], &gamma),
            ("be", vec![3], &beta),
            ("m", vec![3], &mean),
            ("v", vec![3], &var),
            ("s", vec![3, 1, 1], &slope),
            ("w2", vec![3, 1, 3, 3], &w2),
            ("b2", vec![3], &b2),
            ("w3", vec![3, 3, 1, 1], &w3),
            ("b3", vec![3], &b3),
            ("wg", vec![4, 12], &wg),
            ("bg", vec![4], &bg),
        ] {
            bytes(5, &tensor(n, &d, v), &mut g);
        }
        let p1 = ints("pads", &[1, 1, 1, 1]);
        for n in [
            node("Conv", &["x", "w1", "b1"], "y1", &[p1.clone(), ints("strides", &[1, 1])]),
            node("BatchNormalization", &["y1", "g", "be", "m", "v"], "y2", &[]),
            node("PRelu", &["y2", "s"], "y3", &[]),
            node("Conv", &["y3", "w2", "b2"], "y4", &[p1, ints("strides", &[2, 2]), int("group", 3)]),
            node("Conv", &["y3", "w3", "b3"], "y5", &[ints("strides", &[2, 2])]),
            node("Add", &["y4", "y5"], "y6", &[]),
            node("Flatten", &["y6"], "y7", &[]),
            node("Gemm", &["y7", "wg", "bg"], "out", &[int("transB", 1)]),
        ] {
            bytes(1, &n, &mut g);
        }
        let mut vi = vec![];
        bytes(1, b"x", &mut vi);
        bytes(11, &vi, &mut g);
        let mut vo = vec![];
        bytes(1, b"out", &mut vo);
        bytes(12, &vo, &mut g);
        let mut m = vec![];
        bytes(7, &g, &mut m);
        let net = Net::from_graph(onnxpb::parse(&m).unwrap(), Dtype::Float32).unwrap();
        // Two 4×4 RGB images, NCHW for the reference and NHWC for the net.
        let x = vals(2 * 3 * 16, 14);
        let mut nhwc = vec![0f32; x.len()];
        for b in 0..2 {
            for c in 0..3 {
                for i in 0..16 {
                    nhwc[b * 48 + i * 3 + c] = x[b * 48 + c * 16 + i];
                }
            }
        }
        let got = net.run(&nhwc, 2, 4).unwrap();
        for b in 0..2 {
            let (y1, _) = conv(&x[b * 48..(b + 1) * 48], 3, 4, &w1, &b1, 3, 3, 1, 1, 1);
            let y3: Vec<f32> = y1
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let c = i / 16;
                    let n = (v - mean[c]) / (var[c] + 1e-5).sqrt() * gamma[c] + beta[c];
                    if n < 0.0 { n * slope[c] } else { n }
                })
                .collect();
            let (y4, _) = conv(&y3, 3, 4, &w2, &b2, 3, 3, 2, 1, 3);
            let (y5, _) = conv(&y3, 3, 4, &w3, &b3, 3, 1, 2, 0, 1);
            let y6: Vec<f32> = y4.iter().zip(&y5).map(|(a, b)| a + b).collect();
            for o in 0..4 {
                let want = bg[o] + (0..12).map(|k| y6[k] * wg[o * 12 + k]).sum::<f32>();
                assert!((got[b * 4 + o] - want).abs() < 1e-3, "image {b} output {o}: {} vs {want}", got[b * 4 + o]);
            }
        }
    }
}
