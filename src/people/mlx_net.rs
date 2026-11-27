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
    Conv { w: Array, b: Array, stride: (i32, i32), pad: (i32, i32), groups: i32, out: String, input: String },
    /// x * scale + shift over the last axis (batch norm not after a conv).
    Affine { scale: Array, shift: Array, out: String, input: String },
    PRelu { slope: Array, out: String, input: String },
    Relu { out: String, input: String },
    /// Elementwise with another value or a constant.
    Binary { op: char, a: Operand, b: Operand, out: String },
    /// NHWC → NCHW, then flatten to (n, -1), as ONNX flattens NCHW.
    Flatten { out: String, input: String },
    /// x @ wᵀ + b.
    Gemm { w: Array, b: Option<Array>, out: String, input: String },
    Alias { out: String, input: String },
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
                    (out, match b {
                        Some(b) => y.add(b).map_err(e)?,
                        None => y,
                    })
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
