//! Lightroom Classic interop: shotseer's flags, edits and (optionally) AI tags written into the
//! XMP sidecars Lightroom reads (ADR 0005, research in `docs/research/lightroom-xmp.md`).
//!
//! * Flag → `xmpDM:pick` (1 pick, -1 reject), which Lightroom Classic reads and writes since 13.2, and
//!   the same flag as `lc:flag` (`pick` / `reject` / `none`), where LightCraft keeps it (ADR 0019). The two
//!   are one mark: see [`flag_pair`] for writing and [`sidecar_flag`] for which wins when they disagree.
//! * Stars → `xmp:Rating` (0–5), colour label → `xmp:Label` (Lightroom's names: "Red" … "Purple").
//! * Edit → `crs:` develop settings (Exposure2012, Contrast2012, Highlights2012, Shadows2012,
//!   Vibrance, Saturation, Temperature/Tint, the crop and its angle in Lightroom's own geometry).
//! * AI tags (opt-in) → `lr:hierarchicalSubject` under `shotseer|…` plus `dc:subject`.
//! * Keywords → `lr:hierarchicalSubject` (`Places|Sydney`) plus the leaf in `dc:subject` (`Sydney`), as
//!   Lightroom Classic writes them; IPTC → `dc:title`, `dc:description` (caption), `dc:creator`,
//!   `dc:rights` (copyright), `photoshop:Headline`, `Iptc4xmpCore:Location`, `photoshop:City`,
//!   `photoshop:State`, `photoshop:Country`.
//!
//! Merge, never clobber: everything else in a sidecar survives byte for byte ([`doc`]), and a
//! property shotseer owns is only replaced when it is still neutral or still exactly what shotseer
//! last wrote (remembered in the sidecar under the `shotseer:` namespace). Anything Lightroom
//! changed since wins, unless the user has just made a newer change in shotseer ([`Force`]).
//!
//! Lightroom reads sidecars only for raw files (`DSC00611.xmp`, never `DSC00611.ARW.xmp`) and for
//! DNGs when the sidecar is newer than the DNG; JPEG/HEIC/TIFF metadata it reads only from inside
//! the file, which shotseer never modifies, so those are skipped.

pub mod doc;
pub mod regions;

use crate::develop::Edit;
use anyhow::{Context, Result};
use doc::{Doc, Elem, Node, RDF};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";
pub const NS_XMPDM: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
pub const NS_CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
pub const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
pub const NS_LR: &str = "http://ns.adobe.com/lightroom/1.0/";
pub const NS_PS: &str = "http://ns.adobe.com/photoshop/1.0/";
pub const NS_IPTC: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
/// LightCraft's namespace (`lc:flag`, `lc:settings`, `lc:location`): found by this URI, whatever prefix a
/// sidecar binds it to. Shotseer owns only `lc:flag`; `lc:settings` stays byte for byte.
pub const NS_LC: &str = "http://ns.lightcraft.app/lc/1.0/";
pub const NS_EXIF: &str = "http://ns.adobe.com/exif/1.0/";
/// Shotseer's own bookkeeping: what it last wrote, so it can tell its values from Lightroom's.
pub const NS_SIFT: &str = "http://shotseer.github.io/ns/1.0/";

/// The keyword parent AI tags live under in Lightroom (`shotseer|beach`).
pub const KEYWORD_ROOT: &str = "shotseer";
/// Lightroom Classic's current process version (written only when a sidecar has none).
const PROCESS_VERSION: &str = "15.4";

fn prefix_for(uri: &str) -> &'static str {
    match uri {
        NS_XMP => "xmp",
        NS_XMPDM => "xmpDM",
        NS_CRS => "crs",
        NS_DC => "dc",
        NS_LR => "lr",
        NS_PS => "photoshop",
        NS_IPTC => "Iptc4xmpCore",
        NS_SIFT => "shotseer",
        NS_LC => "lc",
        regions::NS_MWG_RS => "mwg-rs",
        _ => "ns",
    }
}

// ---------- what shotseer wants in a sidecar ----------

/// AI tags for a photo.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Tags {
    /// Not wanted: any shotseer keywords shotseer wrote earlier are taken out again.
    #[default]
    Off,
    /// Wanted but not known (no AI model, photo not indexed yet): leave whatever is there.
    Unknown,
    Set(Vec<String>),
}

#[derive(Debug, Clone, Default)]
pub struct Want {
    /// "pick" / "reject" / none.
    pub flag: Option<String>,
    /// 1–5 stars, or none.
    pub rating: Option<u8>,
    /// A colour label ("Red" … "Purple"), or none.
    pub label: Option<String>,
    pub edit: Edit,
    pub tags: Tags,
    /// Names of the people in it (People, opt-in), as keywords under `People|`.
    pub people: Tags,
    /// The user's keywords, hierarchical (`Places|Sydney`); None: shotseer has none for this photo.
    pub keywords: Option<Vec<String>>,
    /// Stream G (P-X1): named faces as MWG regions (only while names are shared).
    pub faces: regions::Faces,
    pub iptc: crate::library::Iptc,
    /// The photo as shotseer shows it: width / height, and its EXIF orientation. Needed only for
    /// a straightened or cropped edit (Lightroom's crop is in the sensor's orientation).
    pub frame: Option<(f64, u16)>,
}

/// The user has just changed this in shotseer: it is newer than whatever Lightroom wrote.
#[derive(Debug, Clone, Copy, Default)]
pub struct Force {
    pub flag: bool,
    pub rating: bool,
    pub label: bool,
    pub develop: bool,
    pub keywords: bool,
    pub iptc: bool,
}

/// The result of merging what shotseer wants into a sidecar.
#[derive(Debug, Clone, Default)]
pub struct Merged {
    /// The new sidecar, or `None` when nothing changes (or nothing needs writing at all).
    pub xml: Option<String>,
    /// What changed, for people ("flag pick", "develop", "keywords").
    pub changes: Vec<String>,
    /// What shotseer left alone because Lightroom's value is newer, or couldn't carry over.
    pub kept: Vec<String>,
}

// ---------- property access on an XMP tree ----------

enum Loc {
    Attr(Vec<usize>, usize),
    Child(Vec<usize>, usize),
}

fn find(d: &Doc, uri: &str, local: &str) -> Option<Loc> {
    for (path, scope) in d.descriptions() {
        let e = d.elem(&path);
        if let Some(i) = e.attrs.iter().position(|a| {
            let (u, l) = scope.resolve(&a.name);
            u == uri && l == local
        }) {
            return Some(Loc::Attr(path, i));
        }
        for (i, c) in e.child_elems() {
            let (u, l) = scope.with(c).resolve(&c.name);
            if u == uri && l == local {
                return Some(Loc::Child(path, i));
            }
        }
    }
    None
}

fn child<'a>(d: &'a Doc, path: &[usize], i: usize) -> &'a Elem {
    match &d.elem(path).children[i] {
        Node::Elem(e) => e,
        _ => unreachable!(),
    }
}

fn child_mut<'a>(d: &'a mut Doc, path: &[usize], i: usize) -> &'a mut Elem {
    match &mut d.elem_mut(path).children[i] {
        Node::Elem(e) => e,
        _ => unreachable!(),
    }
}

/// A simple property's value (attribute or element form).
fn get(d: &Doc, uri: &str, local: &str) -> Option<String> {
    match find(d, uri, local)? {
        Loc::Attr(p, i) => Some(d.elem(&p).attrs[i].value()),
        Loc::Child(p, i) => {
            let c = child(d, &p, i);
            (c.child_elems().next().is_none()).then(|| c.text())
        }
    }
}

/// The description new properties of `uri` go into, declaring the namespace there if needed.
/// Returns its path and the prefix to use.
fn home_for(d: &mut Doc, uri: &str) -> Result<(Vec<usize>, String)> {
    let descs = d.descriptions();
    if let Some((p, sc)) = descs.iter().find(|(_, sc)| sc.prefix_for(uri).is_some()) {
        return Ok((p.clone(), sc.prefix_for(uri).unwrap_or_default().to_string()));
    }
    let (p, sc) = descs.into_iter().next().context("the XMP has no rdf:Description")?;
    let want = prefix_for(uri);
    let mut pfx = want.to_string();
    let mut n = 1;
    while sc.has_prefix(&pfx) {
        n += 1;
        pfx = format!("{want}{n}");
    }
    d.elem_mut(&p).push_attr(&format!("xmlns:{pfx}"), uri);
    Ok((p, pfx))
}

/// Set a simple property, keeping its place and form if it exists. Returns whether it changed.
fn set(d: &mut Doc, uri: &str, local: &str, value: &str) -> Result<bool> {
    if get(d, uri, local).as_deref() == Some(value) {
        return Ok(false);
    }
    match find(d, uri, local) {
        Some(Loc::Attr(p, i)) => d.elem_mut(&p).set_attr_value(i, value),
        Some(Loc::Child(p, i)) => {
            let c = child_mut(d, &p, i);
            if c.empty {
                // `<crs:X/>`: rewrite as an attribute instead.
                d.elem_mut(&p).remove_child(i);
                return set(d, uri, local, value);
            }
            c.children = vec![Node::Text(doc::escape(value, false))];
        }
        None => {
            let (p, pfx) = home_for(d, uri)?;
            d.elem_mut(&p).push_attr(&format!("{pfx}:{local}"), value);
        }
    }
    Ok(true)
}

fn remove(d: &mut Doc, uri: &str, local: &str) -> bool {
    match find(d, uri, local) {
        Some(Loc::Attr(p, i)) => d.elem_mut(&p).remove_attr(i),
        Some(Loc::Child(p, i)) => d.elem_mut(&p).remove_child(i),
        None => return false,
    }
    true
}

/// The items of an array property (`rdf:Bag` / `rdf:Seq` / `rdf:Alt`).
fn bag(d: &Doc, uri: &str, local: &str) -> Vec<String> {
    let Some(Loc::Child(p, i)) = find(d, uri, local) else { return vec![] };
    let prop = child(d, &p, i);
    prop.child_elems().flat_map(|(_, arr)| arr.child_elems().map(|(_, li)| li.text()).collect::<Vec<_>>()).collect()
}

/// Take items out of an array property and add others, leaving every other item as it was.
/// A bag left empty is removed; a missing one is created.
fn edit_bag(d: &mut Doc, uri: &str, local: &str, drop: &dyn Fn(&str) -> bool, add: &[String]) -> Result<()> {
    match find(d, uri, local) {
        Some(Loc::Child(p, i)) => {
            let indent = d.indent_of(&[p.as_slice(), &[i]].concat());
            let prop = child_mut(d, &p, i);
            let Some(ai) = prop.child_elems().map(|(j, _)| j).next() else { return Ok(()) };
            let Node::Elem(arr) = &mut prop.children[ai] else { unreachable!() };
            let gone: Vec<usize> = arr.child_elems().filter(|(_, li)| drop(&li.text())).map(|(j, _)| j).collect();
            for j in gone.into_iter().rev() {
                arr.remove_child(j);
            }
            let rdf = arr.name.split_once(':').map(|(p, _)| p.to_string()).unwrap_or_else(|| "rdf".into());
            let arr_indent = format!("{indent} ");
            for a in add {
                arr.push_child(doc::fragment(&format!("<{rdf}:li>{}</{rdf}:li>", doc::escape(a, false)))?, &arr_indent);
            }
            if arr.child_elems().next().is_none() {
                d.elem_mut(&p).remove_child(i);
            }
        }
        // Not an array (malformed): leave it rather than guess.
        Some(Loc::Attr(..)) => {}
        None if !add.is_empty() => {
            let (p, pfx) = home_for(d, uri)?;
            let rdf = d.descriptions().into_iter().find(|(q, _)| *q == p).and_then(|(_, sc)| sc.prefix_for(RDF).map(String::from));
            let rdf = rdf.unwrap_or_else(|| "rdf".into());
            let ind = {
                let base = d.indent_of(&p);
                format!("{base} ")
            };
            let mut xml = format!("<{pfx}:{local}>{ind} <{rdf}:Bag>");
            for a in add {
                xml.push_str(&format!("{ind}  <{rdf}:li>{}</{rdf}:li>", doc::escape(a, false)));
            }
            xml.push_str(&format!("{ind} </{rdf}:Bag>{ind}</{pfx}:{local}>"));
            let base = d.indent_of(&p);
            d.elem_mut(&p).push_child(doc::fragment(&xml)?, &base);
        }
        None => {}
    }
    Ok(())
}

/// How a property is written: a simple value, a language alternative (`rdf:Alt`, the
/// `x-default` item) or an ordered list (`rdf:Seq`, its first item).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Form {
    Plain,
    Alt,
    Seq,
}

/// The item of an array property that holds its value: `x-default` (or the first) for an Alt, the first otherwise.
fn value_item(arr: &Elem) -> Option<usize> {
    arr.child_elems()
        .find(|(_, li)| li.attr("xml:lang").is_some_and(|a| a.value() == "x-default"))
        .or_else(|| arr.child_elems().next())
        .map(|(i, _)| i)
}

fn get_form(d: &Doc, uri: &str, local: &str, form: Form) -> Option<String> {
    if form == Form::Plain {
        return get(d, uri, local);
    }
    match find(d, uri, local)? {
        Loc::Attr(p, i) => Some(d.elem(&p).attrs[i].value()),
        Loc::Child(p, i) => {
            let arr = child(d, &p, i).child_elems().next()?.1;
            match &arr.children[value_item(arr)?] {
                Node::Elem(li) => Some(li.text()),
                _ => None,
            }
        }
    }
}

