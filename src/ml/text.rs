//! Search by any phrase: SigLIP 2's text encoder and its Gemma tokenizer.
//!
//! The tokenizer is the model's own `tokenizer.json` (byte-fallback BPE, 256k pieces): spaces
//! become `▁`, the whole text is merged pair by pair in the file's merge order, characters
//! outside the vocabulary fall back to byte pieces, `<eos>` is appended and the ids are padded
//! with `<pad>` to the 64 positions the model reads (no attention mask: SigLIP pools the last
//! position). Text is lower-cased first, as SigLIP 2 was trained.
//!
//! The encoder runs like the image encoder: MLX on a Mac (Google's original weights), ONNX
//! Runtime elsewhere (onnx-community export). Both give the same vectors as PyTorch (cosine
//! ≥ 0.999, `tests/text_parity.rs`), so text and image vectors from any route compare.
//! Without a text encoder, search falls back to the built-in tag vocabulary.

use super::*;
use std::collections::HashMap;

/// Positions the text model reads.
pub const TEXT_LEN: usize = 64;
const PAD: i64 = 0;
const EOS: i64 = 1;

pub struct Tokenizer {
    vocab: HashMap<String, u32>,
    /// (left, right) → (rank, merged id)
    merges: HashMap<(u32, u32), (u32, u32)>,
    unk: u32,
}

#[derive(Deserialize)]
struct TokFile {
    model: TokModel,
}

#[derive(Deserialize)]
struct TokModel {
    vocab: HashMap<String, u32>,
    merges: Vec<Merge>,
    #[serde(default)]
    unk_token: Option<String>,
}

/// A merge as `["a", "b"]` (current files) or `"a b"` (older ones).
#[derive(Deserialize)]
#[serde(untagged)]
enum Merge {
    Pair(String, String),
    Joined(String),
}

impl Tokenizer {
    pub fn load(path: &Path) -> Result<Tokenizer> {
        let f: TokFile = serde_json::from_slice(&std::fs::read(path).with_context(|| format!("reading {}", path.display()))?)
            .context("tokenizer.json")?;
        Self::from_parts(f.model)
    }

    fn from_parts(m: TokModel) -> Result<Tokenizer> {
        let mut merges = HashMap::with_capacity(m.merges.len());
        for (rank, mg) in m.merges.into_iter().enumerate() {
            let (a, b) = match mg {
                Merge::Pair(a, b) => (a, b),
                Merge::Joined(s) => match s.split_once(' ') {
                    Some((a, b)) => (a.to_string(), b.to_string()),
                    None => continue,
                },
            };
            let (Some(&ia), Some(&ib), Some(&ij)) = (m.vocab.get(&a), m.vocab.get(&b), m.vocab.get(&format!("{a}{b}"))) else { continue };
            merges.entry((ia, ib)).or_insert((rank as u32, ij));
        }
        let unk = m.unk_token.as_deref().and_then(|u| m.vocab.get(u)).copied().unwrap_or(3);
        if m.vocab.is_empty() {
            bail!("tokenizer.json has no vocabulary");
        }
        Ok(Tokenizer { vocab: m.vocab, merges, unk })
    }

    /// The pieces of `text` (no end token, no padding).
    pub fn pieces(&self, text: &str) -> Vec<u32> {
        let norm = text.replace(' ', "\u{2581}");
        let mut ids: Vec<u32> = Vec::with_capacity(norm.len());
        let mut buf = [0u8; 4];
        for c in norm.chars() {
            match self.vocab.get(c.encode_utf8(&mut buf) as &str) {
                Some(&id) => ids.push(id),
                None => {
                    // Byte fallback: every byte as `<0xNN>`, or one unknown if any is missing.
                    let bytes: Option<Vec<u32>> =
                        c.encode_utf8(&mut buf).bytes().map(|b| self.vocab.get(&format!("<0x{b:02X}>")).copied()).collect();
                    match bytes {
                        Some(b) => ids.extend(b),
                        None => ids.push(self.unk),
                    }
                }
            }
        }
        // Merge the best-ranked adjacent pair until none is left.
        loop {
            let best = ids
                .windows(2)
                .enumerate()
                .filter_map(|(i, w)| self.merges.get(&(w[0], w[1])).map(|&(rank, id)| (rank, i, id)))
                .min_by_key(|&(rank, i, _)| (rank, i));
            let Some((_, i, id)) = best else { break };
            ids[i] = id;
            ids.remove(i + 1);
        }
        ids
    }

