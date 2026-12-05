//! Just enough of the ONNX file format (protobuf) to run a face-identity model's graph on MLX:
//! the nodes in order, their attributes, and the float weights. Anything else in the file is
//! skipped. Follows `onnx.proto` (ModelProto 7 = graph; GraphProto 1 = node, 5 = initializer,
//! 11 = input, 12 = output; NodeProto, AttributeProto and TensorProto field numbers below).

use anyhow::{Result, anyhow, bail};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Attr {
    Int(i64),
    Float(f32),
    Ints(Vec<i64>),
    Floats(Vec<f32>),
    Other,
}

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub op: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub attrs: HashMap<String, Attr>,
}

impl Node {
    pub fn ints(&self, k: &str) -> Option<&[i64]> {
        match self.attrs.get(k) {
            Some(Attr::Ints(v)) => Some(v),
            _ => None,
        }
    }
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] // read by MLX (mlx_net), a Mac's route
    pub fn int(&self, k: &str) -> Option<i64> {
        match self.attrs.get(k) {
            Some(Attr::Int(v)) => Some(*v),
            _ => None,
        }
    }
    pub fn float(&self, k: &str) -> Option<f32> {
        match self.attrs.get(k) {
            Some(Attr::Float(v)) => Some(*v),
            _ => None,
        }
    }
}

/// A constant tensor: its shape and values (floats; int64 tensors such as Reshape's shape are
/// converted).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tensor {
    pub dims: Vec<i64>,
    pub data: Vec<f32>,
}

#[derive(Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub weights: HashMap<String, Tensor>,
    /// Graph inputs that aren't weights (the picture), and outputs.
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b, i: 0 }
    }
    fn done(&self) -> bool {
        self.i >= self.b.len()
    }
    fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.b.get(self.i).ok_or_else(|| anyhow!("truncated varint"))?;
            self.i += 1;
            v |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(v);
            }
        }
        bail!("varint too long")
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.i.checked_add(n).filter(|&e| e <= self.b.len()).ok_or_else(|| anyhow!("truncated field"))?;
        let s = &self.b[self.i..end];
        self.i = end;
        Ok(s)
    }
    /// The next field: (number, value).
    fn field(&mut self) -> Result<(u32, Value<'a>)> {
        let key = self.varint()?;
        let (num, wire) = ((key >> 3) as u32, key & 7);
        let v = match wire {
            0 => Value::Varint(self.varint()?),
            1 => {
                self.bytes(8)?;
                Value::Fixed64
            }
            2 => {
                let n = self.varint()? as usize;
                Value::Bytes(self.bytes(n)?)
            }
            5 => Value::Fixed32(u32::from_le_bytes(self.bytes(4)?.try_into()?)),
            w => bail!("unsupported protobuf wire type {w}"),
        };
        Ok((num, v))
    }
}

enum Value<'a> {
    Varint(u64),
    Fixed64,
    Fixed32(u32),
    Bytes(&'a [u8]),
}

impl<'a> Value<'a> {
    fn bytes(&self) -> Result<&'a [u8]> {
        match self {
            Value::Bytes(b) => Ok(b),
            _ => bail!("expected a length-delimited field"),
        }
    }
    fn string(&self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
}

/// Repeated int64 values, packed or one per field.
fn push_ints(v: &Value, out: &mut Vec<i64>) -> Result<()> {
    match v {
        Value::Varint(x) => out.push(*x as i64),
        Value::Bytes(b) => {
            let mut r = Reader::new(b);
            while !r.done() {
                out.push(r.varint()? as i64);
            }
        }
        _ => bail!("bad int64 list"),
    }
    Ok(())
}

/// Repeated floats, packed or one per field.
fn push_floats(v: &Value, out: &mut Vec<f32>) -> Result<()> {
    match v {
        Value::Fixed32(x) => out.push(f32::from_bits(*x)),
        Value::Bytes(b) => out.extend(b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c))),
        _ => bail!("bad float list"),
    }
    Ok(())
}

