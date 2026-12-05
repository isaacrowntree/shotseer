//! Cross-route parity of SigLIP 2 embeddings: text and image vectors must agree across MLX (Mac),
//! ONNX Runtime and PyTorch within cosine ≥ 0.999, so an index built on one route answers queries
//! from another.
//!
//! The PyTorch reference is the built-in tag vocabulary (`models/tags.f32`, made by
//! `models/vocab.py` from `google/siglip2-base-patch16-512`): the same prompts are tokenized and
//! encoded here through each installed route.
//!
//! Needs the models (about 2 GB), so it's off by default:
//! ```text
//! SHOTSEER_COMPONENTS=<dir with ai-model installed>   # MLX text + vision on a Mac, ONNX text elsewhere
//! SHOTSEER_TEST_ONNX=<dir with text_model_fp16.onnx, vision_model_fp16.onnx and the ONNX Runtime library>
//! cargo test --release --test text_parity -- --ignored --test-threads 1
//! ```
//! Each route that's present is checked; the test fails if none is.

use shotseer::ml;
use std::path::PathBuf;

/// `models/vocab.py`'s prompt for a tag, verbatim.
fn prompt(group: &str, tag: &str) -> String {
    let special: &[(&str, &str)] = &[
        ("portrait", "a portrait photo of a person"),
        ("group photo", "a group photo of people"),
        ("couple", "a photo of a couple"),
        ("crowd", "a photo of a crowd of people"),
        ("family", "a family photo"),
        ("selfie", "a selfie"),
        ("friends laughing", "a photo of friends laughing"),
        ("people at a party", "a photo of people at a party"),
        ("people dancing at a party", "a photo of people dancing at a party"),
        ("close-up of a face", "a close-up photo of a face"),
        ("full body shot", "a full body photo of a person"),
        ("wide landscape", "a wide landscape photo"),
        ("aerial view", "an aerial photo"),
        ("black and white photo", "a black and white photo"),
        ("macro photo", "a macro photo"),
        ("long exposure", "a long exposure photo"),
        ("motion blur", "a photo with motion blur"),
        ("candid moment", "a candid photo"),
        ("posed photo", "a posed photo of people"),
        ("landscape", "a landscape photo"),
        ("yoga", "a photo of someone doing yoga"),
        ("golden hour light", "a photo in golden hour light"),
        ("blue hour", "a photo taken at blue hour"),
        ("night photography", "a photo taken at night"),
        ("backlit silhouette", "a backlit silhouette"),
        ("low light", "a photo taken in low light"),
        ("starry night sky", "a photo of a starry night sky"),
        ("road trip", "a photo from a road trip"),
        ("studio backdrop", "a studio photo against a backdrop"),
        ("close-up of a plant", "a close-up photo of a plant"),
    ];
    const PLURAL: &[&str] = &[
        "leaves",
        "plants",
        "flowers",
        "trees",
        "clouds",
        "ocean waves",
        "mountains",
        "drinks",
        "fireworks",
        "neon lights",
        "stage lighting",
    ];
    if let Some((_, p)) = special.iter().find(|(t, _)| *t == tag) {
        return p.to_string();
    }
    if group == "dance" && tag.ends_with("dancing") {
        return format!("a photo of people {tag}");
    }
    if group == "sport" {
        return format!("a photo of someone {tag}");
    }
    if PLURAL.contains(&tag) {
        return format!("a photo of {tag}");
    }
    let an = if "aeiou".contains(tag.chars().next().unwrap()) { "an" } else { "a" };
    format!("a photo of {an} {tag}")
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let d = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>();
    d(a, b) / (d(a, a).sqrt() * d(b, b).sqrt())
}

/// The vocabulary prompts and their PyTorch vectors.
fn reference() -> (Vec<String>, Vec<Vec<f32>>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models");
    let j: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("tags.json")).unwrap()).unwrap();
    let raw = std::fs::read(root.join("tags.f32")).unwrap();
    let f: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    let prompts: Vec<String> =
        j["tags"].as_array().unwrap().iter().map(|t| prompt(t["group"].as_str().unwrap(), t["tag"].as_str().unwrap())).collect();
    let vecs = f.chunks(ml::DIM).map(<[f32]>::to_vec).collect();
    (prompts, vecs)
}

/// Encode the prompts exactly as vocab.py did (no lower-casing: "DJ performing" keeps its case).
fn encode(enc: &mut ml::TextEncoder, prompts: &[String]) -> Vec<Vec<f32>> {
    let ids: Vec<Vec<i64>> = prompts.iter().map(|p| enc.tokenizer().encode_as_is(p)).collect();
    ids.chunks(16).flat_map(|c| enc.embed_ids(c).unwrap()).collect()
}

