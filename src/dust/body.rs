//! A camera body's dust over time: every analysed day of a library, per body, merged into one
//! map. It seeds the days that have too few smooth frames to find their specks alone (a known
//! speck needs less evidence), and it tells when a speck appeared and when it went (cleaned,
//! or moved): a speck that was looked for on a day, measurable there and not seen, is gone.

use super::{Aperture, DayDust, Speck, VERSION};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// One speck of a body, across days.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
pub struct BodySpeck {
    /// Sensor fractions; radius of the long edge (at the narrowest apertures seen).
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub depth: f32,
    pub aperture: Option<Aperture>,
    /// Day folder names (sorted) where it was found.
    pub days: Vec<String>,
    /// Days where it was looked for, measurable, and not there.
    pub absent: Vec<String>,
}

impl BodySpeck {
    pub fn first(&self) -> &str {
        self.days.first().map(String::as_str).unwrap_or_default()
    }
    pub fn last(&self) -> &str {
        self.days.last().map(String::as_str).unwrap_or_default()
    }
    /// Seen on the latest day it could be checked?
    pub fn present(&self) -> bool {
        self.absent.last().is_none_or(|a| a.as_str() < self.last())
    }
}

/// What changed on a day.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
pub struct Change {
    pub day: String,
    /// "appeared" or "gone".
    pub kind: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
pub struct BodyMap {
    pub body: String,
    pub days: Vec<String>,
    pub specks: Vec<BodySpeck>,
    pub changes: Vec<Change>,
}

/// Same speck? Within its radius plus 0.3 % of the long edge (lens corrections move the
/// embedded JPEG's pixels a little between lenses).
fn same(ax: f32, ay: f32, ar: f32, bx: f32, by: f32, br: f32) -> bool {
    // x and y are fractions of different edges; 3:2 is close enough for matching.
    let (dx, dy) = (ax - bx, (ay - by) / 1.5);
    dx.hypot(dy) < ar.max(br) + 0.003
}

/// Build every body's map from the days' results, in day order (folder names start with the date).
pub fn build(days: &[DayDust]) -> Vec<BodyMap> {
    let mut days: Vec<&DayDust> = days.iter().collect();
    days.sort_by(|a, b| a.day.cmp(&b.day));
    let mut maps: Vec<BodyMap> = vec![];
    for d in days {
        for b in &d.bodies {
            let i = match maps.iter().position(|m| m.body == b.body) {
                Some(i) => i,
                None => {
                    maps.push(BodyMap { body: b.body.clone(), days: vec![], specks: vec![], changes: vec![] });
                    maps.len() - 1
                }
            };
            let m = &mut maps[i];
            m.days.push(d.day.clone());
            // Round specks only: a hair is found again from each day's own stack.
            for s in b.specks.iter().filter(|s| s.line.is_empty()) {
                match m.specks.iter_mut().find(|k| same(k.x, k.y, k.r, s.x, s.y, s.r)) {
                    Some(k) => {
                        k.days.push(d.day.clone());
                        // Back after being missed: it was moved or cleaned and is back, or was
                        // too faint to tell that day; either way it is here now.
                        if s.aperture.is_some() {
                            k.aperture = s.aperture;
                        }
                        (k.x, k.y, k.r, k.depth) = (s.x, s.y, s.r, s.depth);
                    }
                    None => {
                        m.changes.push(Change { day: d.day.clone(), kind: "appeared".into(), x: s.x, y: s.y });
                        m.specks.push(BodySpeck {
                            x: s.x,
                            y: s.y,
                            r: s.r,
                            depth: s.depth,
                            aperture: s.aperture,
                            days: vec![d.day.clone()],
                            absent: vec![],
                        });
                    }
                }
            }
            for a in &b.absent {
                if let Some(k) = m.specks.iter_mut().find(|k| same(k.x, k.y, k.r, a.x, a.y, a.r) && k.last() < d.day.as_str()) {
                    if k.present() {
                        m.changes.push(Change { day: d.day.clone(), kind: "gone".into(), x: k.x, y: k.y });
                    }
                    k.absent.push(d.day.clone());
                }
            }
        }
    }
    maps
}

/// Every cached day result of a library's state folder (`.shotseer`), current version only.
pub fn cached_days(state: &Path) -> Vec<DayDust> {
    let dir = state.join(format!("dust-v{VERSION}"));
    let mut out: Vec<DayDust> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<DayDust>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|d| d.version == VERSION)
        .collect();
    out.sort_by(|a, b| a.day.cmp(&b.day));
    out
}

/// The specks a body is known to have from other days (to seed `day`), present ones only.
pub fn seeds(state: &Path, body: &str, except_day: &str) -> Vec<Speck> {
    let days: Vec<DayDust> = cached_days(state).into_iter().filter(|d| d.day != except_day).collect();
    build(&days)
        .into_iter()
        .filter(|m| m.body == body)
        .flat_map(|m| m.specks)
        .filter(BodySpeck::present)
        .map(|k| Speck {
            x: k.x,
            y: k.y,
            r: k.r,
            depth: k.depth,
            seen: 0,
            measurable: 0,
            confidence: 0.0,
            aperture: k.aperture,
            seeded: true,
            line: vec![],
            hits: vec![],
        })
        .collect()
}
