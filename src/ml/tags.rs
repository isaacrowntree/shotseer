//! Zero-shot tags: the vocabulary (text embeddings) scored against a photo's embedding.

use super::*;

// ---------- tags ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagDef {
    pub group: String,
    pub tag: String,
}

#[derive(Deserialize)]
struct TagFile {
    logit_scale: f32,
    logit_bias: f32,
    tags: Vec<TagDef>,
    dim: usize,
}

pub struct Tagger {
    pub tags: Vec<TagDef>,
    vecs: Vec<f32>,
    scale: f32,
    bias: f32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct TagScore {
    pub tag: String,
    pub group: String,
    /// SigLIP's sigmoid probability that the tag applies.
    pub p: f32,
}

impl Tagger {
    pub fn load() -> Result<Tagger> {
        // Built in (they're small and tied to this build's model); a newer pair in the models
        // folder wins, for experimenting.
        let d = models_dir();
        let (json, raw) = match (std::fs::read(d.join("tags.json")), std::fs::read(d.join("tags.f32"))) {
            (Ok(j), Ok(r)) => (j, r),
            _ => (include_bytes!("../../models/tags.json").to_vec(), include_bytes!("../../models/tags.f32").to_vec()),
        };
        let f: TagFile = serde_json::from_slice(&json)?;
        if raw.len() != f.tags.len() * f.dim * 4 || f.dim != DIM {
            bail!("tags.f32 does not match tags.json");
        }
        let vecs = raw.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        Ok(Tagger { tags: f.tags, vecs, scale: f.logit_scale, bias: f.logit_bias })
    }

    /// The tags that describe a photo: its strongest tags, relative to its best one.
    /// SigLIP's absolute probabilities are low for broad concepts ("portrait" ~1%) and high for
    /// specific ones ("bodyboarding" ~60%), so a fixed threshold fails; rank within the photo instead.
    pub fn describe(&self, emb: &[f32]) -> Vec<TagScore> {
        // Rank against the best tag that can be shown: a hidden tag winning shouldn't leave the photo bare.
        let all: Vec<TagScore> = self.raw(emb, 0.0).into_iter().filter(|t| !HIDDEN.contains(&t.tag.as_str())).collect();
        let Some(top) = all.first().map(|t| t.p) else { return vec![] };
        let near: Vec<TagScore> = all.into_iter().filter(|t| t.p >= 0.004 && t.p >= 0.25 * top).take(5).collect();
        presentable(near)
    }

    /// Tags that apply to an embedding, most likely first (only the ones worth showing).
    pub fn tag(&self, emb: &[f32], min_p: f32) -> Vec<TagScore> {
        presentable(self.raw(emb, min_p))
    }

    /// Every tag's score, including the ones never shown (they still compete in describe()).
    fn raw(&self, emb: &[f32], min_p: f32) -> Vec<TagScore> {
        let mut out: Vec<TagScore> = self
            .tags
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let v = &self.vecs[i * DIM..(i + 1) * DIM];
                let cos: f32 = v.iter().zip(emb).map(|(a, b)| a * b).sum();
                let p = 1.0 / (1.0 + (-(self.scale * cos + self.bias)).exp());
                TagScore { tag: t.tag.clone(), group: t.group.clone(), p }
            })
            .filter(|s| s.p >= min_p)
            .collect();
        out.sort_by(|a, b| b.p.total_cmp(&a.p));
        out
    }
}

/// Measured by eye on 4 random photos per tag across the library (Nov 2026): these were wrong on
/// 3 or 4 of 4 (dancers on stage read as DJs and singers, photos taken by someone else as
/// selfies, the sea as a lake, blur is better measured by the culling's sharpness). They still
/// take part in scoring, so they keep drawing photos away from other wrong tags, but are never shown.
const HIDDEN: &[&str] = &["DJ performing", "singer on stage", "selfie", "motion blur", "lake", "dance class"];
/// SigLIP can't tell salsa from bachata from kizomba in a still (nor can a person, usually):
/// one honest tag instead of three confident guesses.
const MERGED: &[(&str, &str)] = &[
    ("salsa dancing", "partner dancing"),
    ("bachata dancing", "partner dancing"),
    ("kizomba dancing", "partner dancing"),
    ("ballroom dancing", "partner dancing"),
    ("couple dancing", "partner dancing"),
];

fn presentable(tags: Vec<TagScore>) -> Vec<TagScore> {
    let mut out: Vec<TagScore> = vec![];
    for mut t in tags {
        if HIDDEN.contains(&t.tag.as_str()) {
            continue;
        }
        if let Some((_, to)) = MERGED.iter().find(|(from, _)| *from == t.tag) {
            t.tag = to.to_string();
        }
        match out.iter_mut().find(|o| o.tag == t.tag) {
            Some(o) => o.p = o.p.max(t.p),
            None => out.push(t),
        }
    }
    out
}

/// The shown tag a search query refers to.
pub fn shown_name_for(t: &Tagger, q: &str) -> Option<String> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    t.tags
        .iter()
        .map(|d| d.tag.as_str())
        .filter(|n| shown_tag(n))
        .find(|n| n.to_lowercase().contains(&q))
        .map(String::from)
        .or_else(|| MERGED.iter().find(|(f, to)| f.contains(&q) || to.contains(&q)).map(|(_, to)| to.to_string()))
}

/// Whether a tag name can be searched for / shown (search box suggestions).
pub fn shown_tag(name: &str) -> bool {
    !HIDDEN.contains(&name) && !MERGED.iter().any(|(f, _)| *f == name)
}