fn worst(a: &[Vec<f32>], b: &[Vec<f32>]) -> f32 {
    a.iter().zip(b).map(|(x, y)| cosine(x, y)).fold(1.0, f32::min)
}

fn onnx_dir() -> Option<PathBuf> {
    std::env::var_os("SHOTSEER_TEST_ONNX").map(PathBuf::from)
}

fn tokenizer() -> PathBuf {
    shotseer::components::model_part(shotseer::components::TOKENIZER_FILE)
        .or_else(|| onnx_dir().map(|d| d.join("tokenizer.json")).filter(|p| p.is_file()))
        .expect("tokenizer.json: install the ai-model component or put it in SHOTSEER_TEST_ONNX")
}

#[test]
#[ignore]
fn text_vectors_match_pytorch_on_every_route() {
    let (prompts, want) = reference();
    let mut routes: Vec<(String, Vec<Vec<f32>>)> = vec![];
    if let Some((model, tok)) = ml::text_files() {
        let mut enc = ml::TextEncoder::load_from(&model, &tok).unwrap();
        routes.push((format!("component ({})", enc.backend.name), encode(&mut enc, &prompts)));
    }
    if let Some(d) = onnx_dir() {
        // SAFETY: set before ONNX Runtime loads (this test runs alone, --test-threads 1).
        unsafe { std::env::set_var("SHOTSEER_MODELS", &d) };
        let mut enc = ml::TextEncoder::load_from(&d.join("text_model_fp16.onnx"), &tokenizer()).unwrap();
        routes.push(("ONNX fp16".into(), encode(&mut enc, &prompts)));
    }
    assert!(!routes.is_empty(), "no text encoder found (see the file's header)");
    for (name, got) in &routes {
        let w = worst(got, &want);
        println!("{name}: min cosine vs PyTorch over {} prompts = {w:.6}", prompts.len());
        assert!(w >= 0.999, "{name} differs from PyTorch: {w}");
    }
    for i in 1..routes.len() {
        let w = worst(&routes[0].1, &routes[i].1);
        println!("{} vs {}: min cosine {w:.6}", routes[0].0, routes[i].0);
        assert!(w >= 0.999);
    }
    // And they rank like PyTorch: each prompt's own reference vector is its nearest.
    for (name, got) in &routes {
        for (i, g) in got.iter().enumerate() {
            let best = want.iter().enumerate().max_by(|a, b| cosine(g, a.1).total_cmp(&cosine(g, b.1))).unwrap().0;
            assert_eq!(best, i, "{name}: {:?}", prompts[i]);
        }
    }
}

/// A deterministic photo-like input (gradients + texture), normalised like `ml::prepare`. For the
/// MLX ⇄ ONNX check, which needs a Mac.
#[cfg(target_os = "macos")]
fn picture(seed: u32) -> Vec<f32> {
    let plane = 512 * 512;
    let mut d = vec![0f32; 3 * plane];
    let mut s = seed.wrapping_mul(2654435761) | 1;
    for y in 0..512 {
        for x in 0..512 {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let n = (s % 32) as f32;
            let px = [(x / 2) as f32 + n, (y / 2) as f32, ((x + y + seed as usize * 40) % 256) as f32];
            for c in 0..3 {
                d[c * plane + y * 512 + x] = px[c].min(255.0) / 127.5 - 1.0;
            }
        }
    }
    d
}

#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn image_vectors_match_between_mlx_and_onnx() {
    let d = onnx_dir().expect("SHOTSEER_TEST_ONNX");
    let mlx = shotseer::mlx_siglip::Siglip::load(
        &shotseer::components::model_part(shotseer::components::MAC_MODEL_FILE).expect("ai-model component (MLX)"),
    )
    .unwrap();
    // SAFETY: set before ONNX Runtime loads (this test runs alone, --test-threads 1).
    unsafe { std::env::set_var("SHOTSEER_MODELS", &d) };
    let mut s = ml::onnx_session(&d.join("vision_model_fp16.onnx")).unwrap();
    let mut worst = 1f32;
    for seed in 0..4 {
        let x = picture(seed);
        let a = mlx.embed(&x, 1).unwrap();
        let input = ort::value::Tensor::from_array(([1usize, 3, 512, 512], x.into_boxed_slice())).unwrap();
        let out = s.run(ort::inputs!["pixel_values" => input]).unwrap();
        let (_, b) = out["pooler_output"].try_extract_tensor::<f32>().unwrap();
        worst = worst.min(cosine(&a, b));
    }
    println!("image: MLX vs ONNX fp16, min cosine over 4 = {worst:.6}");
    assert!(worst >= 0.999);
}
