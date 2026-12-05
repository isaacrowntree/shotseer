//! People's face regions as MWG regions (P-X1, the Metadata Working Group's `mwg-rs:Regions`),
//! which Lightroom Classic, LightCraft, digiKam and Photo Mechanic read as named faces. Written only
//! for named people and only while the user shares names (`people.xmp_names`); with names off,
//! the regions shotseer wrote are taken out again. shotseer owns the property only while it is
//! exactly what shotseer wrote (`shotseer:Regions`, a hash): regions drawn or named in another app
//! are never replaced. [`read`] gives any sidecar's named regions back (for People to take names
//! from).
//!
//! Areas follow the MWG guidelines (2.0, §5.9): normalized, `x`/`y` the centre, relative to the
//! image as stored (before its EXIF orientation is applied); People's boxes are fractions of the
//! upright picture, so they're turned back by the orientation.

use super::doc::{self, Doc, Elem, Node, RDF};
use super::{Loc, Merged, NS_SIFT, child, find, get, home_for, remove, set, short_hash};
use anyhow::Result;

pub const NS_MWG_RS: &str = "http://www.metadataworkinggroup.com/schemas/regions/";
pub const NS_ST_AREA: &str = "http://ns.adobe.com/xmp/sType/Area#";
pub const NS_ST_DIM: &str = "http://ns.adobe.com/xap/1.0/sType/Dimensions#";

/// A named face: the box as fractions of the upright picture (left, top, width, height).
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub name: String,
    pub rect: [f32; 4],
}

/// What shotseer wants for a photo's regions.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Faces {
    /// Names not shared: take out the regions shotseer wrote.
    #[default]
    Off,
    /// Not known (People has no store here): leave whatever is there.
    Unknown,
    /// These named faces, with the photo's EXIF orientation.
    Set(Vec<Face>, u16),
}

/// A box on the upright picture → the same box on the stored image (EXIF orientation 1–8).
pub fn to_stored(r: [f32; 4], orientation: u16) -> [f32; 4] {
    let [x, y, w, h] = r;
    match orientation {
        2 => [1.0 - x - w, y, w, h],
        3 => [1.0 - x - w, 1.0 - y - h, w, h],
        4 => [x, 1.0 - y - h, w, h],
        5 => [y, x, h, w],
        6 => [y, 1.0 - x - w, h, w],
        7 => [1.0 - y - h, 1.0 - x - w, h, w],
        8 => [1.0 - y - h, x, h, w],
        _ => r,
    }
}

/// The inverse of [`to_stored`].
pub fn to_upright(r: [f32; 4], orientation: u16) -> [f32; 4] {
    let inverse = match orientation {
        6 => 8,
        8 => 6,
        o => o,
    };
    to_stored(r, inverse)
}