/// Set a property in its form, keeping its place (and every other language of an Alt).
fn set_form(d: &mut Doc, uri: &str, local: &str, form: Form, value: &str) -> Result<bool> {
    if form == Form::Plain {
        return set(d, uri, local, value);
    }
    if get_form(d, uri, local, form).as_deref() == Some(value) {
        return Ok(false);
    }
    if let Some(Loc::Child(p, i)) = find(d, uri, local) {
        let indent = d.indent_of(&[p.as_slice(), &[i]].concat());
        let prop = child_mut(d, &p, i);
        let ai = prop.child_elems().map(|(j, _)| j).next();
        if let Some(ai) = ai {
            let Node::Elem(arr) = &mut prop.children[ai] else { unreachable!() };
            match value_item(arr) {
                Some(li) => {
                    let Node::Elem(li) = &mut arr.children[li] else { unreachable!() };
                    li.children = vec![Node::Text(doc::escape(value, false))];
                }
                None => {
                    let rdf = arr.name.split_once(':').map(|(p, _)| p.to_string()).unwrap_or_else(|| "rdf".into());
                    let lang = if form == Form::Alt { " xml:lang=\"x-default\"" } else { "" };
                    arr.push_child(
                        doc::fragment(&format!("<{rdf}:li{lang}>{}</{rdf}:li>", doc::escape(value, false)))?,
                        &format!("{indent} "),
                    );
                }
            }
            return Ok(true);
        }
    }
    // Missing (or in a form shotseer doesn't edit in place): write it afresh.
    remove(d, uri, local);
    let (p, pfx) = home_for(d, uri)?;
    let rdf = d.descriptions().into_iter().find(|(q, _)| *q == p).and_then(|(_, sc)| sc.prefix_for(RDF).map(String::from));
    let rdf = rdf.unwrap_or_else(|| "rdf".into());
    let base = d.indent_of(&p);
    let ind = format!("{base} ");
    let (arr, lang) = if form == Form::Alt { ("Alt", " xml:lang=\"x-default\"") } else { ("Seq", "") };
    let xml = format!(
        "<{pfx}:{local}>{ind} <{rdf}:{arr}>{ind}  <{rdf}:li{lang}>{}</{rdf}:li>{ind} </{rdf}:{arr}>{ind}</{pfx}:{local}>",
        doc::escape(value, false)
    );
    d.elem_mut(&p).push_child(doc::fragment(&xml)?, &base);
    Ok(true)
}

// ---------- Lightroom's numbers from shotseer's ----------

/// Lightroom's crop: corners in the unrotated photo, in the sensor's orientation (0…1), plus the
/// straighten angle. `(L, T)` and `(R, B)` are where the crop's own top-left and bottom-right
/// corners fall on the original: `source = R(CropAngle) · frame` about the centre (y down),
/// checked against crops Lightroom made (see the tests).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LrCrop {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
    pub angle: f64,
}

/// A display-space point (0…1) of a photo shown with EXIF `orientation` → the same point on the
/// sensor-oriented image (what [`crate::preview::orient`] turns into the display).
fn to_sensor(u: f64, v: f64, orientation: u16) -> (f64, f64) {
    match orientation {
        2 => (1.0 - u, v),
        3 => (1.0 - u, 1.0 - v),
        4 => (u, 1.0 - v),
        5 => (v, u),
        6 => (v, 1.0 - u),
        7 => (1.0 - v, 1.0 - u),
        8 => (1.0 - v, u),
        _ => (u, v),
    }
}

pub fn lr_crop(e: &Edit, aspect: f64, orientation: u16) -> Option<LrCrop> {
    let e = e.sanitize();
    if e.angle == 0.0 && e.crop.is_none() {
        return None;
    }
    let [x, y, w, h] = e.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]).map(f64::from);
    let (a, b) = (to_sensor(x, y, orientation), to_sensor(x + w, y + h, orientation));
    let (s0, s1, t0, t1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
    let swap = (5..=8).contains(&orientation);
    let mirror = matches!(orientation, 2 | 4 | 5 | 7);
    let (sw, sh) = if swap { (1.0, aspect) } else { (aspect, 1.0) };
    // shotseer: source = R(-angle) · frame / k (clockwise-positive angle); Lightroom: R(CropAngle).
    let angle = if mirror { e.angle as f64 } else { -(e.angle as f64) };
    let k = crate::develop::fill_scale(sw as f32, sh as f32, e.angle) as f64;
    let (sin, cos) = angle.to_radians().sin_cos();
    let corner = |fx: f64, fy: f64| {
        let (px, py) = ((fx - 0.5) * sw / k, (fy - 0.5) * sh / k);
        ((px * cos - py * sin) / sw + 0.5, (px * sin + py * cos) / sh + 0.5)
    };
    let (left, top) = corner(s0, t0);
    let (right, bottom) = corner(s1, t1);
    let c = |v: f64| v.clamp(0.0, 1.0);
    Some(LrCrop { top: c(top), left: c(left), bottom: c(bottom), right: c(right), angle })
}

/// Lightroom's absolute white balance for a raw, from its as-shot values and shotseer's relative
/// temp/tint. shotseer multiplies red by 1+0.004·temp and blue by 1−0.004·temp; on the Planckian
/// locus ln(R/B) moves about 0.00736 per mired (Wien, 610 vs 465 nm), so the shift is converted in
/// mireds. Tint is taken 1:1 (shotseer ±100 within Lightroom's ±150).
pub fn lr_white_balance(as_shot_k: f64, as_shot_tint: f64, temp: f32, tint: f32) -> (f64, f64) {
    let t = temp as f64 * 0.004;
    let shift = ((1.0 + t) / (1.0 - t)).ln() / 0.00736;
    let mired = 1e6 / as_shot_k.clamp(2000.0, 50000.0) - shift;
    let k = if mired <= 20.0 { 50000.0 } else { (1e6 / mired).clamp(2000.0, 50000.0) };
    (k.round(), (as_shot_tint + tint as f64).round().clamp(-150.0, 150.0))
}

/// [`to_sensor`] backwards: a point on the sensor-oriented image → where the display shows it.
fn from_sensor(s: f64, t: f64, orientation: u16) -> (f64, f64) {
    match orientation {
        2 => (1.0 - s, t),
        3 => (1.0 - s, 1.0 - t),
        4 => (s, 1.0 - t),
        5 => (t, s),
        6 => (1.0 - t, s),
        7 => (1.0 - t, 1.0 - s),
        8 => (t, 1.0 - s),
        _ => (s, t),
    }
}

/// [`lr_crop`] backwards: Lightroom's crop corners and angle → shotseer's straighten angle and crop (of
/// the straightened, auto-filled frame, as the display shows it). `None` crop: the whole frame.
pub fn edit_crop(c: &LrCrop, aspect: f64, orientation: u16) -> (f32, Option<[f32; 4]>) {
    let swap = (5..=8).contains(&orientation);
    let mirror = matches!(orientation, 2 | 4 | 5 | 7);
    let (sw, sh) = if swap { (1.0, aspect) } else { (aspect, 1.0) };
    let angle = if mirror { c.angle } else { -c.angle };
    let k = crate::develop::fill_scale(sw as f32, sh as f32, angle as f32) as f64;
    let (sin, cos) = c.angle.to_radians().sin_cos();
    let frame = |x: f64, y: f64| {
        let (qx, qy) = ((x - 0.5) * sw, (y - 0.5) * sh);
        let (px, py) = (qx * cos + qy * sin, -qx * sin + qy * cos);
        from_sensor(px * k / sw + 0.5, py * k / sh + 0.5, orientation)
    };
    let (a, b) = (frame(c.left, c.top), frame(c.right, c.bottom));
    let (x0, x1, y0, y1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
    let whole = x0 < 1e-3 && y0 < 1e-3 && x1 > 1.0 - 1e-3 && y1 > 1.0 - 1e-3;
    let crop = (!whole).then(|| crate::develop::clamp_crop([x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32])).flatten();
    (angle as f32, crop)
}

/// [`lr_white_balance`] backwards: Lightroom's absolute temperature/tint and the raw's as-shot values →
/// shotseer's relative temp/tint.
pub fn edit_white_balance(as_shot_k: f64, as_shot_tint: f64, k: f64, tint: f64) -> (f32, f32) {
    let shift = 1e6 / as_shot_k.clamp(2000.0, 50000.0) - 1e6 / k.clamp(2000.0, 50000.0);
    let q = (shift * 0.00736).exp();
    let t = (q - 1.0) / (q + 1.0);
    ((t / 0.004) as f32, (tint - as_shot_tint) as f32)
}

/// Lightroom's develop settings read back (ADR 0019): the basics shotseer has (tone, white balance,
/// crop) as an [`Edit`], for a photo shotseer hasn't edited. Shown as the develop panel's starting point,
/// never saved until the user changes something.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct LightroomEdit {
    pub edit: Edit,
    /// What Lightroom set that couldn't be carried, in words.
    pub not_carried: Vec<String>,
}

/// Read Lightroom's `crs:` basics from a sidecar. `frame` is the photo as shotseer shows it (width /
/// height, EXIF orientation), needed only for a crop and heal spots. `None`: nothing shotseer can
/// show (no settings, all neutral, or a packet whose settings are already in the pixels,
/// `crs:AlreadyApplied`). Heal spots come back unmatched in colour (see [`lightroom_edit_for`]).
pub fn lightroom_edit(xml: &str, frame: Option<(f64, u16)>) -> Option<LightroomEdit> {
    lightroom_edit_parts(xml, frame).map(|(l, _)| l)
}

/// [`lightroom_edit`], with which of its spots are Lightroom heals (colour matched to their
/// surround when rendered) rather than clones.
fn lightroom_edit_parts(xml: &str, frame: Option<(f64, u16)>) -> Option<(LightroomEdit, Vec<bool>)> {
    let d = Doc::parse(xml).ok()?;
    let crs = |k: &str| get(&d, NS_CRS, k);
    if crs("AlreadyApplied").is_some_and(|v| v.trim().eq_ignore_ascii_case("true")) {
        return None;
    }
    let n = |k: &str| crs(k).and_then(|v| num(&v)).unwrap_or(0.0) as f32;
    let mut e = Edit {
        exposure: n("Exposure2012"),
        contrast: n("Contrast2012"),
        highlights: n("Highlights2012"),
        shadows: n("Shadows2012"),
        vibrance: n("Vibrance"),
        saturation: n("Saturation"),
        vignette: n("PostCropVignetteAmount"),
        ..Edit::default()
    };
    if e.vignette != 0.0 {
        let around = |k: &str| crs(k).and_then(|v| num(&v)).map_or(0.0, |v| ((v - 50.0) * 2.0) as f32);
        e.vignette_mid = around("PostCropVignetteMidpoint");
        e.vignette_feather = around("PostCropVignetteFeather");
        e.vignette_round = n("PostCropVignetteRoundness");
        e.vignette_highlights = n("PostCropVignetteHighlightContrast");
    }
    let mut not_carried = vec![];
    let wb = crs("WhiteBalance").map(|v| v.trim().to_string());
    if wb.as_deref().is_some_and(|v| !v.eq_ignore_ascii_case("As Shot"))
        && let (Some(k), Some(t)) = (crs("Temperature").and_then(|v| num(&v)), crs("Tint").and_then(|v| num(&v)))
    {
        // The raw's as-shot white: Shotseer's own note of it, else the one newer Lightroom writes.
        let as_shot = get(&d, NS_SIFT, "AsShot")
            .and_then(|s| s.split_once(';').and_then(|(k, t)| Some((num(k)?, num(t)?))))
            .or_else(|| Some((crs("AsShotTemperature").and_then(|v| num(&v))?, crs("AsShotTint").and_then(|v| num(&v)).unwrap_or(0.0))));
        match as_shot {
            Some((ak, at)) => (e.temp, e.tint) = edit_white_balance(ak, at, k, t),
            None => not_carried.push(format!("white balance ({k} K, tint {t}): the sidecar doesn't say the photo's as-shot white")),
        }
    }
    if crs("HasCrop").is_some_and(|v| v.trim().eq_ignore_ascii_case("true")) {
        let f = |k: &str, dflt: f64| crs(k).and_then(|v| num(&v)).unwrap_or(dflt).clamp(0.0, 1.0);
        let c = LrCrop {
            top: f("CropTop", 0.0),
            left: f("CropLeft", 0.0),
            bottom: f("CropBottom", 1.0),
            right: f("CropRight", 1.0),
            angle: crs("CropAngle").and_then(|v| num(&v)).unwrap_or(0.0).clamp(-45.0, 45.0),
        };
        match frame {
            Some((aspect, o)) if c.right > c.left && c.bottom > c.top => (e.angle, e.crop) = edit_crop(&c, aspect, o),
            Some(_) => not_carried.push("crop: Lightroom's crop is empty".into()),
            None => not_carried.push("crop: couldn't read the photo's size".into()),
        }
    }
    let (spots, heals) = lightroom_spots(&d, frame, &mut not_carried);
    e.spots = spots;
    let edit = e.sanitize();
    (!edit.is_identity() || !not_carried.is_empty()).then_some((LightroomEdit { edit, not_carried }, heals))
}

