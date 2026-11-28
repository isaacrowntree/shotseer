//! A library day's automatic verdicts, as the day view gets them (`cull_day`): the analysis runs on
//! the day's own stacks (`stacks`: the grid's grouping, so an analysis arriving never regroups it,
//! J3-01), the taste model keeps about the share of a day you usually keep, and every call carries
//! its reason, the close calls the cut-off dropped included (E-A4).

use crate::api::{CullDto, FrameGood, GroupFaces, PersonFace};
use crate::cull::{Group, Options, Report, Signals, StackKind, analyse_groups};
use crate::stacks::StackRef;
use std::collections::{BTreeMap, HashSet};

/// What the verdicts need of a shot.
#[derive(Debug, Clone)]
pub struct DayShot {
    pub id: String,
    pub stack: Option<StackRef>,
    /// Made by a tool: kept out of best-frame contests (it's the same moment, edited).
    pub tool_output: bool,
}

/// The analysis groups of a day: each stack's measured members in the order shown.
pub fn groups(shots: &[DayShot]) -> Vec<Group> {
    let mut by: BTreeMap<&str, (StackKind, Vec<usize>, Option<usize>)> = BTreeMap::new();
    let mut order: Vec<&str> = vec![];
    for (i, s) in shots.iter().enumerate() {
        let Some(r) = &s.stack else { continue };
        if s.tool_output && r.kind != StackKind::Tool {
            continue;
        }
        let e = by.entry(r.id.as_str()).or_insert_with(|| {
            order.push(r.id.as_str());
            (r.kind, vec![], None)
        });
        e.1.push(i);
        if r.top {
            e.2 = Some(i);
        }
    }
    order.into_iter().filter_map(|id| by.remove(id)).map(|(kind, members, top)| Group { members, kind, top }).collect()
}

/// Keep about `keep` of the candidates (shot, score), best first. Returns the kept shots and the
/// close calls: the next ones below the cut (a quarter of `keep`, at least two), with their rank.
pub fn keep_top(cands: &[(usize, f32)], keep: usize) -> (HashSet<usize>, Vec<(usize, usize)>) {
    let mut c = cands.to_vec();
    c.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let kept = c.iter().take(keep).map(|x| x.0).collect();
    let close = c.iter().enumerate().skip(keep).take((keep / 4).max(2)).map(|(r, x)| (x.0, r + 1)).collect();
    (kept, close)
}