    /// The model's input for `text`: lower-cased pieces, `<eos>`, padded to [`TEXT_LEN`].
    pub fn encode(&self, text: &str) -> Vec<i64> {
        self.encode_as_is(&text.to_lowercase())
    }

    /// [`Tokenizer::encode`] without lower-casing (to reproduce reference vectors made that way).
    pub fn encode_as_is(&self, text: &str) -> Vec<i64> {
        let mut ids: Vec<i64> = self.pieces(text.trim()).into_iter().map(i64::from).collect();
        ids.truncate(TEXT_LEN - 1);
        ids.push(EOS);
        ids.resize(TEXT_LEN, PAD);
        ids
    }
}

/// SigLIP 2's text encoder on the best engine here.
pub struct TextEncoder {
    tok: Tokenizer,
    session: Option<Session>,
    output: String,
    #[cfg(target_os = "macos")]
    mlx: Option<crate::mlx_siglip::SiglipText>,
    pub backend: Backend,
}

/// The text model and tokenizer files, if installed (the AI model component).
pub fn text_files() -> Option<(PathBuf, PathBuf)> {
    let tok = crate::components::model_part(crate::components::TOKENIZER_FILE)?;
    #[cfg(target_os = "macos")]
    if std::env::var("SIFTSHOT_EP").as_deref() != Ok("onnx")
        && let Some(m) = crate::components::model_part(crate::components::MAC_TEXT_FILE)
    {
        return Some((m, tok));
    }
    let m = crate::components::text_model_file()?;
    Some((m, tok))
}

/// Can phrases be searched (text encoder installed)? Otherwise search uses the tag vocabulary.
pub fn text_available() -> bool {
    text_files().is_some_and(|(m, _)| {
        m.extension().is_some_and(|e| e == "safetensors") || (runtime_path().is_file() && m.extension().is_some_and(|e| e == "onnx"))
    })
}

impl TextEncoder {
    /// Load the installed text encoder.
    pub fn load() -> Result<TextEncoder> {
        let (model, tok) = text_files().context("the text encoder isn't installed (Settings → Components)")?;
        Self::load_from(&model, &tok)
    }

    /// Load a given model file (`.safetensors`: MLX, macOS only; `.onnx`: ONNX Runtime) and tokenizer.
    pub fn load_from(model: &Path, tokenizer: &Path) -> Result<TextEncoder> {
        let tok = Tokenizer::load(tokenizer)?;
        if model.extension().is_some_and(|e| e == "safetensors") {
            #[cfg(target_os = "macos")]
            {
                let m = crate::mlx_siglip::SiglipText::load(model)?;
                return Ok(TextEncoder {
                    tok,
                    session: None,
                    output: String::new(),
                    mlx: Some(m),
                    backend: Backend { name: "MLX (Apple GPU)".into() },
                });
            }
            #[cfg(not(target_os = "macos"))]
            bail!("{} needs MLX (macOS)", model.display());
        }
        let env = init_runtime()?;
        // One short query at a time: the CPU is as fast as a GPU round trip, and leaves the GPU to indexing.
        let session = Session::builder(env)
            .map_err(e)?
            .with_intra_threads(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8))
            .map_err(e)?
            .commit_from_file(model)
            .map_err(e)
            .with_context(|| format!("loading {}", model.display()))?;
        let names: Vec<String> = session.outputs().iter().map(|o| o.name().to_string()).collect();
        let output = ["text_embeds", "pooler_output", "embedding"]
            .iter()
            .find(|n| names.iter().any(|m| m == *n))
            .map(|s| s.to_string())
            .unwrap_or_else(|| names[0].clone());
        Ok(TextEncoder {
            tok,
            session: Some(session),
            output,
            #[cfg(target_os = "macos")]
            mlx: None,
            backend: Backend { name: "ONNX Runtime (CPU)".into() },
        })
    }

    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tok
    }

    /// Unit vectors for phrases (lower-cased, as the model was trained).
    pub fn embed(&mut self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        let ids: Vec<Vec<i64>> = texts.iter().map(|t| self.tok.encode(t)).collect();
        self.embed_ids(&ids)
    }

    /// Unit vectors for already tokenized inputs ([`TEXT_LEN`] ids each).
    pub fn embed_ids(&mut self, ids: &[Vec<i64>]) -> Result<Vec<Vec<f32>>> {
        let n = ids.len();
        if n == 0 {
            return Ok(vec![]);
        }
        let flat: Vec<i64> = ids.iter().flat_map(|r| r.iter().copied()).collect();
        if flat.len() != n * TEXT_LEN {
            bail!("each input must be {TEXT_LEN} ids");
        }
        #[cfg(target_os = "macos")]
        if let Some(m) = &self.mlx {
            let flat32: Vec<i32> = flat.iter().map(|&x| x as i32).collect();
            return Ok(unit_rows(&m.embed(&flat32, n)?, n));
        }
        let Some(session) = self.session.as_mut() else { bail!("no text model loaded") };
        let input = ort::value::Tensor::from_array(([n, TEXT_LEN], flat.into_boxed_slice())).map_err(e)?;
        let opts =
            ort::session::RunOptions::new().map_err(e)?.with_outputs(ort::session::OutputSelector::no_default().with(self.output.as_str()));
        let out = session.run_with_options(ort::inputs!["input_ids" => input], &opts).map_err(e)?;
        // The fp16 exports keep float32 inputs and outputs.
        let (_, rows) = out[self.output.as_str()].try_extract_tensor::<f32>().map_err(e)?;
        if rows.len() != n * DIM {
            bail!("the text model returned {} values for {n} phrases", rows.len());
        }
        Ok(unit_rows(&rows, n))
    }
}