/// [`lightroom_edit`] for a photo, from its sidecar (raws and DNGs: the files Lightroom keeps a sidecar
/// for). Reads only; decodes the photo only when the sidecar has a crop or spots, and then matches
/// Lightroom's heal spots to their surround in colour, as Lightroom does (cached per photo and
/// sidecar, since every render asks).
pub fn lightroom_edit_for(photo: &Path) -> Option<LightroomEdit> {
    let Target::Sidecar(sidecar, _) = target(photo) else { return None };
    let xml = std::fs::read_to_string(sidecar).ok()?;
    let spotted = xml.contains("RetouchAreas") || xml.contains("RetouchInfo");
    let cropped = xml.contains("HasCrop")
        && Doc::parse(&xml).ok().is_some_and(|d| get(&d, NS_CRS, "HasCrop").is_some_and(|v| v.trim().eq_ignore_ascii_case("true")));
    let (mut l, heals) = lightroom_edit_parts(&xml, if cropped || spotted { frame_of(photo) } else { None })?;
    if heals.iter().any(|h| *h) {
        l.edit.spots = matched_heals(photo, &xml, &l.edit.spots, &heals);
    }
    Some(l)
}

/// Lightroom's heal spots matched in colour to their surround (`dust::hand`, the hand spot's own
/// matching, source kept where Lightroom put it); clones as they are. Unreadable photo: unmatched.
fn matched_heals(photo: &Path, xml: &str, spots: &[crate::dust::Spot], heals: &[bool]) -> Vec<crate::dust::Spot> {
    type Key = (PathBuf, Option<std::time::SystemTime>, [u8; 32]);
    static CACHE: std::sync::Mutex<Vec<(Key, Vec<crate::dust::Spot>)>> = std::sync::Mutex::new(Vec::new());
    let key = (photo.to_path_buf(), std::fs::metadata(photo).and_then(|m| m.modified()).ok(), *blake3::hash(xml.as_bytes()).as_bytes());
    if let Some((_, v)) = CACHE.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(k, _)| *k == key) {
        return v.clone();
    }
    let Some(shot) = crate::dust::load(photo) else { return spots.to_vec() };
    let out: Vec<crate::dust::Spot> = spots
        .iter()
        .zip(heals)
        .map(|(s, &heal)| match (heal, s.heal) {
            (true, Some(h)) => crate::dust::hand::heal(&shot.img, s, spots, Some([h.dx, h.dy])).unwrap_or(*s),
            _ => *s,
        })
        .collect();
    let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if c.len() >= 32 {
        c.remove(0);
    }
    c.push((key, out.clone()));
    out
}

// ---------- Lightroom's spot removal read back (crs:RetouchAreas, crs:RetouchInfo) ----------

/// A struct field (attribute, or a child element holding only text) of `e`; `scope` is the one `e` sits in.
fn field(e: &Elem, scope: &doc::Scope, uri: &str, local: &str) -> Option<String> {
    let sc = scope.with(e);
    if let Some(a) = e.attrs.iter().find(|a| sc.resolve(&a.name) == (uri.to_string(), local)) {
        return Some(a.value());
    }
    e.child_elems()
        .find(|(_, c)| sc.with(c).resolve(&c.name) == (uri.to_string(), local) && c.child_elems().next().is_none())
        .map(|(_, c)| c.text())
}

/// The items of the `rdf:Seq` / `Bag` / `Alt` inside property element `p` (in `scope`): each item's
/// struct (the `rdf:li` itself with `rdf:parseType="Resource"` or attributes, else its
/// `rdf:Description`), with the scope it sits in.
fn items<'a>(p: &'a Elem, scope: &doc::Scope) -> Vec<(&'a Elem, doc::Scope)> {
    let sc = scope.with(p);
    let is = |e: &Elem, s: &doc::Scope, names: &[&str]| {
        let (u, l) = s.with(e).resolve(&e.name);
        u == RDF && names.contains(&l)
    };
    let Some((_, seq)) = p.child_elems().find(|(_, c)| is(c, &sc, &["Seq", "Bag", "Alt"])) else { return vec![] };
    let ssc = sc.with(seq);
    seq.child_elems()
        .filter(|(_, li)| is(li, &ssc, &["li"]))
        .map(|(_, li)| {
            let lsc = ssc.with(li);
            match li.child_elems().find(|(_, c)| is(c, &lsc, &["Description"])) {
                Some((_, d)) => (d, lsc),
                None => (li, ssc.clone()),
            }
        })
        .collect()
}

/// Lightroom's spot removal as shotseer's hand spots (J5-11; docs/research/dust/lightroom-retouch-areas.md):
/// heal and clone circles (`crs:RetouchAreas`, else the older `crs:RetouchInfo`) are in the same
/// sensor coordinates as shotseer's spots, their size is the disc's radius over the long edge (where
/// a hand spot's feather ends too) and their source is absolute (`SourceX`, `OffsetY`). Brush strokes
/// (`Mask/Paint`) and the Remove tool (`heal_patchmatch`, whose fill isn't in the XMP) aren't carried,
/// and are said. `frame`: the photo as shown (aspect, orientation), for the source offset. Returns the
/// spots and, for each, whether it is a heal (colour matched) rather than a clone.
fn lightroom_spots(d: &Doc, frame: Option<(f64, u16)>, not_carried: &mut Vec<String>) -> (Vec<crate::dust::Spot>, Vec<bool>) {
    let mut circles: Vec<(f64, f64, f64, f64, f64, bool)> = vec![];
    let (mut brushes, mut removes, mut other) = (0usize, 0usize, 0usize);
    let mut found_areas = false;
    let num_of = |v: Option<String>| v.and_then(|v| num(&v));
    for (path, scope) in d.descriptions() {
        let desc = d.elem(&path);
        for (_, p) in desc.child_elems() {
            if scope.with(p).resolve(&p.name) != (NS_CRS.to_string(), "RetouchAreas") {
                continue;
            }
            found_areas = true;
            for (area, asc) in items(p, &scope) {
                let f = |k: &str| field(area, &asc, NS_CRS, k);
                let kind = f("SpotType").unwrap_or_default().trim().to_ascii_lowercase();
                if kind == "heal_patchmatch" {
                    removes += 1;
                    continue;
                }
                if kind != "heal" && kind != "clone" {
                    other += 1;
                    continue;
                }
                let asc2 = asc.with(area);
                let masks: Vec<(&Elem, doc::Scope)> = area
                    .child_elems()
                    .find(|(_, c)| asc2.with(c).resolve(&c.name) == (NS_CRS.to_string(), "Masks"))
                    .map(|(_, m)| items(m, &asc2))
                    .unwrap_or_default();
                let live: Vec<&(&Elem, doc::Scope)> = masks
                    .iter()
                    .filter(|(m, ms)| {
                        let g = |k: &str| field(m, ms, NS_CRS, k);
                        !g("MaskActive").is_some_and(|v| v.trim().eq_ignore_ascii_case("false"))
                            && !g("MaskInverted").is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
                            && num_of(g("MaskValue")).is_none_or(|v| v > 0.0)
                    })
                    .collect();
                let ellipse = match live.as_slice() {
                    [(m, ms)] if field(m, ms, NS_CRS, "What").is_some_and(|w| w.trim() == "Mask/Ellipse") => Some((m, ms)),
                    _ => None,
                };
                let Some((m, ms)) = ellipse else {
                    brushes += 1;
                    continue;
                };
                let g = |k: &str| num_of(field(m, ms, NS_CRS, k));
                let (Some(x), Some(y), Some(sx), Some(sy)) = (g("X"), g("Y"), num_of(f("SourceX")), num_of(f("OffsetY"))) else {
                    other += 1;
                    continue;
                };
                let size = g("SizeX").unwrap_or(0.0).max(g("SizeY").unwrap_or(0.0));
                circles.push((x, y, size, sx, sy, kind == "heal"));
            }
        }
    }
    if !found_areas {
        // ACR before 17 wrote the circles again as strings (the same values); newer ones write none.
        let info = d.descriptions().into_iter().find_map(|(path, scope)| {
            d.elem(&path)
                .child_elems()
                .find(|(_, c)| scope.with(c).resolve(&c.name) == (NS_CRS.to_string(), "RetouchInfo"))
                .map(|(_, c)| items(c, &scope).into_iter().map(|(li, _)| li.text()).collect::<Vec<_>>())
        });
        for line in info.unwrap_or_default() {
            let kv: HashMap<String, f64> = line
                .split(',')
                .filter_map(|p| p.split_once('=').and_then(|(k, v)| Some((k.trim().to_ascii_lowercase(), num(v.trim())?))))
                .collect();
            let kind =
                line.split(',').find_map(|p| p.split_once('=').filter(|(k, _)| k.trim() == "spotType").map(|(_, v)| v.trim().to_string()));
            match (kv.get("centerx"), kv.get("centery"), kv.get("radius"), kv.get("sourcex"), kv.get("sourcey")) {
                (Some(&x), Some(&y), Some(&r), Some(&sx), Some(&sy)) => circles.push((x, y, r, sx, sy, kind.as_deref() != Some("clone"))),
                _ => other += usize::from(!line.trim().is_empty()),
            }
        }
    }
    for (n, what) in [
        (brushes, "Lightroom's brushed spot removal"),
        (removes, "Lightroom's Remove tool (its fill isn't in the sidecar)"),
        (other, "spot removal shotseer can't read"),
    ] {
        if n > 0 {
            not_carried.push(format!("{what} ({n})"));
        }
    }
    if circles.is_empty() {
        return (vec![], vec![]);
    }
    let Some((aspect, o)) = frame else {
        not_carried.push(format!("spot removal ({}): couldn't read the photo's size", circles.len()));
        return (vec![], vec![]);
    };
    let aspect = if (5..=8).contains(&o) { 1.0 / aspect } else { aspect }; // the sensor's
    let (fw, fh) = if aspect >= 1.0 { (1.0, 1.0 / aspect) } else { (aspect, 1.0) }; // fractions of the long edge
    let mut spots = vec![];
    let mut heals = vec![];
    for (x, y, size, sx, sy, heal) in circles {
        let mut s = crate::dust::Spot::hand(x as f32, y as f32, size as f32);
        s.heal = Some(crate::dust::Heal {
            dx: ((sx - x) * fw) as f32,
            dy: ((sy - y) * fh) as f32,
            reach: crate::dust::remove::HAND_REACH,
            fixed: true,
            ..Default::default()
        });
        if let Some(s) = s.sanitize() {
            spots.push(s);
            heals.push(heal);
        }
    }
    (spots, heals)
}

fn fmt_int(v: f64) -> String {
    let r = v.round() as i64;
    if r == 0 { "0".into() } else { format!("{r:+}") }
}

fn fmt_frac(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// The develop settings shotseer owns, in the order it writes them.
const TONE: &[&str] = &["Exposure2012", "Contrast2012", "Highlights2012", "Shadows2012", "Vibrance", "Saturation"];
const WB: &[&str] = &["WhiteBalance", "Temperature", "Tint"];
const CROP: &[&str] = &["HasCrop", "CropTop", "CropLeft", "CropBottom", "CropRight", "CropAngle"];
/// Process 2's tools Lightroom has a field for (stream AIEDIT), written only when set (or once set):
/// Blacks, and HSL purple/magenta saturation and luminance, orange luminance, saturation and hue for skin. Highlight
/// roll-off and the subject mask have no clean Lightroom equivalent: `shotseer:Edit` carries them.
/// Not part of the "Lightroom's settings untouched" check: Lightroom's defaults set Blacks per camera.
const GRADE: &[&str] = &[
    "Blacks2012",
    "SaturationAdjustmentPurple",
    "SaturationAdjustmentMagenta",
    "LuminanceAdjustmentPurple",
    "LuminanceAdjustmentMagenta",
    "LuminanceAdjustmentOrange",
    "SaturationAdjustmentOrange",
    "HueAdjustmentOrange",
];

/// Process 3's Pop and Sheen as Lightroom's Clarity and Texture (stream POP): written only without a
/// subject mask (Lightroom would apply them to the whole frame), and only when set (or once set).
const PRESENCE: &[&str] = &["Clarity2012", "Texture"];

/// Is Lightroom's value for a property shotseer owns still the default?
fn neutral(key: &str, v: Option<&str>) -> bool {
    let Some(v) = v else { return true };
    match key {
        "WhiteBalance" => v.eq_ignore_ascii_case("As Shot"),
        "HasCrop" => v.eq_ignore_ascii_case("False"),
        // Meaningful only with HasCrop / a custom white balance.
        "Temperature" | "Tint" | "CropTop" | "CropLeft" | "CropBottom" | "CropRight" | "CropAngle" => true,
        // Meaningful only with a vignette amount.
        "PostCropVignetteMidpoint" | "PostCropVignetteFeather" | "PostCropVignetteStyle" | "PostCropVignetteHighlightContrast" => true,
        _ => num(v).is_some_and(|n| n == 0.0),
    }
}

fn num(v: &str) -> Option<f64> {
    v.trim().trim_start_matches('+').parse().ok()
}

fn same(a: Option<&str>, b: &str) -> bool {
    match (a.and_then(num), num(b)) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-3,
        _ => a.is_some_and(|a| a.trim().eq_ignore_ascii_case(b.trim())),
    }
}

