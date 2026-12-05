//! LightCraft's side of the sidecar handoff (ADR 0019), for `tests/xmp_lightcraft.rs`.
//!
//! The XMP reader, writer and merge are LightCraft's own code: `craft-metadata` (storytold/craft-libs) at
//! the revision LightCraft pins, a dev-dependency (Cargo.toml). The thin layer LightCraft puts on top of it
//! lives in crates that can't be depended on for a test (its engine pulls the whole editor), so that layer
//! is copied here, trimmed to what a sidecar carries, from LightCraft at [`LIGHTCRAFT_REV`]:
//!
//! - `crates/meta/src/xmp.rs`: the `lc` namespace and the `parse_xmp` / `write_xmp_lc` wrappers;
//! - `crates/meta/src/lib.rs`: `merge_xmp` with the `lc` namespace;
//! - `crates/engine/src/sidecar.rs`: `OWNED` / `OWNED_IF_STATED`, the packet a save writes
//!   (`sidecar_packet_with`) and how a read takes marks (`parse_sidecar`: `xmp:Rating=-1` is a reject,
//!   `lc:flag` wins, `lc:settings` before `crs:`);
//! - `crates/engine/src/crs.rs`: the `crs:` basics (`to_partial`: light, vibrance/saturation, white balance,
//!   crop), as a flat map instead of develop-settings JSON;
//! - `crates/catalog/src/{model,keywords}.rs`: `Flag::parse`, `ColorLabel::parse`, `keywords::{to_file, from_file}`.
//!
//! LightCraft: Copyright (c) 2026 ArtCraft Team and the LightCraft contributors, MIT OR Apache-2.0
//! (the same licence as Shotseer; THIRD_PARTY_NOTICES.md, "LightCraft XMP handoff (tests only)").
//! Keep this in step with LightCraft: when it moves, bump [`LIGHTCRAFT_REV`], the craft-libs rev in
//! Cargo.toml to the one it pins, and re-copy what changed above.

#![allow(dead_code)]

use lightcraft_metadata::{MergeRules, Metadata, XmpNamespace, XmpWrite};
use std::collections::BTreeMap;

/// The LightCraft commit this layer was copied from (it pins craft-libs `b2d2a1e9`).
pub const LIGHTCRAFT_REV: &str = "4d8381409c20c2f90f284d68a5622ef981200808";

/// LightCraft's XMP namespace URI (prefix `lc`).
pub const LC_NS: &str = "http://ns.lightcraft.app/lc/1.0/";
const LC: XmpNamespace<'static> = XmpNamespace { prefix: "lc", uri: LC_NS };

/// The properties LightCraft writes and owns in a sidecar (sidecar.rs `OWNED`).
pub const OWNED: &[&str] = &[
    "xmp:Rating",
    "xmp:Label",
    "dc:title",
    "dc:description",
    "dc:rights",
    "dc:creator",
    "dc:subject",
    "lr:hierarchicalSubject",
    "Iptc4xmpCore:Location",
    "Iptc4xmpCore:AltTextAccessibility",
    "Iptc4xmpCore:ExtDescrAccessibility",
    "photoshop:City",
    "photoshop:State",
    "photoshop:Country",
    "xmpRights:Marked",
    "xmpRights:UsageTerms",
    "xmpRights:WebStatement",
    "lc:*",
];

/// Replaced only when LightCraft has a value (sidecar.rs `OWNED_IF_STATED`).
pub const OWNED_IF_STATED: &[&str] = &["exif:DateTimeOriginal", "photoshop:DateCreated", "exif:GPSLatitude", "exif:GPSLongitude"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flag {
    #[default]
    None,
    Pick,
    Reject,
}

impl Flag {
    /// catalog/src/model.rs `Flag::parse`.
    pub fn parse(s: &str) -> Option<Flag> {
        match s.to_ascii_lowercase().as_str() {
            "pick" | "picked" | "flagged" => Some(Flag::Pick),
            "reject" | "rejected" => Some(Flag::Reject),
            "none" | "unflagged" | "" => Some(Flag::None),
            _ => None,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Flag::None => "none",
            Flag::Pick => "pick",
            Flag::Reject => "reject",
        }
    }
}

const LABELS: [&str; 5] = ["Red", "Yellow", "Green", "Blue", "Purple"];

/// A photo as LightCraft's catalog holds the parts a sidecar carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Photo {
    pub rating: u8,
    pub flag: Flag,
    pub label: Option<String>,
    pub title: String,
    pub caption: String,
    pub creator: String,
    pub copyright: String,
    pub city: String,
    pub keywords: Vec<String>,
    /// `DevelopSettings` as JSON (opaque here: LightCraft writes it, nobody else reads it).
    pub settings: String,
}