fn unit_rows(rows: &[f32], n: usize) -> Vec<Vec<f32>> {
    (0..n)
        .map(|i| {
            let mut v = rows[i * DIM..(i + 1) * DIM].to_vec();
            let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.iter_mut().for_each(|x| *x /= l);
            v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny tokenizer in the real file's shape.
    fn tiny() -> Tokenizer {
        let mut vocab: HashMap<String, u32> =
            ["<pad>", "<eos>", "<bos>", "<unk>"].iter().enumerate().map(|(i, s)| (s.to_string(), i as u32)).collect();
        let mut add = |s: &str| {
            let n = vocab.len() as u32;
            vocab.entry(s.to_string()).or_insert(n);
        };
        for s in ["a", "b", "c", "\u{2581}", "ab", "abc", "\u{2581}a", "\u{2581}ab"] {
            add(s);
        }
        for b in 0..=255u8 {
            add(&format!("<0x{b:02X}>"));
        }
        let merges = vec![
            Merge::Pair("a".into(), "b".into()),
            Merge::Joined("ab c".into()),
            Merge::Pair("\u{2581}".into(), "a".into()),
            Merge::Pair("\u{2581}".into(), "ab".into()),
        ];
        Tokenizer::from_parts(TokModel { vocab, merges, unk_token: Some("<unk>".into()) }).unwrap()
    }

    fn id(t: &Tokenizer, s: &str) -> u32 {
        t.vocab[s]
    }

    #[test]
    fn merges_follow_rank_not_position() {
        let t = tiny();
        // "abc ab": a+b first (rank 0) everywhere, then ab+c, then ▁+ab (▁+a never gets a chance).
        assert_eq!(t.pieces("abc ab"), vec![id(&t, "abc"), id(&t, "\u{2581}ab")]);
        assert_eq!(t.pieces("ca"), vec![id(&t, "c"), id(&t, "a")]);
    }

    #[test]
    fn unknown_characters_fall_back_to_bytes() {
        let t = tiny();
        // "é" is two UTF-8 bytes, neither in the vocabulary as a character.
        assert_eq!(t.pieces("é"), vec![id(&t, "<0xC3>"), id(&t, "<0xA9>")]);
    }

    #[test]
    fn input_is_lowercased_ended_and_padded() {
        let t = tiny();
        let ids = t.encode("AB");
        assert_eq!(ids.len(), TEXT_LEN);
        assert_eq!(&ids[..3], &[id(&t, "ab") as i64, EOS, PAD]);
        assert!(ids[3..].iter().all(|&x| x == PAD));
        // Too long: cut, still ending with <eos>.
        let long = t.encode(&"c".repeat(200));
        assert_eq!(long.len(), TEXT_LEN);
        assert_eq!(long[TEXT_LEN - 1], EOS);
    }
}