fn parse_marker(s: &str) -> Vec<(String, String)> {
    s.split(';').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn marker_str(v: &[(String, String)]) -> String {
    v.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(";")
}

// ---------- the merge ----------

/// A new, empty sidecar like the ones Lightroom writes.
fn skeleton(ext: &str) -> String {
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"shotseer\">\n <rdf:RDF xmlns:rdf=\"{RDF}\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:photoshop=\"{NS_PS}\"\n   photoshop:SidecarForExtension=\"{}\"/>\n </rdf:RDF>\n</x:xmpmeta>\n",
        doc::escape(ext, true)
    )
}

/// Merge what shotseer wants into `existing` (a sidecar's text, or `None` for no sidecar yet).
/// `ext` is the photo's extension ("ARW"); `now` the time for `xmp:MetadataDate`.
pub fn merge(existing: Option<&str>, ext: &str, want: &Want, force: Force, now: &str) -> Result<Merged> {
    let mut d = Doc::parse(existing.unwrap_or(&skeleton(ext)))?;
    if d.descriptions().is_empty() {
        anyhow::bail!("not an XMP packet (no rdf:Description)");
    }
    if let Some(for_ext) = get(&d, NS_PS, "SidecarForExtension")
        && !for_ext.eq_ignore_ascii_case(ext)
    {
        anyhow::bail!("this sidecar belongs to the .{for_ext} file of the same name");
    }
    let mut m = Merged::default();

    // Flag → xmpDM:pick (Lightroom) and lc:flag (LightCraft), as one mark.
    flag_pair(&mut d, want.flag.as_deref(), force.flag, &mut m)?;
    // Stars → xmp:Rating (Lightroom writes 0 for none).
    let stars = want.rating.filter(|r| (1..=5).contains(r)).map(|r| r.to_string());
    let rating =
        Simple { form: Form::Plain, uri: NS_XMP, local: "Rating", marker: "Rating", what: "rating", cleared: Some("0"), name: rating_name };
    simple(&mut d, &rating, stars.as_deref(), force.rating, &mut m)?;
    // Colour label → xmp:Label (Lightroom removes it for none).
    let label = Simple { form: Form::Plain, uri: NS_XMP, local: "Label", marker: "Label", what: "label", cleared: None, name: label_name };
    simple(&mut d, &label, want.label.as_deref(), force.label, &mut m)?;

    // Edit → crs:.
    let kept = m.kept.len();
    develop(&mut d, want, force, &mut m)?;
    // Lens settings travel with the edit: not when Lightroom's own develop settings won.
    if !m.kept[kept..].iter().any(|k| k.starts_with("develop: Lightroom's")) {
        lens_correction(&mut d, want, force, &mut m)?;
    }

    // The whole edit in shotseer's own words, so it travels with the photo (ADR 0020).
    shotseer_edit(&mut d, &want.edit, &mut m)?;

    // AI tags → keywords.
    keywords(&mut d, &want.tags, &AI_KEYWORDS, &mut m)?;
    // People's names → keywords under People| (Lightroom's own convention for people).
    keywords(&mut d, &want.people, &PEOPLE_KEYWORDS, &mut m)?;
    // Named faces → MWG regions (stream G, P-X1).
    regions::merge(&mut d, &want.faces, &mut m)?;
    // The user's keywords and IPTC fields.
    user_keywords(&mut d, want.keywords.as_deref(), force.keywords, &mut m)?;
    iptc(&mut d, &want.iptc, force.iptc, &mut m)?;

    if m.changes.is_empty() {
        // Bookkeeping alone (a marker dropped) isn't worth a write, nor is a sidecar with nothing in it.
        return Ok(Merged { xml: None, ..m });
    }
    set(&mut d, NS_XMP, "MetadataDate", now)?;
    m.xml = Some(d.write());
    Ok(m)
}

/// A one-value property shotseer owns (flag, rating, label).
struct Simple {
    form: Form,
    uri: &'static str,
    local: &'static str,
    /// shotseer's record of the value it last wrote (`shotseer:<marker>`).
    marker: &'static str,
    /// For people: "flag", "rating", "label".
    what: &'static str,
    /// The value that means "none" (written on clearing); `None`: none is no property at all.
    cleared: Option<&'static str>,
    /// A value as people read it.
    name: fn(Option<&str>) -> String,
}

/// Set a [`Simple`] property to `wanted`: only while Lightroom's value is still neutral or exactly
/// what shotseer last wrote, unless the user has just changed it in shotseer (`force`). Clearing
/// touches only a value shotseer wrote.
fn simple(d: &mut Doc, p: &Simple, wanted: Option<&str>, force: bool, m: &mut Merged) -> Result<()> {
    let cur = get_form(d, p.uri, p.local, p.form);
    let ours = get(d, NS_SIFT, p.marker);
    let cur_neutral = cur.as_deref().map(str::trim).is_none_or(|v| v.is_empty() || Some(v) == p.cleared);
    let owned = cur_neutral || (ours.is_some() && cur.as_deref().map(str::trim) == ours.as_deref().map(str::trim));
    match wanted {
        Some(v) if force || owned => {
            if set_form(d, p.uri, p.local, p.form, v)? {
                m.changes.push(format!("{} {}", p.what, (p.name)(Some(v))));
            }
            set(d, NS_SIFT, p.marker, v)?;
        }
        Some(v) => {
            if cur.as_deref().map(str::trim) != Some(v) {
                m.kept.push(format!("{}: Lightroom's ({})", p.what, (p.name)(cur.as_deref())));
            }
        }
        None if ours.is_some() && (force || owned) => {
            if !cur_neutral {
                match p.cleared {
                    Some(c) => {
                        set_form(d, p.uri, p.local, p.form, c)?;
                    }
                    None => {
                        remove(d, p.uri, p.local);
                    }
                }
                m.changes.push(format!("{} cleared", p.what));
            }
            remove(d, NS_SIFT, p.marker);
        }
        None => {}
    }
    Ok(())
}

const PICK: Simple =
    Simple { form: Form::Plain, uri: NS_XMPDM, local: "pick", marker: "Pick", what: "flag", cleared: Some("0"), name: flag_name };
const LC_FLAG: Simple =
    Simple { form: Form::Plain, uri: NS_LC, local: "flag", marker: "LcFlag", what: "flag", cleared: Some("none"), name: lc_flag_name };

/// Is a [`Simple`] property still shotseer's to change: neutral, or exactly what shotseer last wrote?
fn owned(d: &Doc, p: &Simple) -> bool {
    let cur = get_form(d, p.uri, p.local, p.form).map(|v| v.trim().to_string());
    let ours = get(d, NS_SIFT, p.marker).map(|v| v.trim().to_string());
    let neutral = cur.as_deref().is_none_or(|v| v.is_empty() || Some(v) == p.cleared || (p.uri == NS_LC && v.eq_ignore_ascii_case("none")));
    neutral || (ours.is_some() && cur.as_deref().map(str::to_ascii_lowercase) == ours.as_deref().map(str::to_ascii_lowercase))
}

/// The flag, written twice: `xmpDM:pick` for Lightroom and `lc:flag` for LightCraft (ADR 0019). They are
/// one mark, so ownership is decided for the pair: shotseer writes both while both are neutral or still
/// what it last wrote, or when the user has just flagged in shotseer (`force`). If either editor changed
/// its half since, that change is newer than shotseer's unforced value: both halves are left as they are
/// (shotseer never pushes an older flag into one half), and the editor's flag is reported as kept.
fn flag_pair(d: &mut Doc, flag: Option<&str>, force: bool, m: &mut Merged) -> Result<()> {
    let (pick, lc) = match flag {
        Some("pick") => (Some("1"), Some("pick")),
        Some("reject") => (Some("-1"), Some("reject")),
        _ => (None, None),
    };
    // `xmp:Rating="-1"` (LightCraft's and older Lightroom's / Bridge's reject) is always an editor's: Shotseer
    // never writes it. Unforced, it holds the pair like an editor's change to either half.
    let rated_reject = rating_rejects(d);
    let pair_owned = owned(d, &PICK) && owned(d, &LC_FLAG);
    if !force && (!pair_owned || (rated_reject && flag != Some("reject"))) {
        let theirs = sidecar_flag(d, true);
        if flag.is_some() && theirs.as_deref() != flag {
            let who = if !pair_owned && !owned(d, &PICK) {
                "Lightroom's"
            } else if !pair_owned {
                "LightCraft's"
            } else {
                "the rating's (xmp:Rating -1)"
            };
            m.kept.push(format!("flag: {who} ({})", theirs.as_deref().unwrap_or("no flag")));
        }
        return Ok(());
    }
    // One change for people however many halves moved ("flag pick", not twice).
    let mut each = Merged::default();
    simple(d, &PICK, pick, true, &mut each)?;
    simple(d, &LC_FLAG, lc, true, &mut each)?;
    // The reject now lives in the flag (or the user has just changed it): the rating's -1 would read
    // back as a reject over it, so it becomes "no stars" (the stars Shotseer has are written next).
    if rated_reject && set(d, NS_XMP, "Rating", "0")? && each.changes.is_empty() {
        each.changes.push("flag: the rating's reject moved to the flag".into());
    }
    if let Some(c) = each.changes.into_iter().next() {
        m.changes.push(c);
    }
    Ok(())
}

/// Does the sidecar's `xmp:Rating` say "rejected" (-1, as LightCraft, Bridge and Lightroom before 13.2 write it)?
fn rating_rejects(d: &Doc) -> bool {
    get(d, NS_XMP, "Rating").is_some_and(|v| v.trim() == "-1")
}

/// `lc:flag` as LightCraft reads it (its `Flag::parse`): `Some(None)` is a stated "no flag".
fn lc_flag_value(v: &str) -> Option<Option<&'static str>> {
    match v.trim().to_ascii_lowercase().as_str() {
        "pick" | "picked" | "flagged" => Some(Some("pick")),
        "reject" | "rejected" => Some(Some("reject")),
        "none" | "unflagged" | "" => Some(None),
        _ => None,
    }
}

/// `xmpDM:pick` as Lightroom writes it: `Some(None)` is a stated "no flag" (0).
fn pick_value(v: &str) -> Option<Option<&'static str>> {
    match v.trim() {
        "1" => Some(Some("pick")),
        "-1" => Some(Some("reject")),
        "0" | "" => Some(None),
        _ => None,
    }
}

/// The sidecar's flag, from `xmpDM:pick` and `lc:flag` (ADR 0019 addendum). Newest wins, as for every
/// mark: a half that still holds what shotseer last wrote (`shotseer:Pick` / `shotseer:LcFlag`) is older
/// than one an editor changed since, so
/// 1. exactly one half changed by an editor → that half (a cleared flag included);
/// 2. both changed (or no shotseer marker at all) → the same value if they agree; a flag over "no flag"
///    (LightCraft writes `lc:flag="none"` on every save, which mustn't erase a Lightroom pick); if they
///    are a pick and a reject, nothing tells which is newer and Lightroom's `xmpDM:pick` wins;
/// 3. neither changed → what shotseer wrote, unless `theirs_only` (Lightroom/LightCraft marks only).
///
/// `xmp:Rating="-1"` (LightCraft's, Bridge's and older Lightroom's reject; stream D2 addendum) is a third half
/// only an editor writes: below an editor's stated pick or reject in either half, over a stated "no flag",
/// over what shotseer wrote.
pub(crate) fn sidecar_flag(d: &Doc, theirs_only: bool) -> Option<String> {
    let half = |p: &Simple, parse: fn(&str) -> Option<Option<&'static str>>| {
        let raw = get(d, p.uri, p.local)?;
        let v = parse(&raw)?;
        let ours = get(d, NS_SIFT, p.marker).is_some_and(|o| o.trim().eq_ignore_ascii_case(raw.trim()));
        Some((v, ours))
    };
    let (pick, lc) = (half(&PICK, pick_value), half(&LC_FLAG, lc_flag_value));
    let theirs = |h: Option<(Option<&'static str>, bool)>| h.filter(|(_, ours)| !ours).map(|(v, _)| v);
    // `xmp:Rating="-1"` is a reject only an editor writes: a third half, below the two flag halves an
    // editor changed (a stated pick there wins, and a flag over "no flag" applies), above what Shotseer wrote.
    let rejected = rating_rejects(d).then_some("reject");
    let v = match (theirs(pick), theirs(lc)) {
        (Some(p), None) => p.or(rejected),
        (None, Some(l)) => l.or(rejected),
        (Some(p), Some(l)) => p.or(l).or(rejected),
        (None, None) if theirs_only => rejected,
        (None, None) => rejected.or(pick.and_then(|(v, _)| v)).or(lc.and_then(|(v, _)| v)),
    };
    v.map(String::from)
}

fn lc_flag_name(v: Option<&str>) -> String {
    match v.and_then(lc_flag_value) {
        Some(Some(f)) => f.into(),
        _ => "no flag".into(),
    }
}

fn flag_name(v: Option<&str>) -> String {
    match v.map(str::trim) {
        Some("1") => "pick",
        Some("-1") => "reject",
        _ => "no flag",
    }
    .into()
}

fn rating_name(v: Option<&str>) -> String {
    match v.map(str::trim) {
        Some("1") => "1 star".into(),
        Some(n @ ("2" | "3" | "4" | "5")) => format!("{n} stars"),
        Some("-1") => "rejected".into(),
        _ => "no stars".into(),
    }
}

fn label_name(v: Option<&str>) -> String {
    match v.map(str::trim) {
        Some(l) if !l.is_empty() => l.into(),
        _ => "no label".into(),
    }
}