/// What LightCraft reads from a sidecar (sidecar.rs `SidecarData`, trimmed).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub rating: Option<u8>,
    pub flag: Option<Flag>,
    pub label: Option<String>,
    pub title: Option<String>,
    pub caption: Option<String>,
    pub creator: Option<String>,
    pub copyright: Option<String>,
    pub city: Option<String>,
    pub keywords: Option<Vec<String>>,
    /// `lc:settings` when present (LightCraft's own, complete settings).
    pub settings: Option<String>,
    /// Else the mapped `crs:` basics (crs.rs `to_partial` paths → values).
    pub crs: BTreeMap<String, String>,
    /// Every property, keyed `prefix:name` with LightCraft's canonical prefixes.
    pub properties: BTreeMap<String, Vec<String>>,
}

/// keywords.rs `clean`.
fn clean(k: &str) -> String {
    k.split('|').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("|")
}

fn dedupe(v: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|k| seen.insert(k.to_lowercase()));
}

/// keywords.rs `to_file`: (flat for `dc:subject`, hierarchical for `lr:hierarchicalSubject`).
pub fn keywords_to_file(keywords: &[String]) -> (Vec<String>, Vec<String>) {
    let mut paths: Vec<String> = keywords.iter().map(|k| clean(k)).collect();
    dedupe(&mut paths);
    let mut flat: Vec<String> = paths.iter().flat_map(|p| p.split('|').map(str::to_string)).collect();
    dedupe(&mut flat);
    let hierarchical = if paths.iter().any(|p| p.contains('|')) { paths } else { Vec::new() };
    (flat, hierarchical)
}

/// keywords.rs `from_file` (without the multi-line split, which no packet here needs).
pub fn keywords_from_file(flat: &[String], hierarchical: &[String]) -> Vec<String> {
    let mut out: Vec<String> = hierarchical.iter().map(|k| clean(k)).filter(|k| !k.is_empty()).collect();
    let levels: std::collections::HashSet<String> =
        hierarchical.iter().flat_map(|h| h.split('|').map(|l| l.trim().to_lowercase())).collect();
    out.extend(flat.iter().map(|k| clean(k)).filter(|k| !k.is_empty()).filter(|k| !levels.contains(&k.to_lowercase())));
    dedupe(&mut out);
    out
}

/// The packet a LightCraft save writes for `p` (sidecar.rs `sidecar_packet_with`, meta `write_xmp_lc`).
pub fn packet(p: &Photo) -> String {
    let nz = |s: &str| (!s.trim().is_empty()).then(|| s.to_string());
    let (flat, hierarchical) = keywords_to_file(&p.keywords);
    let meta = Metadata {
        software: Some("LightCraft".into()),
        title: nz(&p.title),
        caption: nz(&p.caption),
        city: nz(&p.city),
        copyright: nz(&p.copyright),
        artist: nz(&p.creator),
        keywords: flat,
        hierarchical_keywords: hierarchical,
        rating: Some(p.rating.min(5) as i8),
        label: p.label.clone(),
        ..Default::default()
    };
    let lc = [("settings", p.settings.as_str()), ("flag", p.flag.as_str())];
    lightcraft_metadata::write_xmp_with(&meta, &XmpWrite { toolkit: "LightCraft", namespace: Some(LC), properties: &lc })
}

/// A LightCraft save of `p` over the sidecar `existing` (sidecar.rs `sidecar_contents`): merged by
/// LightCraft's own rules, everything it doesn't own kept byte for byte.
pub fn save(existing: Option<&str>, p: &Photo) -> Result<String, lightcraft_metadata::XmpError> {
    let fresh = packet(p);
    match existing {
        None => Ok(fresh),
        Some(old) => {
            lightcraft_metadata::merge_xmp(old, &fresh, MergeRules { owned: OWNED, owned_if_present: OWNED_IF_STATED, namespaces: &[LC] })
        }
    }
}