fn tensor(b: &[u8]) -> Result<(String, Tensor)> {
    let mut r = Reader::new(b);
    let (mut name, mut dims, mut dtype, mut floats, mut ints, mut raw) = (String::new(), vec![], 1u64, vec![], vec![], None);
    while !r.done() {
        let (n, v) = r.field()?;
        match n {
            1 => push_ints(&v, &mut dims)?,
            2 => {
                if let Value::Varint(t) = v {
                    dtype = t
                }
            }
            4 => push_floats(&v, &mut floats)?,
            7 => push_ints(&v, &mut ints)?,
            8 => name = v.string()?,
            9 => raw = Some(v.bytes()?),
            13 => bail!("{name}: weights in an external file aren't supported"),
            _ => {}
        }
    }
    let data: Vec<f32> = match (dtype, raw) {
        (1, Some(raw)) => raw.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect(),
        (1, None) => floats,
        (7, Some(raw)) => raw.as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c) as f32).collect(),
        (7, None) => ints.iter().map(|&x| x as f32).collect(),
        (10, Some(raw)) => raw.as_chunks::<2>().0.iter().map(|c| f16_to_f32(u16::from_le_bytes(*c))).collect(),
        (t, _) => bail!("{name}: tensor type {t} isn't supported"),
    };
    // Untrusted dims: negative or overflowing shapes are refused, never wrapped.
    let want = dims.iter().try_fold(1usize, |n, &d| usize::try_from(d).ok().and_then(|d| n.checked_mul(d)));
    if want != Some(data.len()) {
        bail!("{name}: {} values for shape {dims:?}", data.len());
    }
    Ok((name, Tensor { dims, data }))
}