fn develop(d: &mut Doc, want: &Want, force: Force, m: &mut Merged) -> Result<()> {
    let e = want.edit.sanitize();
    let marker = get(d, NS_SIFT, "Develop").map(|s| parse_marker(&s));
    let identity = e.is_identity();
    if identity && marker.is_none() {
        return Ok(());
    }
    let lr_neutral = TONE.iter().chain(WB).chain(CROP).all(|k| neutral(k, get(d, NS_CRS, k).as_deref()));
    let intact = marker.as_ref().is_some_and(|mk| mk.iter().all(|(k, v)| same(get(d, NS_CRS, k).as_deref(), v)));
    if !(force.develop || lr_neutral || intact) {
        if !identity {
            m.kept.push("develop: Lightroom's (edited in Lightroom)".into());
        }
        return Ok(());
    }
    let had = |k: &str| marker.as_ref().is_some_and(|mk| mk.iter().any(|(mk, _)| mk == k));
    let mut vals: Vec<(String, String)> = vec![];
    let mut put = |k: &str, v: String| vals.push((k.to_string(), v));
    put("Exposure2012", if e.exposure == 0.0 { "0.00".into() } else { format!("{:+.2}", e.exposure) });
    put("Contrast2012", fmt_int(e.contrast as f64));
    put("Highlights2012", fmt_int(e.highlights as f64));
    put("Shadows2012", fmt_int(e.shadows as f64));
    put("Vibrance", fmt_int(e.vibrance as f64));
    put("Saturation", fmt_int(e.saturation as f64));
    // In GRADE's order: Blacks, purple and magenta saturation, purple and magenta luminance, orange (skin) luminance, saturation and hue.
    for (k, v) in GRADE.iter().zip([e.blacks, e.purple_sat, e.purple_sat, e.purple_lum, e.purple_lum, e.skin_lum, e.skin_sat, e.skin_hue]) {
        if v != 0.0 || had(k) {
            put(k, fmt_int(v as f64));
        }
    }
    if e.rolloff != 0.0 || e.mask.is_some() {
        m.kept.push("highlight roll-off and the subject mask: in shotseer:Edit only (Lightroom doesn't see them)".into());
    }
    // Process 3's Pop and Sheen are Lightroom's Clarity and Texture when they act on the whole frame;
    // through the subject mask Lightroom would apply them everywhere, so then only shotseer:Edit has them.
    let whole = e.mask.is_none();
    for (k, v) in PRESENCE.iter().zip([e.pop, e.sheen]) {
        let v = if whole { v } else { 0.0 };
        if v != 0.0 || had(k) {
            put(k, fmt_int(v as f64));
        }
    }
    if !whole && e.uses_presence() {
        m.kept.push("Pop and Sheen through the subject mask: in shotseer:Edit only (Lightroom doesn't see them)".into());
    }
    // The vignette is Lightroom's Post-Crop Vignetting (Highlight Priority): Midpoint and Feather are
    // 0…100 there with 50 the default, Shotseer's −100…100 around it.
    if e.vignette != 0.0 || had("PostCropVignetteAmount") {
        put("PostCropVignetteAmount", fmt_int(e.vignette as f64));
        if e.vignette != 0.0 {
            put("PostCropVignetteMidpoint", fmt_int(50.0 + e.vignette_mid as f64 / 2.0));
            put("PostCropVignetteRoundness", fmt_int(e.vignette_round as f64));
            put("PostCropVignetteFeather", fmt_int(50.0 + e.vignette_feather as f64 / 2.0));
            put("PostCropVignetteHighlightContrast", fmt_int(e.vignette_highlights as f64));
            put("PostCropVignetteStyle", "1".into());
        }
    }
    // Process 4's Mist (a Black Pro-Mist filter) has no Lightroom equivalent.
    if e.mist != 0.0 {
        m.kept.push("Mist: in shotseer:Edit only (Lightroom has no equivalent)".into());
    }
    // Nor process 5's Halation.
    if e.halation != 0.0 {
        m.kept.push("Halation: in shotseer:Edit only (Lightroom has no equivalent)".into());
    }
    // Nor process 6's Face retouch (Lightroom's nearest is a brush or a face-skin mask).
    if e.uses_retouch() {
        m.kept.push("Face retouch: in shotseer:Edit only (Lightroom has no equivalent)".into());
    }
    // The HDR amount: Lightroom's HDR editing works on its own develop, not on a gain over SDR.
    if e.hdr != 0.0 {
        m.kept.push("HDR amount: in shotseer:Edit only".into());
    }

    // White balance: Lightroom's is absolute (Kelvin) for raws, so it needs the as-shot values.
    let as_shot = get(d, NS_SIFT, "AsShot").and_then(|s| s.split_once(';').and_then(|(k, t)| Some((num(k)?, num(t)?)))).or_else(|| {
        let wb = get(d, NS_CRS, "WhiteBalance")?;
        if !wb.eq_ignore_ascii_case("As Shot") {
            return None;
        }
        Some((num(&get(d, NS_CRS, "Temperature")?)?, num(&get(d, NS_CRS, "Tint")?)?))
    });
    if e.temp != 0.0 || e.tint != 0.0 {
        match as_shot {
            Some((k, t)) => {
                let (nk, nt) = lr_white_balance(k, t, e.temp, e.tint);
                put("WhiteBalance", "Custom".into());
                put("Temperature", format!("{nk}"));
                put("Tint", fmt_int(nt));
            }
            None => m.kept.push(
                "white balance not carried: Lightroom hasn't written this raw's as-shot temperature yet (save its metadata from Lightroom once, then refresh)"
                    .into(),
            ),
        }
    } else if had("WhiteBalance") {
        put("WhiteBalance", "As Shot".into());
        if let Some((k, t)) = as_shot {
            put("Temperature", format!("{}", k.round()));
            put("Tint", fmt_int(t));
        }
    }

    let crop = (e.angle != 0.0 || e.crop.is_some()).then(|| want.frame.and_then(|(a, o)| lr_crop(&e, a, o)));
    match crop {
        Some(Some(c)) => {
            put("HasCrop", "True".into());
            put("CropTop", fmt_frac(c.top));
            put("CropLeft", fmt_frac(c.left));
            put("CropBottom", fmt_frac(c.bottom));
            put("CropRight", fmt_frac(c.right));
            put("CropAngle", fmt_frac(c.angle));
        }
        Some(None) => m.kept.push("crop not carried: couldn't read the photo's size".into()),
        None if had("HasCrop") => {
            put("HasCrop", "False".into());
            for (k, v) in [("CropTop", "0"), ("CropLeft", "0"), ("CropBottom", "1"), ("CropRight", "1"), ("CropAngle", "0")] {
                put(k, v.into());
            }
        }
        None => {}
    }

    let mut changed = false;
    for (k, v) in &vals {
        changed |= set(d, NS_CRS, k, v)?;
    }
    changed |= retouch(d, want, force, m)?;
    if !identity {
        if get(d, NS_CRS, "ProcessVersion").is_none() {
            set(d, NS_CRS, "ProcessVersion", PROCESS_VERSION)?;
        }
        changed |= set(d, NS_CRS, "HasSettings", "True")?;
        set(d, NS_SIFT, "Develop", &marker_str(&vals))?;
    } else {
        remove(d, NS_SIFT, "Develop");
    }
    if let Some((k, t)) = as_shot
        && vals.iter().any(|(k, _)| k == "WhiteBalance")
    {
        set(d, NS_SIFT, "AsShot", &format!("{};{}", k.round(), fmt_int(t)))?;
    }
    if changed {
        m.changes.push(if identity { "develop reset".into() } else { "develop".into() });
    }
    Ok(())
}

/// The edit as shotseer keeps it (`shotseer:Edit`, JSON: every field, losslessly), beside the
/// `crs:` mapping Lightroom reads. shotseer's own namespace, so it never touches a Lightroom field
/// and is written even when Lightroom's develop settings won: a photo copied elsewhere (or into
/// another library) brings its shotseer edit back ([`carried`]).
fn shotseer_edit(d: &mut Doc, edit: &Edit, m: &mut Merged) -> Result<()> {
    let e = edit.sanitize();
    if e.is_identity() {
        if remove(d, NS_SIFT, "Edit") {
            m.changes.push("shotseer edit cleared".into());
        }
        return Ok(());
    }
    if set(d, NS_SIFT, "Edit", &serde_json::to_string(&e)?)? {
        m.changes.push("shotseer edit".into());
    }
    Ok(())
}

/// Lens correction → Lightroom's own lens profile and CA removal (`crs:LensProfileEnable`,
/// `crs:LensProfileSetup="LensDefaults"` so Lightroom picks its profile for the lens, never a
/// profile name shotseer can't know; `crs:AutoLateralCA`). Written with an edit: on in Auto, off
/// when the user turned it off; nothing for an unedited photo (Lightroom's defaults apply).
fn lens_correction(d: &mut Doc, want: &Want, force: Force, m: &mut Merged) -> Result<()> {
    let e = want.edit.sanitize();
    let on = (!e.is_identity()).then_some(e.lens == crate::lens::LensMode::Auto);
    let v = on.map(|on| if on { "1" } else { "0" });
    let onoff = |v: Option<&str>| match v.map(str::trim) {
        Some("1") => "on".to_string(),
        Some("0") => "off".to_string(),
        _ => "Lightroom's default".to_string(),
    };
    let setup = |v: Option<&str>| v.unwrap_or("Lightroom's default").to_string();
    for (local, marker, what, wanted, name) in [
        ("LensProfileEnable", "LensProfile", "lens profile", v, onoff as fn(Option<&str>) -> String),
        ("LensProfileSetup", "LensSetup", "lens profile setup", on.filter(|&o| o).map(|_| "LensDefaults"), setup),
        ("AutoLateralCA", "LateralCA", "remove chromatic aberration", v, onoff),
    ] {
        let p = Simple { form: Form::Plain, uri: NS_CRS, local, marker, what, cleared: None, name };
        simple(d, &p, wanted, force.develop, m)?;
    }
    Ok(())
}

// ---------- dust spots → crs:RetouchAreas ----------

/// One Lightroom heal spot: centre, source and radius as Lightroom writes them (fractions of the
/// image as stored, radius of its long edge; `source_y` is what Lightroom calls `OffsetY`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LrSpot {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub source_x: f64,
    pub source_y: f64,
    pub feather: f64,
}

/// Lightroom's heal spots for shotseer's dust spots (docs/research/dust/lightroom-retouch-areas.md).
/// Both are in sensor coordinates (unoriented, uncropped), so the centre carries over as is. The
/// radius is where the speck takes less than 0.5 % of the light (1.2–3.5 half-depth radii), so
/// Lightroom's disc covers all of it (a hand spot's own disc as it is); feather 0.5. The source is shotseer's heal source, or else
/// 2.5 radii beside the spot towards the frame's centre (Lightroom takes texture from it and
/// matches the colour to the spot's own surround). `aspect` is the sensor's width / height.
pub fn lr_spots(spots: &[crate::dust::Spot], aspect: f64) -> Vec<LrSpot> {
    let (fw, fh) = if aspect >= 1.0 { (1.0, 1.0 / aspect) } else { (aspect, 1.0) }; // as fractions of the long edge
    spots
        .iter()
        .filter_map(crate::dust::Spot::sanitize)
        .map(|s| {
            let a = -(1.0 - s.depth as f64).ln();
            let hard = s.hard as f64;
            let reach = if a > 0.005 { ((a / 0.005).log2()).powf(1.0 / (2.0 * hard)) } else { 1.0 };
            let heal_reach = s.heal.map(|h| 1.5 * h.reach as f64).unwrap_or(0.0);
            // A hand spot's disc is already all it touches (its feather ends at `r`).
            let size = if s.auto || s.depth > 0.0 { s.r as f64 * reach.clamp(1.2, 3.5).max(heal_reach) } else { s.r as f64 };
            let (x, y) = (s.x as f64, s.y as f64);
            let (sx, sy) = match s.heal {
                Some(h) => (x + h.dx as f64 / fw, y + h.dy as f64 / fh),
                None => {
                    let dx = 2.5 * size / fw;
                    (if x > 0.5 { x - dx } else { x + dx }, y)
                }
            };
            LrSpot { x, y, size, source_x: sx.clamp(0.0, 1.0), source_y: sy.clamp(0.0, 1.0), feather: 0.5 }
        })
        .collect()
}