fn f(v: f32) -> String {
    let s = format!("{:.5}", v.clamp(0.0, 1.0));
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn xml(faces: &[Face], o: u16, p: (&str, &str, &str, &str), ind: &str) -> String {
    let (mwg, area, rdf, _dim) = p;
    let mut x = format!("<{mwg}:Regions {rdf}:parseType=\"Resource\">\n{ind} <{mwg}:RegionList>\n{ind}  <{rdf}:Bag>");
    for face in faces {
        let [l, t, w, h] = to_stored(face.rect, o);
        x.push_str(&format!(
            "\n{ind}   <{rdf}:li>\n{ind}    <{rdf}:Description {mwg}:Name=\"{}\" {mwg}:Type=\"Face\">\n{ind}     <{mwg}:Area {area}:x=\"{}\" {area}:y=\"{}\" {area}:w=\"{}\" {area}:h=\"{}\" {area}:unit=\"normalized\"/>\n{ind}    </{rdf}:Description>\n{ind}   </{rdf}:li>",
            doc::escape(&face.name, true),
            f(l + w / 2.0),
            f(t + h / 2.0),
            f(w),
            f(h),
        ));
    }
    x.push_str(&format!("\n{ind}  </{rdf}:Bag>\n{ind} </{mwg}:RegionList>\n{ind}</{mwg}:Regions>"));
    x
}

/// Merge `want` into the sidecar's `mwg-rs:Regions`.
pub(super) fn merge(d: &mut Doc, want: &Faces, m: &mut Merged) -> Result<()> {
    let marker = get(d, NS_SIFT, "Regions");
    let cur = match find(d, NS_MWG_RS, "Regions") {
        Some(Loc::Child(p, i)) => Some((p.clone(), i, child(d, &p, i).to_xml())),
        Some(Loc::Attr(..)) => return Ok(()),
        None => None,
    };
    let owned = match &cur {
        None => true,
        Some((_, _, x)) => marker.as_deref() == Some(short_hash(x).as_str()),
    };
    let faces = match want {
        Faces::Unknown => return Ok(()),
        Faces::Set(f, o) if !f.is_empty() => Some((f, *o)),
        _ => None,
    };
    let Some((faces, o)) = faces else {
        // Nothing to write: take out only what shotseer wrote.
        if let Some((p, i, _)) = cur
            && owned
            && marker.is_some()
        {
            d.elem_mut(&p).remove_child(i);
            remove(d, NS_SIFT, "Regions");
            m.changes.push("face regions removed".into());
        }
        return Ok(());
    };
    if !owned {
        m.kept.push("face regions: drawn or named in another app".into());
        return Ok(());
    }
    let (home, mwg) = home_for(d, NS_MWG_RS)?;
    let mut declare = |uri: &str, want: &str| -> String {
        let sc = d.descriptions().into_iter().find(|(q, _)| *q == home).map(|(_, sc)| sc.prefix_for(uri).map(String::from));
        match sc.flatten() {
            Some(p) => p,
            None => {
                d.elem_mut(&home).push_attr(&format!("xmlns:{want}"), uri);
                want.to_string()
            }
        }
    };
    let area = declare(NS_ST_AREA, "stArea");
    let rdf = declare(RDF, "rdf");
    let ind = format!("{} ", d.indent_of(&home).trim_start_matches(['\r', '\n']));
    let new = xml(faces, o, (&mwg, &area, &rdf, ""), &ind);
    if cur.as_ref().is_some_and(|c| c.2 == new) {
        return Ok(());
    }
    if let Some((p, i, _)) = &cur {
        d.elem_mut(p).remove_child(*i);
    }
    let base = d.indent_of(&home);
    d.elem_mut(&home).push_child(doc::fragment(&new)?, &base);
    set(d, NS_SIFT, "Regions", &short_hash(&new))?;
    m.changes.push(format!("face regions ({})", faces.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")));
    Ok(())
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// An attribute or child element's value by local name (MWG writers use both forms).
fn prop(e: &Elem, name: &str) -> Option<String> {
    e.attrs.iter().find(|a| local(&a.name) == name).map(|a| a.value()).or_else(|| {
        e.children.iter().find_map(|n| match n {
            Node::Elem(c) if local(&c.name) == name && c.child_elems().next().is_none() => Some(c.text()),
            _ => None,
        })
    })
}

fn walk<'a>(e: &'a Elem, out: &mut Vec<&'a Elem>) {
    out.push(e);
    for (_, c) in e.child_elems() {
        walk(c, out);
    }
}

/// The named face regions in a sidecar (any writer's), as boxes on the upright picture.
pub fn read(xml_text: &str, orientation: u16) -> Vec<Face> {
    let Ok(d) = Doc::parse(xml_text) else { return vec![] };
    let Some(Loc::Child(p, i)) = find(&d, NS_MWG_RS, "Regions") else { return vec![] };
    let mut all = Vec::new();
    walk(child(&d, &p, i), &mut all);
    let mut out = Vec::new();
    for e in all {
        let Some(name) = prop(e, "Name").filter(|n| !n.trim().is_empty()) else { continue };
        if prop(e, "Type").is_some_and(|t| t != "Face") {
            continue;
        }
        let Some(area) = e.child_elems().map(|(_, c)| c).find(|c| local(&c.name) == "Area") else { continue };
        let num = |k: &str| prop(area, k).and_then(|v| v.parse::<f32>().ok());
        let (Some(cx), Some(cy), Some(w), Some(h)) = (num("x"), num("y"), num("w"), num("h")) else { continue };
        out.push(Face { name: name.trim().to_string(), rect: to_upright([cx - w / 2.0, cy - h / 2.0, w, h], orientation) });
    }
    out
}

/// How much two boxes overlap (intersection over union).
fn iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    let i = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    let u = a[2] * a[3] + b[2] * b[3] - i;
    if u > 0.0 { i / u } else { 0.0 }
}

/// Names for faces from regions (`faces`: (face id, box on the upright picture)): each region names
/// the face it covers best, when they overlap by at least 40%.
pub fn match_names(regions: &[Face], faces: &[(i64, [f32; 4])]) -> Vec<(i64, String)> {
    let mut out: Vec<(i64, String)> = Vec::new();
    for r in regions {
        let best = faces.iter().map(|(id, b)| (*id, iou(r.rect, *b))).filter(|(_, o)| *o >= 0.4).max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((id, _)) = best
            && !out.iter().any(|(i, _)| *i == id)
        {
            out.push((id, r.name.clone()));
        }
    }
    out
}

/// People read back from sidecars (P-X1): a named region in a photo's sidecar (written by
/// Lightroom, digiKam, or shotseer elsewhere) names the person whose face it covers, if that
/// person has no name yet. Never renames someone named. Returns how many people got a name.
pub fn take_names(store: &crate::people::Store, photos: &[std::path::PathBuf]) -> Result<usize> {
    let mut named = 0;
    let persons: std::collections::HashMap<i64, Option<String>> = store.persons()?.into_iter().map(|p| (p.id, p.name)).collect();
    let mut given: std::collections::HashSet<i64> = Default::default();
    let faces = store.faces()?;
    for photo in photos {
        let super::Target::Sidecar(sidecar, _) = super::target(photo) else { continue };
        let Ok(text) = std::fs::read_to_string(&sidecar) else { continue };
        let o = crate::media::read_meta(photo).map(|m| m.orientation).unwrap_or(1);
        let regions = read(&text, o);
        if regions.is_empty() {
            continue;
        }
        let rel = store.rel(photo);
        let mine: Vec<(i64, [f32; 4])> = faces.iter().filter(|f| f.rel == rel).map(|f| (f.id, f.rect)).collect();
        for (face, name) in match_names(&regions, &mine) {
            let Some(person) = faces.iter().find(|f| f.id == face).and_then(|f| f.person) else { continue };
            if persons.get(&person).is_some_and(|n| n.is_none()) && given.insert(person) {
                store.rename(person, Some(&name))?;
                named += 1;
            }
        }
    }
    Ok(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
   xmp:Rating="3">
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    fn run(xml_text: &str, want: &Faces) -> (String, Merged) {
        let mut d = Doc::parse(xml_text).unwrap();
        let mut m = Merged::default();
        merge(&mut d, want, &mut m).unwrap();
        (d.write(), m)
    }

    #[test]
    fn named_faces_are_written_as_mwg_regions_and_read_back() {
        let maria = Face { name: "Maria".into(), rect: [0.1, 0.2, 0.2, 0.3] };
        let (out, m) = run(EMPTY, &Faces::Set(vec![maria.clone()], 1));
        assert!(m.changes[0].starts_with("face regions (Maria)"), "{:?}", m.changes);
        assert!(out.contains("mwg-rs:Name=\"Maria\"") && out.contains("mwg-rs:Type=\"Face\""), "{out}");
        assert!(out.contains("stArea:x=\"0.2\"") && out.contains("stArea:y=\"0.35\""), "the centre: {out}");
        assert!(out.contains("xmp:Rating=\"3\""), "everything else kept");
        let back = read(&out, 1);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].name, "Maria");
        for (a, b) in back[0].rect.iter().zip(maria.rect) {
            assert!((a - b).abs() < 1e-4);
        }
        // Again: nothing to change.
        let (again, m2) = run(&out, &Faces::Set(vec![maria], 1));
        assert!(m2.changes.is_empty());
        assert_eq!(again, out);
        // Names no longer shared: shotseer's regions go.
        let (off, m3) = run(&out, &Faces::Off);
        assert!(!off.contains("mwg-rs:Regions") && !off.contains("shotseer:Regions"), "{off}");
        assert_eq!(m3.changes, ["face regions removed"]);
    }

    #[test]
    fn regions_from_another_app_are_never_replaced_but_are_read() {
        // digiKam/Lightroom style: element form, a name shotseer didn't write.
        let theirs = EMPTY.replace(
            "   xmp:Rating=\"3\">",
            "   xmp:Rating=\"3\" xmlns:mwg-rs=\"http://www.metadataworkinggroup.com/schemas/regions/\" xmlns:stArea=\"http://ns.adobe.com/xmp/sType/Area#\">\n   <mwg-rs:Regions rdf:parseType=\"Resource\"><mwg-rs:RegionList><rdf:Bag><rdf:li rdf:parseType=\"Resource\"><mwg-rs:Name>Juan</mwg-rs:Name><mwg-rs:Type>Face</mwg-rs:Type><mwg-rs:Area stArea:x=\"0.5\" stArea:y=\"0.5\" stArea:w=\"0.2\" stArea:h=\"0.2\" stArea:unit=\"normalized\"/></rdf:li></rdf:Bag></mwg-rs:RegionList></mwg-rs:Regions>",
        );
        let (out, m) = run(&theirs, &Faces::Set(vec![Face { name: "Maria".into(), rect: [0.1, 0.1, 0.1, 0.1] }], 1));
        assert_eq!(out, theirs, "left alone");
        assert_eq!(m.kept, ["face regions: drawn or named in another app"]);
        let (off, _) = run(&theirs, &Faces::Off);
        assert_eq!(off, theirs, "names off never removes another app's regions");
        let r = read(&theirs, 1);
        assert_eq!(r, [Face { name: "Juan".into(), rect: [0.4, 0.4, 0.2, 0.2] }]);
    }

    #[test]
    fn regions_name_the_face_they_cover() {
        let r =
            vec![Face { name: "Juan".into(), rect: [0.4, 0.4, 0.2, 0.2] }, Face { name: "Nobody".into(), rect: [0.0, 0.0, 0.05, 0.05] }];
        let faces = vec![(1, [0.41, 0.42, 0.2, 0.19]), (2, [0.7, 0.1, 0.2, 0.2])];
        assert_eq!(match_names(&r, &faces), [(1, "Juan".to_string())]);
    }

    #[test]
    fn boxes_turn_with_the_orientation() {
        // A face at the top left of a portrait shown upright from a sideways (6) stored image.
        let up = [0.1, 0.2, 0.3, 0.1];
        for o in 1..=8 {
            let back = to_upright(to_stored(up, o), o);
            for (a, b) in back.iter().zip(up) {
                assert!((a - b).abs() < 1e-6, "orientation {o}: {back:?}");
            }
        }
        // 6: stored image is rotated 90° CCW from what's shown: the shown top-left lands at the stored bottom-left.
        assert_eq!(to_stored([0.0, 0.0, 0.2, 0.1], 6), [0.0, 0.8, 0.1, 0.2]);
    }
}