fn f16_to_f32(h: u16) -> f32 {
    let (s, e, m) = ((h >> 15) as u32, ((h >> 10) & 0x1f) as u32, (h & 0x3ff) as u32);
    let bits = match (e, m) {
        (0, 0) => s << 31,
        (0, m) => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut m = m;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            (s << 31) | (e << 23) | ((m & 0x3ff) << 13)
        }
        (31, m) => (s << 31) | (0xff << 23) | (m << 13),
        (e, m) => (s << 31) | ((e + 127 - 15) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

fn attribute(b: &[u8]) -> Result<(String, Attr)> {
    let mut r = Reader::new(b);
    let (mut name, mut f, mut i, mut ints, mut floats, mut kind) = (String::new(), None, None, vec![], vec![], 0u64);
    while !r.done() {
        let (n, v) = r.field()?;
        match n {
            1 => name = v.string()?,
            2 => {
                if let Value::Fixed32(x) = v {
                    f = Some(f32::from_bits(x))
                }
            }
            3 => {
                if let Value::Varint(x) = v {
                    i = Some(x as i64)
                }
            }
            7 => push_floats(&v, &mut floats)?,
            8 => push_ints(&v, &mut ints)?,
            20 => {
                if let Value::Varint(x) = v {
                    kind = x
                }
            }
            _ => {}
        }
    }
    // AttributeType: 1 FLOAT, 2 INT, 6 FLOATS, 7 INTS.
    let a = match kind {
        1 => Attr::Float(f.unwrap_or(0.0)),
        2 => Attr::Int(i.unwrap_or(0)),
        6 => Attr::Floats(floats),
        7 => Attr::Ints(ints),
        _ => Attr::Other,
    };
    Ok((name, a))
}

fn node(b: &[u8]) -> Result<Node> {
    let mut r = Reader::new(b);
    let mut nd = Node::default();
    while !r.done() {
        let (n, v) = r.field()?;
        match n {
            1 => nd.inputs.push(v.string()?),
            2 => nd.outputs.push(v.string()?),
            4 => nd.op = v.string()?,
            5 => {
                let (k, a) = attribute(v.bytes()?)?;
                nd.attrs.insert(k, a);
            }
            _ => {}
        }
    }
    Ok(nd)
}

/// The name in a ValueInfoProto.
fn value_name(b: &[u8]) -> Result<String> {
    let mut r = Reader::new(b);
    while !r.done() {
        let (n, v) = r.field()?;
        if n == 1 {
            return v.string();
        }
    }
    Ok(String::new())
}

/// Parse an ONNX model file's graph.
pub fn parse(model: &[u8]) -> Result<Graph> {
    let mut r = Reader::new(model);
    let mut graph = None;
    while !r.done() {
        let (n, v) = r.field()?;
        if n == 7 {
            graph = Some(v.bytes()?);
        }
    }
    let mut r = Reader::new(graph.ok_or_else(|| anyhow!("no graph in the model"))?);
    let mut g = Graph::default();
    let mut inputs = vec![];
    while !r.done() {
        let (n, v) = r.field()?;
        match n {
            1 => g.nodes.push(node(v.bytes()?)?),
            5 => {
                let (k, t) = tensor(v.bytes()?)?;
                g.weights.insert(k, t);
            }
            11 => inputs.push(value_name(v.bytes()?)?),
            12 => g.outputs.push(value_name(v.bytes()?)?),
            _ => {}
        }
    }
    // Constant nodes become weights.
    let mut kept = Vec::with_capacity(g.nodes.len());
    for nd in std::mem::take(&mut g.nodes) {
        if nd.op == "Constant" {
            bail!("Constant nodes aren't supported yet ({:?})", nd.outputs);
        }
        kept.push(nd);
    }
    g.nodes = kept;
    g.inputs = inputs.into_iter().filter(|i| !g.weights.contains_key(i)).collect();
    Ok(g)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Shapes from the file are untrusted: one whose size overflows, or a negative dimension, is an
    /// error (found by `cargo xtask fuzz onnx`; the input is in fuzz/seeds/onnx/).
    #[test]
    fn overflowing_or_negative_shapes_are_errors() {
        for dims in [vec![i64::MAX, 4], vec![-2, -3], vec![1 << 32, 1 << 32]] {
            let m = model(&[("w", dims.clone(), vec![1.0; 6])], &[node("Relu", &["data"], "out", &[])], "data", "out");
            assert!(parse(&m).is_err(), "{dims:?}");
        }
    }

    /// A tiny protobuf writer for building test models.
    pub(crate) fn key(n: u32, wire: u8, out: &mut Vec<u8>) {
        varint(((n as u64) << 3) | wire as u64, out);
    }
    pub(crate) fn varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    pub(crate) fn bytes(n: u32, b: &[u8], out: &mut Vec<u8>) {
        key(n, 2, out);
        varint(b.len() as u64, out);
        out.extend_from_slice(b);
    }

    pub(crate) fn tensor(name: &str, dims: &[i64], data: &[f32]) -> Vec<u8> {
        let mut t = vec![];
        for d in dims {
            key(1, 0, &mut t);
            varint(*d as u64, &mut t);
        }
        key(2, 0, &mut t);
        varint(1, &mut t);
        bytes(8, name.as_bytes(), &mut t);
        let raw: Vec<u8> = data.iter().flat_map(|f| f.to_le_bytes()).collect();
        bytes(9, &raw, &mut t);
        t
    }

    pub(crate) fn ints(name: &str, v: &[i64]) -> Vec<u8> {
        let mut a = vec![];
        bytes(1, name.as_bytes(), &mut a);
        for x in v {
            key(8, 0, &mut a);
            varint(*x as u64, &mut a);
        }
        key(20, 0, &mut a);
        varint(7, &mut a);
        a
    }

    pub(crate) fn int(name: &str, v: i64) -> Vec<u8> {
        let mut a = vec![];
        bytes(1, name.as_bytes(), &mut a);
        key(3, 0, &mut a);
        varint(v as u64, &mut a);
        key(20, 0, &mut a);
        varint(2, &mut a);
        a
    }

    pub(crate) fn node(op: &str, inputs: &[&str], output: &str, attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut n = vec![];
        for i in inputs {
            bytes(1, i.as_bytes(), &mut n);
        }
        bytes(2, output.as_bytes(), &mut n);
        bytes(4, op.as_bytes(), &mut n);
        for a in attrs {
            bytes(5, a, &mut n);
        }
        n
    }

    /// A whole model: weights, nodes in order, one input and one output.
    pub(crate) fn model(weights: &[(&str, Vec<i64>, Vec<f32>)], nodes: &[Vec<u8>], input: &str, output: &str) -> Vec<u8> {
        let mut g = vec![];
        for (n, d, v) in weights {
            bytes(5, &tensor(n, d, v), &mut g);
        }
        for n in nodes {
            bytes(1, n, &mut g);
        }
        let mut vi = vec![];
        bytes(1, input.as_bytes(), &mut vi);
        bytes(11, &vi, &mut g);
        let mut vo = vec![];
        bytes(1, output.as_bytes(), &mut vo);
        bytes(12, &vo, &mut g);
        let mut m = vec![];
        bytes(7, &g, &mut m);
        m
    }

    #[test]
    fn reads_nodes_attributes_and_weights() {
        // TensorProto "w": dims [2, 2] (packed), float raw data.
        let mut t = vec![];
        let mut dims = vec![];
        varint(2, &mut dims);
        varint(2, &mut dims);
        bytes(1, &dims, &mut t);
        key(2, 0, &mut t);
        varint(1, &mut t);
        bytes(8, b"w", &mut t);
        let raw: Vec<u8> = [1.0f32, -2.0, 3.5, 0.25].iter().flat_map(|f| f.to_le_bytes()).collect();
        bytes(9, &raw, &mut t);
        // TensorProto "s": int64 shape data, unpacked.
        let mut s = vec![];
        key(1, 0, &mut s);
        varint(2, &mut s);
        key(2, 0, &mut s);
        varint(7, &mut s);
        bytes(8, b"s", &mut s);
        for v in [1u64, 4] {
            key(7, 0, &mut s);
            varint(v, &mut s);
        }
        // AttributeProto strides = [2, 2] (INTS), epsilon = 0.5 (FLOAT).
        let mut a1 = vec![];
        bytes(1, b"strides", &mut a1);
        for v in [2u64, 2] {
            key(8, 0, &mut a1);
            varint(v, &mut a1);
        }
        key(20, 0, &mut a1);
        varint(7, &mut a1);
        let mut a2 = vec![];
        bytes(1, b"epsilon", &mut a2);
        key(2, 5, &mut a2);
        a2.extend_from_slice(&0.5f32.to_le_bytes());
        key(20, 0, &mut a2);
        varint(1, &mut a2);
        let mut nd = vec![];
        bytes(1, b"x", &mut nd);
        bytes(1, b"w", &mut nd);
        bytes(2, b"y", &mut nd);
        bytes(4, b"Conv", &mut nd);
        bytes(5, &a1, &mut nd);
        bytes(5, &a2, &mut nd);
        let mut vi = vec![];
        bytes(1, b"x", &mut vi);
        let mut vo = vec![];
        bytes(1, b"y", &mut vo);
        let mut g = vec![];
        bytes(1, &nd, &mut g);
        bytes(5, &t, &mut g);
        bytes(5, &s, &mut g);
        bytes(11, &vi, &mut g);
        bytes(12, &vo, &mut g);
        let mut m = vec![];
        key(1, 0, &mut m); // ir_version
        varint(6, &mut m);
        bytes(7, &g, &mut m);
        let graph = parse(&m).unwrap();
        assert_eq!(graph.nodes.len(), 1);
        let n = &graph.nodes[0];
        assert_eq!((n.op.as_str(), n.inputs.clone(), n.outputs.clone()), ("Conv", vec!["x".into(), "w".into()], vec!["y".into()]));
        assert_eq!(n.ints("strides"), Some(&[2i64, 2][..]));
        assert_eq!(n.float("epsilon"), Some(0.5));
        assert_eq!(graph.weights["w"], Tensor { dims: vec![2, 2], data: vec![1.0, -2.0, 3.5, 0.25] });
        assert_eq!(graph.weights["s"].data, vec![1.0, 4.0]);
        assert_eq!(graph.inputs, vec!["x".to_string()]);
        assert_eq!(graph.outputs, vec!["y".to_string()]);
        // Truncated files fail cleanly.
        assert!(parse(&m[..m.len() - 3]).is_err());
    }

    #[test]
    fn half_floats() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert!((f16_to_f32(0x0001) - 5.960_464_5e-8).abs() < 1e-12);
        assert!(f16_to_f32(0x7c00).is_infinite());
    }
}