/// `<crs:RetouchAreas>` for these spots, as Lightroom Classic (ACR 17) writes heal circles.
/// `ind` is the indent (spaces, no newline) of the property element itself.
pub fn retouch_xml(spots: &[LrSpot], crs: &str, rdf: &str, ind: &str) -> String {
    let f = fmt_frac;
    let mut x = format!("<{crs}:RetouchAreas>\n{ind} <{rdf}:Seq>");
    for s in spots {
        x.push_str(&format!(
            "\n{ind}  <{rdf}:li>\n{ind}   <{rdf}:Description\n{ind}    {crs}:SpotType=\"heal\"\n{ind}    {crs}:SourceState=\"sourceSetExplicitly\"\n{ind}    {crs}:Method=\"gaussian\"\n{ind}    {crs}:HealVersion=\"2\"\n{ind}    {crs}:SourceX=\"{}\"\n{ind}    {crs}:OffsetY=\"{}\"\n{ind}    {crs}:Opacity=\"1\"\n{ind}    {crs}:Feather=\"{}\"\n{ind}    {crs}:Seed=\"2\">\n{ind}   <{crs}:Masks>\n{ind}    <{rdf}:Seq>\n{ind}     <{rdf}:li\n{ind}      {crs}:What=\"Mask/Ellipse\"\n{ind}      {crs}:MaskValue=\"1\"\n{ind}      {crs}:X=\"{}\"\n{ind}      {crs}:Y=\"{}\"\n{ind}      {crs}:SizeX=\"{}\"\n{ind}      {crs}:SizeY=\"{}\"\n{ind}      {crs}:Alpha=\"0\"\n{ind}      {crs}:CenterValue=\"1\"\n{ind}      {crs}:PerimeterValue=\"0\"/>\n{ind}    </{rdf}:Seq>\n{ind}   </{crs}:Masks>\n{ind}   </{rdf}:Description>\n{ind}  </{rdf}:li>",
            f(s.source_x),
            f(s.source_y),
            f(s.feather),
            f(s.x),
            f(s.y),
            f(s.size),
            f(s.size),
        ));
    }
    x.push_str(&format!("\n{ind} </{rdf}:Seq>\n{ind}</{crs}:RetouchAreas>"));
    x
}

fn short_hash(s: &str) -> String {
    blake3::hash(s.as_bytes()).to_hex()[..16].to_string()
}

/// Dust spots → `crs:RetouchAreas`. shotseer owns the property only while there is none or it is
/// still exactly what shotseer wrote (`shotseer:Retouch`, a hash of it): spot removal done in
/// Lightroom is never replaced, not even by a newer change in shotseer. Returns whether it changed.
fn retouch(d: &mut Doc, want: &Want, force: Force, m: &mut Merged) -> Result<bool> {
    let e = want.edit.sanitize();
    let marker = get(d, NS_SIFT, "Retouch");
    let cur = match find(d, NS_CRS, "RetouchAreas") {
        Some(Loc::Child(p, i)) => Some((p.clone(), i, child(d, &p, i).to_xml())),
        Some(Loc::Attr(..)) => {
            if !e.spots.is_empty() {
                m.kept.push("dust spots not carried: the sidecar's spot removal isn't in a form shotseer can edit".into());
            }
            return Ok(false);
        }
        None => None,
    };
    let owned = match &cur {
        None => true,
        Some((_, _, xml)) => marker.as_deref() == Some(short_hash(xml).as_str()),
    };
    if e.spots.is_empty() {
        let Some((p, i, _)) = cur else {
            remove(d, NS_SIFT, "Retouch");
            return Ok(false);
        };
        if owned && marker.is_some() {
            d.elem_mut(&p).remove_child(i);
            remove(d, NS_SIFT, "Retouch");
            m.changes.push("dust spots removed".into());
            return Ok(true);
        }
        return Ok(false);
    }
    if !owned {
        let _ = force;
        m.kept.push("dust spots: Lightroom's spot removal (edited in Lightroom)".into());
        return Ok(false);
    }
    let Some((aspect, o)) = want.frame else {
        m.kept.push("dust spots not carried: couldn't read the photo's size".into());
        return Ok(false);
    };
    let aspect = if (5..=8).contains(&o) { 1.0 / aspect } else { aspect };
    let (home, crs) = home_for(d, NS_CRS)?;
    let rdf = d.descriptions().into_iter().find(|(q, _)| *q == home).and_then(|(_, sc)| sc.prefix_for(RDF).map(String::from));
    let rdf = rdf.unwrap_or_else(|| "rdf".into());
    let ind = format!("{} ", d.indent_of(&home).trim_start_matches(['\r', '\n']));
    let xml = retouch_xml(&lr_spots(&e.spots, aspect), &crs, &rdf, &ind);
    if cur.as_ref().is_some_and(|c| c.2 == xml) {
        return Ok(false);
    }
    if let Some((p, i, _)) = &cur {
        d.elem_mut(p).remove_child(*i);
    }
    let base = d.indent_of(&home);
    d.elem_mut(&home).push_child(doc::fragment(&xml)?, &base);
    set(d, NS_SIFT, "Retouch", &short_hash(&xml))?;
    m.changes.push(format!("dust spots ({})", e.spots.len()));
    Ok(true)
}

/// A family of keywords shotseer manages: their parent in `lr:hierarchicalSubject`, and the
/// private markers recording what shotseer wrote (so edits made in Lightroom are respected).
struct Keywords {
    root: &'static str,
    marker: &'static str,
    subjects: &'static str,
    what: &'static str,
}

const AI_KEYWORDS: Keywords = Keywords { root: KEYWORD_ROOT, marker: "Tags", subjects: "Subjects", what: "AI keywords" };
/// Person names: `People|Maria` (Lightroom Classic files the people it names under "People").
pub const PEOPLE_ROOT: &str = "People";
const PEOPLE_KEYWORDS: Keywords = Keywords { root: PEOPLE_ROOT, marker: "People", subjects: "PeopleSubjects", what: "people" };

fn keywords(d: &mut Doc, tags: &Tags, k: &Keywords, m: &mut Merged) -> Result<()> {
    let want: Vec<String> = match tags {
        Tags::Unknown => return Ok(()),
        Tags::Off => vec![],
        Tags::Set(v) => {
            let mut seen = BTreeSet::new();
            v.iter().map(|t| t.replace(['|', ';'], " ").trim().to_string()).filter(|t| !t.is_empty() && seen.insert(t.clone())).collect()
        }
    };
    let pre = format!("{}|", k.root);
    let split = |s: Option<String>| -> Vec<String> {
        s.map(|s| s.split(';').filter(|t| !t.is_empty()).map(String::from).collect()).unwrap_or_default()
    };
    let ours_now: BTreeSet<String> =
        bag(d, NS_LR, "hierarchicalSubject").iter().filter_map(|h| h.strip_prefix(&pre).map(String::from)).collect();
    let marked: BTreeSet<String> = split(get(d, NS_SIFT, k.marker)).into_iter().collect();
    let added = split(get(d, NS_SIFT, k.subjects));
    if ours_now != marked {
        if !want.is_empty() || !ours_now.is_empty() {
            m.kept.push(format!("{}: edited in Lightroom", k.what));
        }
        return Ok(());
    }
    let want_set: BTreeSet<String> = want.iter().cloned().collect();
    if want_set == marked {
        return Ok(());
    }
    let hier: Vec<String> = want.iter().map(|t| format!("{pre}{t}")).collect();
    edit_bag(d, NS_LR, "hierarchicalSubject", &|h| h.starts_with(&pre), &hier)?;
    let subjects_after_drop: Vec<String> = bag(d, NS_DC, "subject").into_iter().filter(|s| !added.contains(s)).collect();
    let new_subjects: Vec<String> = want.iter().filter(|t| !subjects_after_drop.contains(t)).cloned().collect();
    edit_bag(d, NS_DC, "subject", &|s| added.iter().any(|a| a == s), &new_subjects)?;
    if want.is_empty() {
        remove(d, NS_SIFT, k.marker);
        remove(d, NS_SIFT, k.subjects);
    } else {
        set(d, NS_SIFT, k.marker, &want.join(";"))?;
        if new_subjects.is_empty() {
            remove(d, NS_SIFT, k.subjects);
        } else {
            set(d, NS_SIFT, k.subjects, &new_subjects.join(";"))?;
        }
    }
    m.changes.push(if want.is_empty() { format!("{} removed", k.what) } else { format!("{} ({})", k.what, want.join(", ")) });
    Ok(())
}

/// A keyword as Lightroom's hierarchy: segments trimmed, empty ones dropped, `|` between them.
/// `;` (shotseer's marker separator) can't be part of a name.
pub fn clean_keyword(k: &str) -> Option<String> {
    let segs: Vec<String> = k.split('|').map(|s| s.replace(';', " ").trim().to_string()).filter(|s| !s.is_empty()).collect();
    (!segs.is_empty()).then(|| segs.join("|"))
}

fn leaf(k: &str) -> &str {
    k.rsplit('|').next().unwrap_or(k)
}

/// The user's keywords → `lr:hierarchicalSubject` (the whole path) and `dc:subject` (its leaf).
/// shotseer remembers what it wrote (`shotseer:Keywords`, `shotseer:KeywordSubjects`): it adds
/// keywords new in shotseer, takes out those removed in shotseer, and leaves every keyword it
/// didn't write alone. One Lightroom removed stays removed unless the user has just edited
/// keywords in shotseer (`force`).
fn user_keywords(d: &mut Doc, want: Option<&[String]>, force: bool, m: &mut Merged) -> Result<()> {
    let split = |s: Option<String>| -> BTreeSet<String> {
        s.map(|s| s.split(';').filter(|t| !t.is_empty()).map(String::from).collect()).unwrap_or_default()
    };
    let wrote = split(get(d, NS_SIFT, "Keywords"));
    let wrote_subjects = split(get(d, NS_SIFT, "KeywordSubjects"));
    let Some(want) = want else {
        if wrote.is_empty() {
            return Ok(());
        }
        // shotseer has no keywords for the photo any more: as if they were all removed.
        return user_keywords(d, Some(&[]), force, m);
    };
    let want: BTreeSet<String> = want.iter().filter_map(|k| clean_keyword(k)).collect();
    let ai = format!("{KEYWORD_ROOT}|");
    let have: BTreeSet<String> = bag(d, NS_LR, "hierarchicalSubject").into_iter().filter(|h| !h.starts_with(&ai)).collect();
    let add: Vec<String> = want.iter().filter(|k| !have.contains(*k) && (force || !wrote.contains(*k))).cloned().collect();
    let gone: BTreeSet<String> = wrote.iter().filter(|k| !want.contains(*k) && have.contains(*k)).cloned().collect();
    for k in want.iter().filter(|k| wrote.contains(*k) && !have.contains(*k) && !force) {
        m.kept.push(format!("keyword {k}: removed in Lightroom"));
    }
    if !add.is_empty() || !gone.is_empty() {
        edit_bag(d, NS_LR, "hierarchicalSubject", &|h| gone.contains(h), &add)?;
        // Flat keywords: a removed keyword's leaf goes only if shotseer added it and no remaining path still ends in it.
        let left: BTreeSet<String> = bag(d, NS_LR, "hierarchicalSubject").iter().map(|h| leaf(h).to_string()).collect();
        let drop: BTreeSet<String> =
            gone.iter().map(|k| leaf(k).to_string()).filter(|l| wrote_subjects.contains(l) && !left.contains(l)).collect();
        let subjects = bag(d, NS_DC, "subject");
        let mut new_subjects: Vec<String> = vec![];
        for k in &add {
            let l = leaf(k).to_string();
            if !subjects.contains(&l) && !new_subjects.contains(&l) {
                new_subjects.push(l);
            }
        }
        edit_bag(d, NS_DC, "subject", &|s| drop.contains(s), &new_subjects)?;
        let mut subj: BTreeSet<String> = wrote_subjects.difference(&drop).cloned().collect();
        subj.extend(new_subjects);
        if subj.is_empty() {
            remove(d, NS_SIFT, "KeywordSubjects");
        } else {
            set(d, NS_SIFT, "KeywordSubjects", &subj.iter().cloned().collect::<Vec<_>>().join(";"))?;
        }
        let mut parts = vec![];
        if !add.is_empty() {
            parts.push(format!("+{}", add.join(", +")));
        }
        if !gone.is_empty() {
            parts.push(format!("-{}", gone.iter().cloned().collect::<Vec<_>>().join(", -")));
        }
        m.changes.push(format!("keywords ({})", parts.join(", ")));
    }
    // What shotseer now stands behind: wanted keywords in the sidecar that shotseer put there
    // (a keyword Lightroom had first stays Lightroom's: shotseer never removes it).
    let now: BTreeSet<String> =
        bag(d, NS_LR, "hierarchicalSubject").into_iter().filter(|h| want.contains(h) && (wrote.contains(h) || add.contains(h))).collect();
    if now.is_empty() {
        remove(d, NS_SIFT, "Keywords");
    } else {
        set(d, NS_SIFT, "Keywords", &now.into_iter().collect::<Vec<_>>().join(";"))?;
    }
    Ok(())
}

/// IPTC fields, each owned like a flag (Lightroom's own value wins unless still shotseer's).
fn iptc(d: &mut Doc, i: &crate::library::Iptc, force: bool, m: &mut Merged) -> Result<()> {
    let name = |v: Option<&str>| v.map(|s| format!("{s:?}")).unwrap_or_else(|| "empty".into());
    /// (form, namespace, property, shotseer's marker, what people call it, the value)
    type Field<'a> = (Form, &'static str, &'static str, &'static str, &'static str, &'a Option<String>);
    let fields: [Field; 10] = [
        (Form::Alt, NS_DC, "title", "Title", "title", &i.title),
        (Form::Alt, NS_DC, "description", "Caption", "caption", &i.caption),
        (Form::Plain, NS_PS, "Headline", "Headline", "headline", &i.headline),
        (Form::Seq, NS_DC, "creator", "Creator", "creator", &i.creator),
        (Form::Alt, NS_DC, "rights", "Copyright", "copyright", &i.copyright),
        (Form::Plain, NS_IPTC, "Location", "Location", "location", &i.location),
        (Form::Plain, NS_PS, "City", "City", "city", &i.city),
        (Form::Plain, NS_PS, "State", "State", "state", &i.state),
        (Form::Plain, NS_PS, "Country", "Country", "country", &i.country),
        (Form::Plain, NS_IPTC, "CountryCode", "CountryCode", "country code", &i.country_code),
    ];
    for (form, uri, local, marker, what, v) in fields {
        let p = Simple { form, uri, local, marker, what, cleared: None, name };
        let v = v.as_deref().map(str::trim).filter(|v| !v.is_empty());
        simple(d, &p, v, force, m)?;
    }
    Ok(())
}