/// What LightCraft reads from a sidecar on import or Read Metadata from File (sidecar.rs `parse_sidecar`).
pub fn read(xmp: &str) -> Result<Read, lightcraft_metadata::XmpError> {
    let d = lightcraft_metadata::parse_xmp_with(xmp, &[LC])?;
    let m = &d.metadata;
    let lc = |k: &str| d.properties.get(&format!("lc:{k}")).and_then(|v| v.first()).cloned();
    let mut out = Read {
        title: m.title.clone(),
        caption: m.caption.clone(),
        creator: m.artist.clone(),
        copyright: m.copyright.clone(),
        city: m.city.clone(),
        keywords: (!m.keywords.is_empty() || !m.hierarchical_keywords.is_empty())
            .then(|| keywords_from_file(&m.keywords, &m.hierarchical_keywords)),
        settings: lc("settings"),
        properties: d.properties.clone(),
        ..Default::default()
    };
    if let Some(r) = m.rating {
        if r < 0 {
            out.flag = Some(Flag::Reject);
            out.rating = Some(0);
        } else {
            out.rating = Some(r.clamp(0, 5) as u8);
        }
    }
    if let Some(f) = lc("flag").and_then(|f| Flag::parse(&f)) {
        out.flag = Some(f);
    }
    if let Some(l) = &m.label {
        out.label = LABELS.iter().find(|c| c.eq_ignore_ascii_case(l.trim())).map(|c| c.to_string());
    }
    if out.settings.is_none() && has_adjustments(&d.properties) {
        out.crs = crs_basics(&d.properties);
    }
    Ok(out)
}

/// crs.rs `has_adjustments`, with its bookkeeping list cut to the fields a Shotseer or Lightroom packet has.
fn has_adjustments(props: &BTreeMap<String, Vec<String>>) -> bool {
    const NON_ADJUSTMENT: &[&str] = &[
        "crs:Version",
        "crs:ProcessVersion",
        "crs:HasSettings",
        "crs:AlreadyApplied",
        "crs:RawFileName",
        "crs:HasCrop",
        "crs:CompatibleVersion",
    ];
    if props.get("crs:AlreadyApplied").and_then(|v| v.first()).is_some_and(|s| s.eq_ignore_ascii_case("true")) {
        return false;
    }
    props.keys().any(|k| k.starts_with("crs:") && !NON_ADJUSTMENT.contains(&k.split('/').next().unwrap_or(k)))
}

/// crs.rs `to_partial`, the basics: light, presence, white balance (as `RawAbsolute`: Kelvin as written)
/// and crop, keyed by LightCraft's develop-settings paths.
fn crs_basics(props: &BTreeMap<String, Vec<String>>) -> BTreeMap<String, String> {
    let first = |k: &str| props.get(k).and_then(|v| v.first()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let num = |k: &str| -> Option<f64> {
        let s = first(k)?;
        let s = s.strip_prefix('+').unwrap_or(&s).to_string();
        s.parse::<f64>().ok().filter(|v| v.is_finite())
    };
    let mut o = BTreeMap::new();
    for (crs, path) in [
        ("Exposure2012", "light.exposure"),
        ("Contrast2012", "light.contrast"),
        ("Highlights2012", "light.highlights"),
        ("Shadows2012", "light.shadows"),
        ("Whites2012", "light.whites"),
        ("Blacks2012", "light.blacks"),
        ("Vibrance", "color.vibrance"),
        ("Saturation", "color.saturation"),
    ] {
        if let Some(v) = num(&format!("crs:{crs}")) {
            o.insert(path.to_string(), format!("{v}"));
        }
    }
    let mode = first("crs:WhiteBalance").map(|m| match m.to_ascii_lowercase().replace(' ', "").as_str() {
        "asshot" => "asShot",
        "auto" => "auto",
        _ => "custom",
    });
    match (mode, num("crs:Temperature")) {
        (Some(m), _) if m != "custom" => {
            o.insert("wb.mode".into(), m.into());
        }
        (m, Some(t)) => {
            o.insert("wb.mode".into(), m.unwrap_or("custom").into());
            o.insert("wb.temp".into(), format!("{t}"));
            if let Some(tint) = num("crs:Tint") {
                o.insert("wb.tint".into(), format!("{tint}"));
            }
        }
        (Some(m), None) => {
            o.insert("wb.mode".into(), m.into());
        }
        (None, None) => {}
    }
    match first("crs:HasCrop").map(|s| s.eq_ignore_ascii_case("true") || s == "1") {
        Some(true) => {
            let e = |k: &str, d: f64| num(&format!("crs:Crop{k}")).unwrap_or(d).clamp(0.0, 1.0);
            let (l, t, r, b) = (e("Left", 0.0), e("Top", 0.0), e("Right", 1.0), e("Bottom", 1.0));
            if r > l && b > t {
                for (k, v) in
                    [("x0", l), ("y0", t), ("x1", r), ("y1", b), ("angle", num("crs:CropAngle").unwrap_or(0.0).clamp(-45.0, 45.0))]
                {
                    o.insert(format!("crop.{k}"), format!("{v}"));
                }
            }
        }
        Some(false) => {
            o.insert("crop.none".into(), "true".into());
        }
        None => {}
    }
    o
}
