//! Keywords for a set of photos (G-X2, J10-15): the ones they have (with counts, for the keyword
//! sheet), and a few suggestions from the local AI's tags, mapped into a Lightroom keyword
//! hierarchy (`Events|wedding`, `Dance|partner dancing`) so they land in their own branch of
//! Lightroom's Keyword List. Fewer, better: only tags that describe a good share of the photos,
//! at most a handful, never hundreds of generic words. Suggestions are switchable per library
//! (`.siftshot/library-settings.json`).

use crate::ml::TagScore;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A keyword and how many of the photos have (or would get) it.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct KeywordUse {
    /// The keyword path, `|` between levels ("Places|Sydney").
    pub keyword: String,
    pub photos: usize,
}

/// The keywords the photos (library-relative paths) have, most used first.
pub fn of(keywords: &std::collections::HashMap<String, Vec<String>>, rels: &[String]) -> Vec<KeywordUse> {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    for r in rels {
        for k in keywords.get(r).into_iter().flatten() {
            *n.entry(k.clone()).or_default() += 1;
        }
    }
    sorted(n)
}

fn sorted(n: BTreeMap<String, usize>) -> Vec<KeywordUse> {
    let mut v: Vec<KeywordUse> = n.into_iter().map(|(keyword, photos)| KeywordUse { keyword, photos }).collect();
    v.sort_by(|a, b| b.photos.cmp(&a.photos).then(a.keyword.cmp(&b.keyword)));
    v
}

/// A tag's place in the keyword hierarchy: its group as the parent ("events" → "Events|wedding").
pub fn tag_keyword(t: &TagScore) -> String {
    let mut g = t.group.chars();
    let group = g.next().map(|c| c.to_uppercase().collect::<String>() + g.as_str()).unwrap_or_default();
    if group.is_empty() { t.tag.clone() } else { format!("{group}|{}", t.tag) }
}

/// At most this many suggestions for a set of photos.
pub const MAX_SUGGESTIONS: usize = 6;
/// A tag is suggested for a set only when it describes at least this share of its photos.
pub const MIN_SHARE: f32 = 0.3;

/// Suggestions for photos described by the AI (`described`: each photo's tags, as
/// `Tagger::describe` gives them), leaving out what they all have already (`have`).
pub fn suggest(described: &[Vec<TagScore>], have: &[KeywordUse]) -> Vec<KeywordUse> {
    let total = described.len();
    if total == 0 {
        return vec![];
    }
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    for tags in described {
        // A photo's own best few only.
        for t in tags.iter().take(3) {
            *n.entry(tag_keyword(t)).or_default() += 1;
        }
    }
    let min = ((total as f32 * MIN_SHARE).ceil() as usize).max(1);
    let all_have = |k: &str| have.iter().any(|h| h.photos == total && h.keyword.eq_ignore_ascii_case(k));
    let mut v: Vec<KeywordUse> = sorted(n).into_iter().filter(|u| u.photos >= min && !all_have(&u.keyword)).collect();
    v.truncate(MAX_SUGGESTIONS);
    v
}

/// Per-library choices (not per photo: travels with the drive).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
#[serde(default)]
pub struct LibrarySettings {
    /// Offer keyword suggestions from the local AI in this library.
    pub suggest_keywords: bool,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        LibrarySettings { suggest_keywords: true }
    }
}

fn settings_path(library: &Path) -> PathBuf {
    library.join(crate::library::STATE_DIR).join("library-settings.json")
}

pub fn library_settings(library: &Path) -> LibrarySettings {
    std::fs::read(settings_path(library)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn set_library_settings(library: &Path, s: &LibrarySettings) -> Result<()> {
    crate::xmp::write_atomic(&settings_path(library), &serde_json::to_vec_pretty(s)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(group: &str, tag: &str) -> TagScore {
        TagScore { tag: tag.into(), group: group.into(), p: 0.5 }
    }

    #[test]
    fn few_suggestions_mapped_into_the_hierarchy_and_never_what_all_have() {
        let photos = vec![
            vec![t("events", "wedding"), t("people", "bride and groom"), t("places", "beach")],
            vec![t("events", "wedding"), t("people", "couple"), t("nature", "sunset")],
            vec![t("events", "wedding"), t("places", "beach"), t("objects", "flowers")],
            vec![t("people", "portrait"), t("events", "wedding"), t("objects", "cake")],
            vec![t("people", "portrait"), t("objects", "car"), t("places", "street")],
        ];
        let s = suggest(&photos, &[]);
        let names: Vec<&str> = s.iter().map(|u| u.keyword.as_str()).collect();
        assert_eq!(names, ["Events|wedding", "People|portrait", "Places|beach"], "only tags on ≥ 30% of the photos");
        assert_eq!(s[0].photos, 4);
        // What every photo has already isn't suggested again; what some have still is.
        let have = vec![KeywordUse { keyword: "events|wedding".into(), photos: 5 }];
        assert!(!suggest(&photos, &have).iter().any(|u| u.keyword == "Events|wedding"));
        assert!(suggest(&[], &[]).is_empty());
        // Never more than a handful, even when everything is common.
        let same: Vec<Vec<TagScore>> = (0..10).map(|_| (0..3).map(|i| t("g", &format!("tag{i}"))).collect()).collect();
        assert!(suggest(&same, &[]).len() <= MAX_SUGGESTIONS);
    }

    #[test]
    fn counts_what_the_photos_have_and_settings_stay_with_the_library() {
        let mut k = std::collections::HashMap::new();
        k.insert("a.jpg".to_string(), vec!["Places|Sydney".to_string(), "Portfolio".into()]);
        k.insert("b.jpg".to_string(), vec!["Portfolio".to_string()]);
        let u = of(&k, &["a.jpg".into(), "b.jpg".into(), "c.jpg".into()]);
        assert_eq!(u[0], KeywordUse { keyword: "Portfolio".into(), photos: 2 });
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".siftshot")).unwrap();
        assert!(library_settings(d.path()).suggest_keywords, "on by default");
        set_library_settings(d.path(), &LibrarySettings { suggest_keywords: false }).unwrap();
        assert!(!library_settings(d.path()).suggest_keywords);
    }
}