/// The day's verdicts. `taste`: each shot's taste score and how many to keep (None: no taste model,
/// every good frame stays suggested). `name`: the People name of a face (shot index, box), if any.
pub fn verdicts(
    shots: &[DayShot],
    signals: &[Option<Signals>],
    taste: Option<(&[Option<f32>], usize)>,
    name: &dyn Fn(usize, [f32; 4]) -> Option<String>,
) -> Vec<CullDto> {
    let report: Report = analyse_groups(signals, &groups(shots), &Options::default());
    let mut verdicts = report.verdicts;
    let mut close: HashSet<usize> = HashSet::new();
    if let Some((scores, keep)) = taste {
        let cand: Vec<(usize, f32)> = verdicts.iter().enumerate().filter_map(|(i, v)| scores.get(i).copied().flatten().filter(|_| v.pick).map(|s| (i, s))).collect();
        if !cand.is_empty() {
            let (top, near) = keep_top(&cand, keep);
            for (i, v) in verdicts.iter_mut().enumerate() {
                if scores.get(i).copied().flatten().is_some() && v.pick && !top.contains(&i) {
                    v.pick = false;
                }
            }
            for (i, rank) in near {
                close.insert(i);
                verdicts[i].reasons.push(format!("close call: number {rank} of the day's good frames, just below the cut of about {keep} (the share you usually keep)"));
            }
            for &i in &top {
                verdicts[i].reasons.push(format!("among the day's best {keep} by your taste"));
            }
        }
    }
    let mut best_of: Vec<Option<usize>> = vec![None; shots.len()];
    for (k, st) in report.stacks.iter().enumerate() {
        for &m in &st.members {
            best_of[m] = Some(k);
        }
    }
    shots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let v = &verdicts[i];
            let st = best_of[i].map(|k| &report.stacks[k]);
            let best = st.is_none_or(|st| st.best == i);
            let faces = st.filter(|st| best && !st.faces.is_empty()).map(|st| GroupFaces {
                people: st
                    .faces
                    .iter()
                    .map(|f| PersonFace {
                        name: name(f.frame, [f.x, f.y, f.w, f.h]),
                        number: f.subject as u32 + 1,
                        shot: shots[f.frame].id.clone(),
                        rect: [f.x, f.y, f.w, f.h],
                        open: f.open,
                    })
                    .collect(),
                frames: st.everyone.iter().map(|e| FrameGood { shot: shots[e.frame].id.clone(), good: e.good as u32, of: e.of as u32 }).collect(),
            });
            CullDto {
                id: s.id.clone(),
                best,
                blurry: v.blurry,
                misfire: v.misfire,
                eyes_closed: v.eyes_closed,
                soft_face: v.soft_face,
                suggested: v.pick,
                close_call: close.contains(&i),
                reasons: v.reasons.clone(),
                faces,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stacks::Kind;

    fn sig(t: i64, sharp: f32) -> Option<Signals> {
        Some(Signals {
            sharpness: sharp,
            brightness: 0.4,
            clipped_dark: 0.0,
            clipped_bright: 0.0,
            detail: 0.2,
            // Different pictures: the old rule would never have grouped them; the day's stacks do.
            dhash: (t as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15),
            taken_ms: t,
            exposure_bias: None,
            aspect: 1.5,
            faces: None,
            scene: None,
        })
    }

    fn shot(id: &str, stack: Option<(&str, Kind, bool, u32)>) -> DayShot {
        DayShot { id: id.into(), stack: stack.map(|(s, kind, top, size)| StackRef { id: s.into(), kind, top, size, index: 0 }), tool_output: false }
    }

    #[test]
    fn the_analysis_uses_the_days_own_stacks() {
        // J3-01: the grid grouped a, b, c as a burst by time; the analysis ranks inside it and adds
        // no stack of its own, however the pictures look.
        let shots = [shot("a", Some(("s", Kind::Burst, true, 3))), shot("b", Some(("s", Kind::Burst, false, 3))), shot("c", Some(("s", Kind::Burst, false, 3))), shot("d", None)];
        let sig = [sig(0, 50.0), sig(200, 100.0), sig(400, 10.0), sig(9000, 80.0)];
        let v = verdicts(&shots, &sig, None, &|_, _| None);
        assert_eq!(v.iter().map(|x| x.best).collect::<Vec<_>>(), [false, true, false, true]);
        assert!(v[2].blurry && v[2].reasons[0].starts_with("soft: 10%"));
        assert!(v[1].reasons[0].starts_with("best of 3 in its burst"));
        // A tool's output inside the burst stays out of the contest.
        let mut with_output = shots.to_vec();
        with_output[2].tool_output = true;
        let v = verdicts(&with_output, &sig, None, &|_, _| None);
        assert!(!v[2].blurry, "an edited copy isn't called soft against its burst");
    }

    #[test]
    fn keep_about_n_lists_the_close_calls_it_dropped() {
        let cands: Vec<(usize, f32)> = (0..12).map(|i| (i, 1.0 - i as f32 * 0.05)).collect();
        let (kept, close) = keep_top(&cands, 8);
        assert_eq!(kept.len(), 8);
        assert_eq!(close, [(8, 9), (9, 10)], "the next two below a cut of 8, with their rank");
        // Through verdicts: four good singles, keep two.
        let shots: Vec<DayShot> = ["a", "b", "c", "d"].iter().map(|i| shot(i, None)).collect();
        let sig: Vec<_> = (0..4).map(|i| sig(i * 10_000, 100.0)).collect();
        let scores = [Some(0.9), Some(0.2), Some(0.8), Some(0.5)];
        let v = verdicts(&shots, &sig, Some((&scores, 2)), &|_, _| None);
        assert_eq!(v.iter().map(|x| x.suggested).collect::<Vec<_>>(), [true, false, true, false]);
        assert_eq!(v.iter().map(|x| x.close_call).collect::<Vec<_>>(), [false, true, false, true]);
        assert!(v[3].reasons.iter().any(|r| r.starts_with("close call: number 3")), "{:?}", v[3].reasons);
    }
}