// ---------- files ----------

/// Where Lightroom looks for this photo's metadata.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// The sidecar to write, and the photo's extension (for `photoshop:SidecarForExtension`).
    Sidecar(PathBuf, String),
    /// Lightroom won't read a sidecar for this photo (the reason, for the dry run).
    Skip(String),
}

/// `photo`'s sidecar, given the names of the files in its folder.
pub fn target_in(photo: &Path, names: &[String]) -> Target {
    use crate::media::{Format, Kind, classify, format};
    let (Some(stem), Some(ext)) = (photo.file_stem().map(|s| s.to_string_lossy()), photo.extension().map(|e| e.to_string_lossy())) else {
        return Target::Skip("no file extension".into());
    };
    let same_stem = |n: &&String| Path::new(n.as_str()).file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&stem));
    let raw_sibling = names.iter().filter(same_stem).find(|n| {
        let p = Path::new(n.as_str());
        format(p) == Some(Format::CameraRaw)
    });
    let is_dng = format(photo) == Some(Format::Dng);
    match classify(photo) {
        Some(Kind::Raw) if is_dng => {
            if let Some(r) = raw_sibling {
                return Target::Skip(format!("{stem}.xmp belongs to {r} (Lightroom keeps a DNG's metadata inside the DNG)"));
            }
        }
        Some(Kind::Raw) => {}
        Some(Kind::Jpeg | Kind::Rendered) => {
            return Target::Skip(match raw_sibling {
                Some(r) => format!("Lightroom files this shot under {r}"),
                None => "Lightroom reads JPEG/HEIC/TIFF metadata only from inside the file, which shotseer never modifies".into(),
            });
        }
        // stream E (J11-01): a clip's stars, flag and label go beside it as `<clip>.xmp` too, which
        // Premiere Pro, Bridge and Lightroom read (Sony's `<clip>M01.XML` has another name).
        Some(Kind::Video) => {}
        _ => return Target::Skip("not a photo".into()),
    }
    // An existing sidecar keeps its spelling (DSC00611.XMP); a new one is `<stem>.xmp`.
    let name = names
        .iter()
        .find(|n| {
            let p = Path::new(n.as_str());
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
                && p.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&stem))
        })
        .cloned()
        .unwrap_or_else(|| format!("{stem}.xmp"));
    Target::Sidecar(photo.with_file_name(name), ext.into_owned())
}

pub fn folder_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

pub fn target(photo: &Path) -> Target {
    target_in(photo, &folder_names(photo.parent().unwrap_or(Path::new("."))))
}

/// A planned sidecar write.
#[derive(Debug, Clone)]
pub struct Plan {
    pub photo: PathBuf,
    pub sidecar: PathBuf,
    /// The sidecar as read (`None`: it doesn't exist yet).
    pub old: Option<String>,
    pub merged: Merged,
}

impl Plan {
    pub fn creates(&self) -> bool {
        self.old.is_none() && self.merged.xml.is_some()
    }
    pub fn changes(&self) -> bool {
        self.merged.xml.is_some()
    }
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// Work out what this photo's sidecar should become. Reads, never writes.
pub fn plan(photo: &Path, sidecar: &Path, ext: &str, want: &Want, force: Force) -> Result<Plan> {
    let old = match std::fs::read(sidecar) {
        Ok(b) => Some(String::from_utf8(b).with_context(|| format!("{} isn't UTF-8 text", sidecar.display()))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("reading {}", sidecar.display())),
    };
    let merged = merge(old.as_deref(), ext, want, force, &now()).with_context(|| format!("{}", sidecar.display()))?;
    Ok(Plan { photo: photo.to_path_buf(), sidecar: sidecar.to_path_buf(), old, merged })
}

/// Write a planned sidecar: refuse if it changed since it was read (Lightroom saving at the same
/// moment), then write beside it, sync, and rename over it, so a reader sees the old file or the
/// new one, never half of one.
pub fn apply(p: &Plan) -> Result<()> {
    let Some(xml) = &p.merged.xml else { return Ok(()) };
    let now = std::fs::read(&p.sidecar).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    if now != p.old {
        anyhow::bail!("{} changed while shotseer was updating it; run again", p.sidecar.display());
    }
    write_atomic(&p.sidecar, xml.as_bytes())
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.shotseer-{}.tmp", std::process::id()));
    let r = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        #[cfg(unix)]
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

// ---------- shotseer's side: flags, edits and tags of a library ----------

/// What a library knows about its photos, loaded once for many sidecars.
pub struct Library {
    pub root: PathBuf,
    flags: HashMap<String, String>,
    ratings: HashMap<String, u8>,
    labels: HashMap<String, String>,
    edits: HashMap<String, Edit>,
    keywords: HashMap<String, Vec<String>>,
    iptc: HashMap<String, crate::library::Iptc>,
    ai_tags: bool,
    store: Option<crate::ml::Store>,
    /// People's store, when person names go into keywords (`PeopleSettings::xmp_names`).
    people: Option<crate::people::Store>,
    people_on: bool,
}

static TAGGER: std::sync::OnceLock<Option<crate::ml::Tagger>> = std::sync::OnceLock::new();

impl Library {
    pub fn load(root: &Path, ai_tags: bool) -> Library {
        Library {
            root: root.to_path_buf(),
            flags: crate::library::load_flags(root),
            ratings: crate::library::load_ratings(root),
            labels: crate::library::load_labels(root),
            edits: crate::develop::load_edits(root),
            keywords: crate::library::load_keywords(root),
            iptc: crate::library::load_iptc(root),
            ai_tags,
            store: if ai_tags { crate::ml::Store::open(root).ok() } else { None },
            people: None,
            people_on: false,
        }
    }

    /// Also write the names of the people in each photo (`People|Name`), or take out the ones
    /// shotseer wrote when `on` is false.
    pub fn with_people(mut self, on: bool) -> Library {
        self.people =
            if on && crate::people::Store::path(&self.root).exists() { crate::people::Store::open(&self.root).ok() } else { None };
        self.people_on = on;
        self
    }

    fn rel(&self, photo: &Path) -> Option<String> {
        Some(photo.strip_prefix(&self.root).ok()?.to_string_lossy().replace('\\', "/"))
    }

    /// Photos (relative paths) with a flag, rating, label or edit.
    pub fn touched(&self) -> BTreeSet<String> {
        self.flags
            .keys()
            .chain(self.ratings.keys())
            .chain(self.labels.keys())
            .chain(self.edits.keys())
            .chain(self.keywords.keys())
            .chain(self.iptc.keys())
            .cloned()
            .collect()
    }

    pub fn want(&self, photo: &Path) -> Want {
        let rel = self.rel(photo).unwrap_or_default();
        let edit = crate::develop::edit_in(&self.edits, &self.root, photo).unwrap_or_default();
        let frame = if edit.angle != 0.0 || edit.crop.is_some() || !edit.spots.is_empty() { frame_of(photo) } else { None };
        let tags = if !self.ai_tags {
            Tags::Off
        } else {
            match (TAGGER.get_or_init(|| crate::ml::Tagger::load().ok()), self.store.as_ref().and_then(|s| s.get(photo))) {
                (Some(t), Some(emb)) => Tags::Set(t.describe(&emb).into_iter().map(|s| s.tag).collect()),
                _ => Tags::Unknown,
            }
        };
        let people = match (&self.people, self.people_on) {
            (_, false) => Tags::Off,
            (Some(st), true) => crate::people::names_in(st, photo).map(Tags::Set).unwrap_or(Tags::Unknown),
            (None, true) => Tags::Unknown,
        };
        // Stream G (P-X1): the named faces as regions, with the names (same switch as People|Name).
        let faces = match (&self.people, self.people_on) {
            (_, false) => regions::Faces::Off,
            (Some(st), true) => match st.export_photo(&rel) {
                Ok(p) => regions::Faces::Set(
                    p.map(|p| p.faces.into_iter().filter_map(|f| Some(regions::Face { name: f.person?, rect: f.rect })).collect())
                        .unwrap_or_default(),
                    crate::media::read_meta(photo).map(|m| m.orientation).unwrap_or(1),
                ),
                Err(_) => regions::Faces::Unknown,
            },
            (None, true) => regions::Faces::Unknown,
        };
        Want {
            people,
            faces,
            flag: self.flags.get(&rel).cloned(),
            rating: self.ratings.get(&rel).copied(),
            label: self.labels.get(&rel).cloned(),
            edit,
            tags,
            keywords: self.keywords.get(&rel).cloned(),
            iptc: self.iptc.get(&rel).cloned().unwrap_or_default(),
            frame,
        }
    }
}

/// The photo as shotseer shows it (width / height) and its EXIF orientation.
pub fn frame_of(photo: &Path) -> Option<(f64, u16)> {
    let img = crate::preview::decode(photo, 1600)?;
    let o = crate::media::read_meta(photo).map(|m| m.orientation).unwrap_or(1);
    Some((img.width() as f64 / img.height().max(1) as f64, o))
}

/// Write-through after the user changed a photo's flag, rating, label or edit in shotseer (CLI, app or sync):
/// update its sidecar if the setting is on. A failure never undoes the change itself (it is
/// already saved in the library); it is reported on stderr.
pub fn after_change(photo: &Path, force: Force) {
    let s = crate::config::Settings::load();
    if !s.xmp.sidecars {
        return;
    }
    if held_for_lightroom(photo, &s) {
        return;
    }
    if let Err(e) = write_through(photo, force, Extras::from_settings(&s)) {
        tracing::warn!("warning: Lightroom sidecar for {} not updated: {e:#}", photo.display());
        if let Some(f) = ON_FAILED.get() {
            f(photo, &format!("{e:#}"));
        }
    }
}

/// The photo and why its sidecar wasn't written.
type FailedFn = dyn Fn(&Path, &str) + Send + Sync;
static ON_FAILED: crate::util::Hook<FailedFn> = crate::util::Hook::new();

/// Called when a sidecar write that followed a mark or edit failed (J6-03): the photo and why.
pub fn on_failed(f: impl Fn(&Path, &str) + Send + Sync + 'static) {
    ON_FAILED.set(Box::new(f));
}

// ---------- photos Lightroom already has (J6-02) ----------
//
// A sidecar *created* for a photo already in the catalog is the risky case: Lightroom's Read
// Metadata from Files would then replace work that lives only in the catalog. Until the user
// chooses (Settings `xmp.in_catalog`), such writes are held: the marks stay in Shotseer, the photo
// is remembered, and the app is told once so it can ask. An existing sidecar (Lightroom wrote it)
// is merged as always.

static ON_HELD: crate::util::Hook<dyn Fn(&Path) + Send + Sync> = crate::util::Hook::new();
static HELD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
/// The catalog last read, with its modification time (re-read when Lightroom changes it).
static CATALOG: std::sync::Mutex<Option<(PathBuf, Option<std::time::SystemTime>, crate::lightroom::Catalog)>> = std::sync::Mutex::new(None);

/// Called (on the writing thread) for each sidecar write held for Lightroom, while the setting is Ask.
pub fn on_held(f: impl Fn(&Path) + Send + Sync + 'static) {
    ON_HELD.set(Box::new(f));
}

/// The photos whose new sidecar is waiting for the user's choice.
pub fn held() -> Vec<PathBuf> {
    HELD.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// The user chose: write the held sidecars (`write`), or leave them (only new photos get one).
/// Returns how many sidecars were written, and the failures.
pub fn release_held(write: bool) -> (usize, Vec<(PathBuf, String)>) {
    let photos = std::mem::take(&mut *HELD.lock().unwrap_or_else(|p| p.into_inner()));
    if !write {
        return (0, vec![]);
    }
    let s = crate::config::Settings::load();
    let (mut n, mut errors) = (0, vec![]);
    for p in photos {
        match write_through(&p, Force::default(), Extras::from_settings(&s)) {
            Ok(()) => n += 1,
            Err(e) => errors.push((p, format!("{e:#}"))),
        }
    }
    (n, errors)
}

/// Is `photo` in the Lightroom catalog (Settings › Lightroom)? Read-only, cached by mtime.
/// `None`: no catalog, or it can't be read (Lightroom holding it, damaged) and was never read.
pub fn in_lightroom(photo: &Path, s: &crate::config::Settings) -> Option<bool> {
    let c = crate::config::lightroom_catalog(s)?;
    let mtime = std::fs::metadata(&c).and_then(|m| m.modified()).ok();
    let mut slot = CATALOG.lock().unwrap_or_else(|p| p.into_inner());
    let fresh = slot.as_ref().is_some_and(|(p, t, _)| *p == c && *t == mtime);
    if !fresh && let Ok(cat) = crate::lightroom::Catalog::open_read_only(&c) {
        *slot = Some((c.clone(), mtime, cat));
    }
    slot.as_ref().filter(|(p, _, _)| *p == c).map(|(_, _, cat)| cat.contains(photo))
}

fn held_for_lightroom(photo: &Path, s: &crate::config::Settings) -> bool {
    use crate::config::InCatalog;
    if s.xmp.in_catalog == InCatalog::Write {
        return false;
    }
    let Target::Sidecar(sidecar, _) = target(photo) else { return false };
    if sidecar.exists() || in_lightroom(photo, s) != Some(true) {
        return false;
    }
    if s.xmp.in_catalog == InCatalog::Ask {
        let mut h = HELD.lock().unwrap_or_else(|p| p.into_inner());
        if !h.iter().any(|p| p == photo) {
            h.push(photo.to_path_buf());
        }
        drop(h);
        if let Some(f) = ON_HELD.get() {
            f(photo);
        }
    }
    true
}

/// What a sidecar carries beyond marks, edits, keywords and IPTC (both opt-in, from Settings).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Extras {
    /// AI tags as keywords (Settings `xmp.ai_tags`).
    pub ai_tags: bool,
    /// People's names as keywords (Settings `people.xmp_names`).
    pub people: bool,
}

impl Extras {
    pub fn from_settings(s: &crate::config::Settings) -> Extras {
        Extras { ai_tags: s.xmp.ai_tags, people: s.people.xmp_names }
    }
}

fn write_through(photo: &Path, force: Force, extras: Extras) -> Result<()> {
    let Target::Sidecar(sidecar, ext) = target(photo) else { return Ok(()) };
    let root = crate::library::root_of(photo).context("not in a shotseer library")?;
    let want = Library::load(&root, extras.ai_tags).with_people(extras.people).want(photo);
    let p = plan(photo, &sidecar, &ext, &want, force)?;
    apply(&p)
}

#[cfg(test)]
mod tests;

// ---------- refreshing a whole library or folder ----------

/// Every sidecar under `dir` that would change, and the photos Lightroom can't take a sidecar for.
#[derive(Debug, Default)]
pub struct Refresh {
    pub plans: Vec<Plan>,
    pub skipped: Vec<(PathBuf, String)>,
    pub errors: Vec<(PathBuf, String)>,
}

/// Plan sidecars for the photos under `dir` (a library or a folder in one). Reads only.
pub fn refresh(dir: &Path, extras: Extras) -> Result<Refresh> {
    let root = if dir.join(crate::library::STATE_DIR).is_dir() {
        dir.to_path_buf()
    } else {
        crate::library::root_of(&dir.join("x")).with_context(|| format!("{} is not in a shotseer library", dir.display()))?
    };
    let lib = Library::load(&root, extras.ai_tags).with_people(extras.people);
    let touched = lib.touched();
    let mut out = Refresh::default();
    let mut names: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let files = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            matches!(crate::media::classify(p), Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg | crate::media::Kind::Rendered))
        });
    for photo in files {
        let rel = lib.rel(&photo).unwrap_or_default();
        let parent = photo.parent().unwrap_or(Path::new(".")).to_path_buf();
        let ns = names.entry(parent.clone()).or_insert_with(|| folder_names(&parent));
        match target_in(&photo, ns) {
            Target::Skip(why) => {
                if touched.contains(&rel) {
                    out.skipped.push((photo, why));
                }
            }
            Target::Sidecar(sidecar, ext) => {
                if !touched.contains(&rel) && extras == Extras::default() && !sidecar.exists() {
                    continue;
                }
                match plan(&photo, &sidecar, &ext, &lib.want(&photo), Force::default()) {
                    Ok(p) if p.changes() || !p.merged.kept.is_empty() => out.plans.push(p),
                    Ok(_) => {}
                    Err(e) => out.errors.push((photo, format!("{e:#}"))),
                }
            }
        }
    }
    Ok(out)
}

