//! What a library was shot with and what was kept (`shotseer stats --json`): cameras, lenses and
//! focal lengths by photo count, each with its keep rate (picks among flagged photos), from the
//! catalog and your marks; no photo is read.

use crate::catalog::Catalog;
use crate::collections::Marks;
use serde::Serialize;
use std::collections::BTreeMap;

/// Photos with one camera, lens or focal length.
#[derive(Debug, Clone, Default, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Use {
    pub name: String,
    pub photos: usize,
    pub picks: usize,
    pub rejects: usize,
    /// Picks among the photos you flagged (None: none flagged).
    pub keep_rate: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Stats {
    pub photos: usize,
    pub clips: usize,
    pub picks: usize,
    pub rejects: usize,
    pub keep_rate: Option<f32>,
    /// Shot dates (`YYYY-MM-DD`), first and last.
    pub first: Option<String>,
    pub last: Option<String>,
    pub cameras: Vec<Use>,
    pub lenses: Vec<Use>,
    /// "85 mm", most used first.
    pub focal_lengths: Vec<Use>,
}

fn rate(picks: usize, rejects: usize) -> Option<f32> {
    (picks + rejects > 0).then(|| picks as f32 / (picks + rejects) as f32)
}

fn sorted(m: BTreeMap<String, Use>) -> Vec<Use> {
    let mut v: Vec<Use> = m
        .into_values()
        .map(|mut u| {
            u.keep_rate = rate(u.picks, u.rejects);
            u
        })
        .collect();
    v.sort_by(|a, b| b.photos.cmp(&a.photos).then(a.name.cmp(&b.name)));
    v
}

/// Count a library's photos (one per shot: a RAW+JPEG pair is one photo) by camera, lens and focal length.
pub fn of(cat: &Catalog, marks: &Marks) -> Stats {
    let mut s = Stats::default();
    let (mut cams, mut lenses, mut focals) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    for (_, files) in cat.shots() {
        if files.iter().all(|r| r.kind == "video") {
            s.clips += 1;
            continue;
        }
        s.photos += 1;
        let day = files[0].taken.get(..10).map(str::to_string);
        if s.first.is_none() || day < s.first {
            s.first = day.clone();
        }
        if day > s.last {
            s.last = day;
        }
        let flag = files.iter().find_map(|r| marks.flags.get(&r.rel)).map(String::as_str);
        let (p, x) = (usize::from(flag == Some("pick")), usize::from(flag == Some("reject")));
        s.picks += p;
        s.rejects += x;
        let count = |m: &mut BTreeMap<String, Use>, name: String| {
            let u = m.entry(name.clone()).or_insert_with(|| Use { name, ..Default::default() });
            u.photos += 1;
            u.picks += p;
            u.rejects += x;
        };
        count(&mut cams, files.iter().find_map(|r| r.camera.clone()).unwrap_or_else(|| "Unknown camera".into()));
        count(&mut lenses, files.iter().find_map(|r| r.lens.clone()).unwrap_or_else(|| crate::collections::UNKNOWN_LENS.into()));
        if let Some(f) = files.iter().find_map(|r| r.focal) {
            count(&mut focals, format!("{} mm", f.round() as u32));
        }
    }
    s.keep_rate = rate(s.picks, s.rejects);
    s.cameras = sorted(cams);
    s.lenses = sorted(lenses);
    s.focal_lengths = sorted(focals);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Record;

    fn rec(rel: &str, kind: &str, cam: Option<&str>, lens: Option<&str>, focal: Option<f32>) -> Record {
        Record {
            rel: rel.into(),
            size: 1,
            mtime: 1,
            kind: kind.into(),
            taken: format!("2026-11-{}T10:00:00", &rel[..2]),
            camera: cam.map(Into::into),
            lens: lens.map(Into::into),
            focal,
            gps: None,
            side: None,
        }
    }

    #[test]
    fn counts_photos_not_files_and_keep_rates_from_flags() {
        let files = vec![
            rec("08/A.ARW", "raw", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II"), Some(85.0)),
            rec("08/A.JPG", "jpeg", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II"), Some(85.0)),
            rec("08/B.ARW", "raw", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II"), Some(85.0)),
            rec("09/C.JPG", "jpeg", Some("iPhone 17 Pro"), None, Some(24.0)),
            rec("09/D.MP4", "video", None, None, None),
        ];
        let cat = Catalog { files: files.into_iter().map(|r| (r.rel.clone(), r)).collect(), ..Default::default() };
        let mut m = Marks::default();
        m.flags.insert("08/A.JPG".into(), "pick".into());
        m.flags.insert("08/B.ARW".into(), "reject".into());
        let s = of(&cat, &m);
        assert_eq!((s.photos, s.clips, s.picks, s.rejects), (3, 1, 1, 1));
        assert_eq!(s.keep_rate, Some(0.5));
        assert_eq!((s.first.as_deref(), s.last.as_deref()), (Some("2026-11-08"), Some("2026-11-09")));
        assert_eq!(s.cameras[0], Use { name: "ILCE-7M5".into(), photos: 2, picks: 1, rejects: 1, keep_rate: Some(0.5) });
        assert_eq!(s.lenses[1].name, "Unknown lens");
        assert_eq!(s.lenses[1].keep_rate, None, "nothing flagged");
        assert_eq!(s.focal_lengths.iter().map(|u| (u.name.as_str(), u.photos)).collect::<Vec<_>>(), [("85 mm", 2), ("24 mm", 1)]);
    }
}