// ---------- writing a day's sidecars on demand (J6-04) ----------

/// (file, why) for each failure.
pub type Failures = Vec<(String, String)>;

/// What writing the sidecars of a folder would do (the preview before "Write sidecars").
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct SidecarSummary {
    pub create: usize,
    pub update: usize,
    /// New sidecars for photos the Lightroom catalog already has (J6-02: save Lightroom's metadata first).
    pub create_in_catalog: usize,
    /// Values Lightroom set in a sidecar that Shotseer leaves as Lightroom's.
    pub kept_lightroom: usize,
    /// Photos Lightroom can't take a sidecar for (JPEG, HEIC): their marks stay in Shotseer.
    pub skipped: usize,
    /// Photos whose pick, stars or label Lightroom set and Shotseer has none of: brought in first.
    pub from_lightroom: usize,
    pub errors: Vec<(String, String)>,
}

/// Plan a folder's sidecars and count what would happen. Reads only.
pub fn preview_dir(dir: &Path) -> Result<SidecarSummary> {
    let s = crate::config::Settings::load();
    let r = refresh(dir, Extras::from_settings(&s))?;
    let mut out = SidecarSummary { skipped: r.skipped.len(), from_lightroom: read_back_plan(dir)?.len(), ..Default::default() };
    for p in &r.plans {
        if p.creates() {
            out.create += 1;
            if in_lightroom(&p.photo, &s) == Some(true) {
                out.create_in_catalog += 1;
            }
        } else if p.changes() {
            out.update += 1;
        }
        out.kept_lightroom += p.merged.kept.len();
    }
    out.errors = r.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect();
    Ok(out)
}

/// Bring Lightroom's marks in (for photos Shotseer has none for), then write a folder's sidecars
/// (the user asked, after the preview). Returns (sidecars written, photos given Lightroom's marks,
/// every failure with its reason).
pub fn write_dir(dir: &Path) -> Result<(usize, usize, Failures)> {
    let brought = read_back(dir)?;
    let s = crate::config::Settings::load();
    let r = refresh(dir, Extras::from_settings(&s))?;
    let mut n = 0;
    let mut errors: Vec<(String, String)> = r.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect();
    for p in r.plans.iter().filter(|p| p.changes()) {
        match apply(p) {
            Ok(()) => n += 1,
            Err(e) => errors.push((p.sidecar.display().to_string(), format!("{e:#}"))),
        }
    }
    // Anything held for Lightroom in this folder is written now too.
    HELD.lock().unwrap_or_else(|p| p.into_inner()).retain(|h| !h.starts_with(dir));
    Ok((n, brought, errors))
}

// ---------- what a sidecar brings when its photo arrives (ADR 0020) ----------

/// A photo's marks and edit as its sidecar holds them, whoever wrote them: read when the photo
/// arrives in a library without shotseer state of its own (import, Tidy, re-attach, sync).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Carried {
    pub flag: Option<String>,
    pub rating: Option<u8>,
    pub label: Option<String>,
    /// The user's keywords (not the AI's `shotseer|…` nor People's `People|…`).
    pub keywords: Vec<String>,
    pub iptc: crate::library::Iptc,
    /// shotseer's own edit (`shotseer:Edit`); Lightroom's `crs:` settings stay Lightroom's.
    pub edit: Option<Edit>,
}

impl Carried {
    pub fn is_empty(&self) -> bool {
        *self == Carried::default()
    }
}

pub fn carried(xml: &str) -> Carried {
    let Ok(d) = Doc::parse(xml) else { return Carried::default() };
    let val = |form: Form, uri: &str, local: &str| get_form(&d, uri, local, form).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let (ai, people) = (format!("{KEYWORD_ROOT}|"), format!("{PEOPLE_ROOT}|"));
    Carried {
        flag: sidecar_flag(&d, false),
        rating: val(Form::Plain, NS_XMP, "Rating").and_then(|v| v.parse::<u8>().ok()).filter(|r| (1..=5).contains(r)),
        label: val(Form::Plain, NS_XMP, "Label")
            .and_then(|v| crate::library::LABELS.iter().find(|l| l.eq_ignore_ascii_case(&v)).map(|l| l.to_string())),
        keywords: bag(&d, NS_LR, "hierarchicalSubject")
            .into_iter()
            .filter(|k| !k.starts_with(&ai) && !k.starts_with(&people))
            .filter_map(|k| clean_keyword(&k))
            .collect(),
        iptc: crate::library::Iptc {
            title: val(Form::Alt, NS_DC, "title"),
            caption: val(Form::Alt, NS_DC, "description"),
            headline: val(Form::Plain, NS_PS, "Headline"),
            creator: val(Form::Seq, NS_DC, "creator"),
            copyright: val(Form::Alt, NS_DC, "rights"),
            location: val(Form::Plain, NS_IPTC, "Location"),
            city: val(Form::Plain, NS_PS, "City"),
            state: val(Form::Plain, NS_PS, "State"),
            country: val(Form::Plain, NS_PS, "Country"),
            country_code: val(Form::Plain, NS_IPTC, "CountryCode"),
        },
        edit: get(&d, NS_SIFT, "Edit")
            .and_then(|j| serde_json::from_str::<Edit>(&j).ok())
            .map(|e| e.sanitize())
            .filter(|e| !e.is_identity()),
    }
}

/// Where the photo was taken, as a sidecar says (`exif:GPSLatitude`/`GPSLongitude`, which Lightroom's
/// Map module writes): [latitude, longitude].
pub fn gps(xml: &str) -> Option<[f64; 2]> {
    let d = Doc::parse(xml).ok()?;
    let lat = parse_gps_coord(&get(&d, NS_EXIF, "GPSLatitude")?)?;
    let lon = parse_gps_coord(&get(&d, NS_EXIF, "GPSLongitude")?)?;
    crate::places::valid([lat, lon])
}

/// An XMP GPS coordinate: "DDD,MM,SSk" or "DDD,MM.mmk" (k: N, S, E or W), as the XMP spec writes them.
pub fn parse_gps_coord(v: &str) -> Option<f64> {
    let v = v.trim();
    let dir = v.chars().last()?.to_ascii_uppercase();
    let sign = match dir {
        'N' | 'E' => 1.0,
        'S' | 'W' => -1.0,
        _ => return None,
    };
    let parts: Vec<f64> = v[..v.len() - 1].split(',').map(|p| p.trim().parse::<f64>()).collect::<Result<_, _>>().ok()?;
    let deg = match parts.as_slice() {
        [d, m] => d + m / 60.0,
        [d, m, s] => d + m / 60.0 + s / 3600.0,
        _ => return None,
    };
    deg.is_finite().then_some(sign * deg)
}

// ---------- Lightroom's marks read back (J6-01) ----------

/// Marks Lightroom (or LightCraft, for the flag) set in a sidecar (not values Shotseer wrote there).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightroomMarks {
    /// "pick" / "reject"
    pub flag: Option<String>,
    pub rating: Option<u8>,
    pub label: Option<String>,
}

/// Lightroom's own pick, stars and label in a sidecar: a value counts only if it isn't neutral and
/// isn't exactly what Shotseer last wrote (`shotseer:` markers).
pub fn lightroom_marks(xml: &str) -> LightroomMarks {
    let Ok(d) = Doc::parse(xml) else { return LightroomMarks::default() };
    let theirs = |uri: &str, local: &str, marker: &str| -> Option<String> {
        let v = get(&d, uri, local)?.trim().to_string();
        let ours = get(&d, NS_SIFT, marker).map(|s| s.trim().to_string());
        (!v.is_empty() && ours.as_deref() != Some(v.as_str())).then_some(v)
    };
    LightroomMarks {
        flag: sidecar_flag(&d, true),
        rating: theirs(NS_XMP, "Rating", "Rating").and_then(|v| v.parse::<u8>().ok()).filter(|r| (1..=5).contains(r)),
        label: theirs(NS_XMP, "Label", "Label")
            .and_then(|v| crate::library::LABELS.iter().find(|l| l.eq_ignore_ascii_case(&v)).map(|l| l.to_string())),
    }
}

/// Photos under `dir` whose sidecar holds a Lightroom mark Shotseer doesn't have (only the marks
/// Shotseer lacks: a mark made in Shotseer is never replaced). Reads only.
pub fn read_back_plan(dir: &Path) -> Result<Vec<(PathBuf, LightroomMarks)>> {
    let root = if dir.join(crate::library::STATE_DIR).is_dir() {
        dir.to_path_buf()
    } else {
        crate::library::root_of(&dir.join("x")).with_context(|| format!("{} is not in a shotseer library", dir.display()))?
    };
    let (flags, ratings, labels) =
        (crate::library::load_flags(&root), crate::library::load_ratings(&root), crate::library::load_labels(&root));
    let mut out = vec![];
    let photos = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_file() && crate::media::classify(e.path()) == Some(crate::media::Kind::Raw))
        .map(|e| e.into_path());
    for photo in photos {
        let Target::Sidecar(sidecar, _) = target(&photo) else { continue };
        let Ok(xml) = std::fs::read_to_string(&sidecar) else { continue };
        let rel = photo.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        let mut m = lightroom_marks(&xml);
        if flags.contains_key(&rel) {
            m.flag = None;
        }
        if ratings.contains_key(&rel) {
            m.rating = None;
        }
        if labels.contains_key(&rel) {
            m.label = None;
        }
        if m != LightroomMarks::default() {
            out.push((photo, m));
        }
    }
    Ok(out)
}

/// Bring Lightroom's marks into Shotseer for the photos under `dir` that have none of their own.
/// Returns how many photos got a mark.
pub fn read_back(dir: &Path) -> Result<usize> {
    let plan = read_back_plan(dir)?;
    for (photo, m) in &plan {
        if let Some(f) = &m.flag {
            crate::library::set_flag(photo, Some(f))?;
        }
        if let Some(r) = m.rating {
            crate::library::set_rating(photo, r)?;
        }
        if let Some(l) = &m.label {
            crate::library::set_label(photo, Some(l))?;
        }
    }
    Ok(plan.len())
}
