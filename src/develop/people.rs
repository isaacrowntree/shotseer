//! Who the photo is about (stream AUTOFIX, ADR 0025): the subject, their partner, the crowd. A mask in
//! `people` mode (`matte`) lifted every person Vision's segmentation found, so on a dance floor the
//! crowd behind came out of the darkness the club look leans into (DSC00962, DSC01151), and so did a
//! man beside the woman the frame is about (DSC01001). Here, after focalcut's rule for who a dance
//! shot is about (`focalcut/reel/subject_engine.py`):
//!
//! - **people**: the segmentation split by the bodies found on it ([`layout`]). Vision's person
//!   instances give one blob over a club frame (DSC01001, DSC01159), so each body Vision finds
//!   (poses with their head, arms, hips and knees; heads alone; four turns, as the keep-outs look)
//!   claims the segmentation round its skeleton, then along itself up to half a shoulder width
//!   (hair, a hand, the hips); what no body claims is a piece of its own, with no head;
//! - **score**, in the edit's frame (only what its crop shows) = (0.25 + mean saliency) ×
//!   (nearness / the nearest's)² × √(area / the largest's): salient, near, large. Saliency is
//!   Vision's attention-based saliency (in place of BiRefNet), nearness the head's size (a stand-in
//!   for depth: twice the size, about twice as near), the head found on the camera's picture, else
//!   on the edit's render (`autoface`); a piece with no head scores nothing. Sharpness is left out
//!   on purpose: a dancer under a slow shutter blurs, a bystander stands still;
//! - **roles**: the best is the subject, and so is anyone at [`KEEP`] of its score or mostly inside
//!   the edit's subject ellipses ([`INSIDE`]: the owner put them on who the frame is about); a
//!   **partner** is someone at [`PARTNER`] of it whose outline runs along a subject's for
//!   [`JOINED`] head sizes at a similar scale ([`SCALE`]): an embrace or a dance hold, at most two;
//!   everyone else is **crowd**;
//! - the lift ([`selected`]) keeps the matte only over the subjects and partners (each matte pixel
//!   belongs to the nearest person within [`REACH`]), and the falloff eases where lit only round
//!   them ([`EASE_AROUND`]): the room and the crowd stay as dark as the ellipses alone made them.
//!
//! Kept per photo in `<cache>/siftshot/people` (labels and saliency as a PNG, the people as JSON),
//! from the camera's picture lifted where dark, upright, like the matte. An edit carries its roles
//! as points in the upright photo (`Mask::people`, [`PersonRole`]), so the choice survives turns and
//! crops and an agent can override it; an edit with none lifts everyone (as before, so no saved edit
//! changes until its roles are set).

use super::matte::{Matte, dims};
use image::GrayImage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Someone at this share of the best score is a subject too (focalcut's `KEEP`).
pub const KEEP: f32 = 0.45;
/// A partner needs this share of the best score and to be joined to a subject at a similar scale
/// (focalcut's lower bar for a partner, who "is often darker or half hidden": DSC00975's woman,
/// embracing the man in the cap, 0.22).
pub const PARTNER: f32 = 0.2;
/// Joined: their outlines run within [`TOUCH`] of each other for this many of the smaller head's
/// size (an embrace or a dance hold; a hand brushing past is shorter).
pub const JOINED: f32 = 1.5;
/// How near two outlines are to count as touching (a share of the long edge).
pub const TOUCH: f32 = 0.01;
/// At a similar scale: the smaller head at least this share of the larger (a face in profile reads
/// smaller: DSC00975's embrace is 0.58).
pub const SCALE: f32 = 0.55;
/// How far round the lifted people the falloff eases where lit (Gaussian, a share of the long edge).
pub const EASE_AROUND: f32 = 0.03;
/// Someone this much inside the edit's subject ellipses is a subject.
pub const INSIDE: f32 = 0.5;
/// Arm and leg joints count from this confidence.
pub const LIMB_SURE: f32 = 0.3;
/// A matte pixel belongs to the nearest person within this reach (a share of the long edge: the
/// matte's growth past the outline, `matte::GROW`, and some).
pub const REACH: f32 = 0.04;
/// Pieces of the segmentation smaller than this share of the frame aren't people.
const MIN_PIECE: f32 = 0.003;
/// The bump when how people are found or scored changes (cache key).
const VERSION: u32 = 1;

/// What someone is to the photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LiftRole {
    /// Who the photo is about: lifted.
    Subject,
    /// With a subject (an embrace, a dance hold): lifted.
    Partner,
    /// Everyone else: left in the falloff.
    Crowd,
}

impl LiftRole {
    pub fn lifted(self) -> bool {
        self != LiftRole::Crowd
    }
}

/// One person's role in an edit: a point on them in the upright photo (fractions of its width and
/// height, like `Mask::keepouts`) and the role. The person under the point gets the role.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct PersonRole {
    pub at: [f32; 2],
    pub role: LiftRole,
}

/// One person found in a photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// Their label in [`Layout::labels`].
    pub label: u8,
    /// A point on them (the label's pixel nearest their centre of mass), fractions of the upright photo.
    pub at: [f32; 2],
    /// Their box, fractions of the upright photo.
    pub bbox: [f32; 4],
    /// Share of the frame.
    pub area: f32,
    /// Mean saliency over them, 0…1.
    pub saliency: f32,
    /// Their head's size (a share of the long edge), 0 when none was found.
    pub head: f32,
    /// The nearness used (head size, or the size from their height).
    pub near: f32,
    /// The subject score.
    pub score: f32,
}

/// The people in a photo: a label per pixel of the matte's size (0 nobody), and each person.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub w: u32,
    pub h: u32,
    pub labels: Vec<u8>,
    /// Saliency per pixel (0…255), empty when there was none.
    pub saliency: Vec<u8>,
    pub people: Vec<Found>,
}

/// One person's role as decided, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Decided {
    /// A point on them, fractions of the upright photo.
    pub at: [f32; 2],
    pub role: LiftRole,
    /// Why, in a few words ("the best score", "joined to the subject at 0.38 of the best").
    pub why: String,
    /// Their score as a share of the best.
    pub score: f32,
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Connected pieces of `on` (4-neighbours): a label per pixel (0 off) and each piece's pixel count.
fn pieces(on: &[bool], w: usize, h: usize) -> (Vec<u32>, Vec<usize>) {
    let mut label = vec![0u32; w * h];
    let mut sizes = vec![0usize];
    for start in 0..w * h {
        if !on[start] || label[start] != 0 {
            continue;
        }
        let l = sizes.len() as u32;
        sizes.push(0);
        let mut stack = vec![start];
        label[start] = l;
        while let Some(i) = stack.pop() {
            sizes[l as usize] += 1;
            let (x, y) = (i % w, i / w);
            let mut push = |j: usize| {
                if on[j] && label[j] == 0 {
                    label[j] = l;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
    }
    (label, sizes)
}

/// Each pixel's nearest label (8-neighbour steps) within `reach` px, 0 beyond it.
fn nearest(labels: &[u8], w: usize, h: usize, reach: usize) -> Vec<u8> {
    let mut out = labels.to_vec();
    let mut front: Vec<usize> = (0..w * h).filter(|&i| labels[i] != 0).collect();
    for _ in 0..reach {
        let mut next = vec![];
        for &i in &front {
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if out[j] == 0 {
                    out[j] = out[i];
                    next.push(j);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        front = next;
    }
    out
}

/// A body found, in fractions of the photo: its head's box, if one was found, and its joints (the
/// names `faces::heads::Joint` uses).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    pub head: Option<[f32; 4]>,
    /// (name, where, confidence).
    pub joints: Vec<(String, [f32; 2], f32)>,
}

/// Distance from `p` to the segment `a`–`b`.
fn to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// Whether `p` is inside the convex quad `q` (any winding).
fn in_quad(p: [f32; 2], q: &[[f32; 2]; 4]) -> bool {
    let side = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s: Vec<f32> = (0..4).map(|k| side(q[k], q[(k + 1) % 4])).collect();
    s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
}

/// What a body claims of the picture, in px: shapes (segments with a radius, a quad) round its
/// skeleton, and the row below which its legs are carried down.
struct Claim {
    segs: Vec<([f32; 2], [f32; 2], f32)>,
    quad: Option<[[f32; 2]; 4]>,
    head_box: Option<[f32; 4]>,
    legs_from: Option<f32>,
    legs_x: (f32, f32),
    head: f32,
    /// How far (px, along the person) the claim reaches past its shapes: hair, a hand, the hips.
    reach: f32,
}

impl Claim {
    /// How far inside the claim a pixel is: ≤ 1 claimed (smaller is nearer the skeleton).
    fn at(&self, p: [f32; 2]) -> f32 {
        let mut d = f32::MAX;
        if let Some(q) = &self.quad
            && in_quad(p, q)
        {
            d = 0.0;
        }
        for (a, b, r) in &self.segs {
            d = d.min(to_segment(p, *a, *b) / r.max(1e-6));
        }
        if let Some(b) = self.head_box {
            let (cx, cy, rx, ry) = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0, b[2] * 0.65, b[3] * 0.65);
            d = d.min(((p[0] - cx) / rx.max(1e-6)).hypot((p[1] - cy) / ry.max(1e-6)));
        }
        d
    }
}

/// A body's claim (see [`layout`]), in px of a `w`×`h` picture. None when there's too little of it.
fn claim(b: &Body, w: f32, h: f32) -> Option<Claim> {
    let j = |n: &str| b.joints.iter().find(|(k, _, _)| k == n).map(|(_, p, _)| [p[0] * w, p[1] * h]);
    // Arms and legs only where Vision is fairly sure (a blurred arm's guess reaches into the next
    // person: DSC01001's raised arm over the man beside her).
    let limb = |n: &str| b.joints.iter().find(|(k, _, c)| k == n && *c >= LIMB_SURE).map(|(_, p, _)| [p[0] * w, p[1] * h]);
    let head_box = b.head.map(|r| [r[0] * w, r[1] * h, r[2] * w, r[3] * h]);
    let head_c = head_box.map(|r| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]).or_else(|| {
        let f: Vec<[f32; 2]> = ["nose", "left_eye", "right_eye", "left_ear", "right_ear"].iter().filter_map(|n| j(n)).collect();
        (!f.is_empty())
            .then(|| [f.iter().map(|p| p[0]).sum::<f32>() / f.len() as f32, f.iter().map(|p| p[1]).sum::<f32>() / f.len() as f32])
    });
    let ears = j("left_ear").zip(j("right_ear")).map(|(a, c)| (a[0] - c[0]).hypot(a[1] - c[1]) * 1.15);
    let head = head_box.map(|r| r[2].max(r[3])).or(ears).unwrap_or(0.0);
    let (ls, rs) = (j("left_shoulder"), j("right_shoulder"));
    let width = match (ls, rs) {
        (Some(a), Some(c)) => (a[0] - c[0]).hypot(a[1] - c[1]).max(head * 1.2),
        _ => head * 1.7,
    };
    if width <= 0.0 {
        return None;
    }
    let mut segs = vec![];
    let mut quad = None;
    let mut legs_from = None;
    let mut legs_x = (f32::MAX, f32::MIN);
    // Down the body: away from the head, else down the picture.
    let mid_sh = match (ls, rs) {
        (Some(a), Some(c)) => Some([(a[0] + c[0]) / 2.0, (a[1] + c[1]) / 2.0]),
        _ => j("neck"),
    };
    let down = match (head_c, mid_sh) {
        (Some(hc), Some(m)) if (m[0] - hc[0]).hypot(m[1] - hc[1]) > 1.0 => {
            let l = (m[0] - hc[0]).hypot(m[1] - hc[1]);
            [(m[0] - hc[0]) / l, (m[1] - hc[1]) / l]
        }
        _ => [0.0, 1.0],
    };
    if let (Some(a), Some(c)) = (ls, rs) {
        let (lh, rh) = match (j("left_hip"), j("right_hip")) {
            (Some(x), Some(y)) => (x, y),
            _ => {
                ([a[0] + down[0] * width * 1.6, a[1] + down[1] * width * 1.6], [c[0] + down[0] * width * 1.6, c[1] + down[1] * width * 1.6])
            }
        };
        quad = Some([a, c, rh, lh]);
        for (p, q) in [(a, c), (c, rh), (rh, lh), (lh, a)] {
            segs.push((p, q, width * 0.3));
        }
        legs_from = Some(lh[1].min(rh[1]));
        legs_x = (lh[0].min(rh[0]) - width * 0.3, lh[0].max(rh[0]) + width * 0.3);
        for (s, e, wr) in [("left_shoulder", "left_elbow", "left_wrist"), ("right_shoulder", "right_elbow", "right_wrist")] {
            if let (Some(p), Some(q)) = (j(s), limb(e)) {
                segs.push((p, q, width * 0.3));
                if let Some(r) = limb(wr) {
                    segs.push((q, r, width * 0.25));
                }
            }
        }
        for (s, e) in [("left_hip", "left_knee"), ("right_hip", "right_knee")] {
            if let (Some(p), Some(q)) = (j(s), limb(e)) {
                segs.push((p, q, width * 0.35));
            }
        }
    } else if let Some(m) = mid_sh.or(head_c) {
        // A head (and perhaps a neck) only: the shoulders and chest under it.
        let start = if mid_sh.is_some() { m } else { [m[0] + down[0] * head * 0.6, m[1] + down[1] * head * 0.6] };
        let end = [start[0] + down[0] * width * 1.6, start[1] + down[1] * width * 1.6];
        segs.push((start, end, width * 0.55));
        legs_from = Some(end[1]);
        legs_x = (end[0] - width * 0.5, end[0] + width * 0.5);
    }
    if let Some(n) = j("neck")
        && let Some(hc) = head_c
    {
        segs.push((hc, n, head.max(width * 0.3) * 0.5));
    }
    if segs.is_empty() && head_box.is_none() {
        return None;
    }
    let size = head_box.map(|r| r[2].min(r[3])).or(ears).unwrap_or(0.0);
    Some(Claim { segs, quad, head_box, legs_from, legs_x, head: size / w.max(h), reach: width * 0.5 })
}

/// The people from Vision's layers, all at the matte's size `w`×`h`: `segment` the person
/// segmentation (0…255), `saliency` (0…255), `bodies` the bodies found (poses and heads). Vision's
/// person instances and the segmentation's pieces can't tell a dancer from the man beside her on a
/// club floor (both join into one piece, DSC01001), so each body claims the segmentation round its
/// skeleton: its head, a torso from the shoulders to the hips (an average torso when the hips
/// weren't found), its arms and thighs, and below the torso its legs straight down; a pixel two
/// claim goes to the nearer skeleton. What no body claims is a person per piece (no head: crowd,
/// unless it scores). Pure, for tests.
pub fn layout(segment: &GrayImage, saliency: Option<&GrayImage>, bodies: &[Body]) -> Layout {
    let (w, h) = (segment.width() as usize, segment.height() as usize);
    let n = w * h;
    let on: Vec<bool> = segment.pixels().map(|p| p[0] > 127).collect();
    let claims: Vec<Claim> = bodies.iter().filter_map(|b| claim(b, w as f32, h as f32)).take(200).collect();
    let mut labels = vec![0u8; n];
    let mut seed_head: Vec<f32> = vec![0.0];
    for i in 0..n {
        if !on[i] {
            continue;
        }
        let p = [(i % w) as f32 + 0.5, (i / w) as f32 + 0.5];
        let best = claims.iter().enumerate().map(|(k, c)| (k, c.at(p))).filter(|(_, d)| *d <= 1.0).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((k, _)) = best {
            labels[i] = (k + 1) as u8;
        }
    }
    // Legs: carried straight down from each torso's foot, within its hips' span.
    for x in 0..w {
        for y in 1..h {
            let i = y * w + x;
            let above = labels[i - w];
            if on[i] && labels[i] == 0 && above != 0 {
                let c = &claims[above as usize - 1];
                if c.legs_from.is_some_and(|f| y as f32 >= f) && (x as f32) >= c.legs_x.0 && (x as f32) <= c.legs_x.1 {
                    labels[i] = above;
                }
            }
        }
    }
    // Along each person from what they claim, up to their reach (hair, a hand, the hips), the
    // nearest claim first.
    let mut front: Vec<usize> = (0..n).filter(|&i| labels[i] != 0).collect();
    let mut step = 0f32;
    while !front.is_empty() {
        step += 1.0;
        let mut next = vec![];
        for &i in &front {
            let (x, y) = (i % w, i / w);
            let lab = labels[i];
            if step > claims[lab as usize - 1].reach {
                continue;
            }
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && on[j] && labels[j] == 0 {
                    labels[j] = lab;
                    next.push(j);
                }
            }
        }
        front = next;
    }
    for c in &claims {
        seed_head.push(c.head);
    }
    // What no body claims: a person per piece.
    let rest: Vec<bool> = (0..n).map(|i| on[i] && labels[i] == 0).collect();
    let (piece, sizes) = pieces(&rest, w, h);
    let mut next_id = seed_head.len();
    let mut ids = vec![0u8; sizes.len()];
    for (k, &size) in sizes.iter().enumerate().skip(1) {
        if (size as f32) >= MIN_PIECE * n as f32 && next_id < 255 {
            ids[k] = next_id as u8;
            seed_head.push(0.0);
            next_id += 1;
        }
    }
    for i in 0..n {
        if piece[i] != 0 {
            labels[i] = ids[piece[i] as usize];
        }
    }
    // Each person's measures.
    let mut people = vec![];
    for lab in 1..seed_head.len() as u8 {
        let (mut cnt, mut sx, mut sy, mut sal) = (0usize, 0f64, 0f64, 0f64);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for (i, _) in labels.iter().enumerate().filter(|(_, v)| **v == lab) {
            let (x, y) = (i % w, i / w);
            cnt += 1;
            sx += x as f64;
            sy += y as f64;
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            sal += saliency.map_or(0.0, |s| s.get_pixel(x as u32, y as u32)[0] as f64 / 255.0);
        }
        if (cnt as f32) < MIN_PIECE * n as f32 {
            for v in labels.iter_mut().filter(|v| **v == lab) {
                *v = 0;
            }
            continue;
        }
        let (mx, my) = (sx / cnt as f64, sy / cnt as f64);
        // A point on them: their pixel nearest their centre of mass.
        let mut at = (0usize, f64::MAX);
        for (i, _) in labels.iter().enumerate().filter(|(_, v)| **v == lab) {
            let d = ((i % w) as f64 - mx).powi(2) + ((i / w) as f64 - my).powi(2);
            if d < at.1 {
                at = (i, d);
            }
        }
        let head = seed_head[lab as usize];
        // A piece no body was found on is the crowd's: a dim figure behind, or someone the
        // picture cuts off; nothing says it is near.
        let near = head;
        people.push(Found {
            label: lab,
            at: [((at.0 % w) as f32 + 0.5) / w as f32, ((at.0 / w) as f32 + 0.5) / h as f32],
            bbox: [x0 as f32 / w as f32, y0 as f32 / h as f32, (x1 - x0) as f32 / w as f32, (y1 - y0) as f32 / h as f32],
            area: cnt as f32 / n as f32,
            saliency: (sal / cnt as f64) as f32,
            head,
            near,
            score: 0.0,
        });
    }
    let max_near = people.iter().map(|p| p.near).fold(0f32, f32::max).max(1e-6);
    let max_area = people.iter().map(|p| p.area).fold(0f32, f32::max).max(1e-9);
    for p in &mut people {
        p.score = (0.25 + p.saliency) * (p.near / max_near).powi(2) * (p.area / max_area).sqrt();
    }
    people.sort_by(|a, b| b.score.total_cmp(&a.score));
    let saliency = saliency.map(|g| g.as_raw().clone()).filter(|v| v.len() == n).unwrap_or_default();
    Layout { w: w as u32, h: h as u32, labels, saliency, people }
}

/// An edit's frame for deciding roles: what of the upright photo its output shows (its quarter
/// turns, straighten and crop), its subject ellipses and the heads found on its render, both in the
/// upright photo.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub quarter: u8,
    pub geometry: super::Geometry,
    pub aspect: f32,
    pub ellipses: Vec<super::grade::Ellipse>,
    pub heads: Vec<[f32; 4]>,
}

impl Frame {
    /// The frame of `edit` on a photo of upright `aspect`; `heads` boxes in the upright photo.
    pub fn of(edit: &super::Edit, aspect: f32, heads: Vec<[f32; 4]>) -> Frame {
        let g = edit.geometry_of();
        let ellipses = edit
            .mask
            .as_ref()
            .map(|m| m.ellipses.iter().map(|e| super::keepout::to_source(e, edit.quarter, &g, aspect)).collect())
            .unwrap_or_default();
        Frame { quarter: edit.quarter, geometry: g, aspect, ellipses, heads }
    }

    /// Whether the output shows a point of the upright photo (fractions).
    pub fn shows(&self, u: f32, v: f32) -> bool {
        if self.aspect <= 0.0 {
            return true;
        }
        let e = super::grade::Ellipse { cx: u, cy: v, rx: 0.01, ry: 0.01, feather: 0.0, angle: 0.0 };
        let o = super::keepout::to_output(&e, self.quarter, &self.geometry, self.aspect);
        (0.0..=1.0).contains(&o.cx) && (0.0..=1.0).contains(&o.cy)
    }
}

impl Layout {
    fn saliency_at(&self, i: usize) -> f32 {
        self.saliency.get(i).map_or(0.0, |&v| v as f32 / 255.0)
    }

    /// The person under a point (fractions of the upright photo), looking a little round it.
    pub fn at(&self, u: f32, v: f32) -> Option<&Found> {
        let (w, h) = (self.w as usize, self.h as usize);
        let (x, y) = ((u * w as f32) as i64, (v * h as f32) as i64);
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            return None;
        }
        let near = nearest(&self.labels, w, h, ((REACH * w.max(h) as f32) as usize).max(1));
        let lab = near[y as usize * w + x as usize];
        self.people.iter().find(|p| p.label == lab)
    }

    /// How much of `a`'s outline lies within [`TOUCH`] of `b`, as a share of the long edge.
    fn joined(&self, a: u8, b: u8) -> f32 {
        let (w, h) = (self.w as usize, self.h as usize);
        let r = ((TOUCH * w.max(h) as f32).round() as usize).max(1);
        let only_b: Vec<u8> = self.labels.iter().map(|&v| if v == b { 1 } else { 0 }).collect();
        let near_b = nearest(&only_b, w, h, r);
        let (mut edge, mut close) = (0usize, 0usize);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if self.labels[i] != a {
                    continue;
                }
                let border = [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)]
                    .iter()
                    .any(|&(ok, j)| !ok || self.labels[j] != a);
                if border {
                    edge += 1;
                    if near_b[i] != 0 {
                        close += 1;
                    }
                }
            }
        }
        let _ = edge;
        close as f32 / w.max(h) as f32
    }

    /// Each person's role (see the module), best first.
    /// Each person's role in an edit's frame (see the module), best first.
    pub fn roles(&self, frame: &Frame) -> Vec<Decided> {
        let (w, h) = (self.w as usize, self.h as usize);
        let m = super::grade::Mask { ellipses: frame.ellipses.clone(), ev: 1.0, ..Default::default() };
        // Per label: pixels in the edit's output, inside its subject ellipses, saliency there.
        let mut acc: HashMap<u8, (usize, usize, f64)> = HashMap::new();
        for (i, &l) in self.labels.iter().enumerate() {
            if l == 0 {
                continue;
            }
            let (u, v) = (((i % w) as f32 + 0.5) / w as f32, ((i / w) as f32 + 0.5) / h as f32);
            if !frame.shows(u, v) {
                continue;
            }
            let e = acc.entry(l).or_default();
            e.0 += 1;
            if !frame.ellipses.is_empty() && m.weight(u * w as f32, v * h as f32, w as f32, h as f32) < 0.5 {
                e.1 += 1;
            }
            e.2 += self.saliency_at(i) as f64;
        }
        let near_reach = ((REACH * w.max(h) as f32).round() as usize).max(1);
        let reached = nearest(&self.labels, w, h, near_reach);
        let mut seen: Vec<(Found, f32)> = vec![];
        for p in &self.people {
            let Some(&(n, inside, sal)) = acc.get(&p.label) else { continue };
            if (n as f32) < MIN_PIECE * (w * h) as f32 {
                continue;
            }
            // A head found on the edit's render that lands on them (DSC00975: no body in the
            // camera's picture, her face found on the developed one).
            let extra = frame
                .heads
                .iter()
                .filter(|b| {
                    let (cx, cy) = (((b[0] + b[2] / 2.0) * w as f32) as usize, ((b[1] + b[3] / 2.0) * h as f32) as usize);
                    cx < w && cy < h && reached[cy * w + cx] == p.label
                })
                // The box's smaller side: a pose's head box is drawn taller than the face.
                .map(|b| (b[2] * w as f32).min(b[3] * h as f32) / w.max(h) as f32)
                .fold(0f32, f32::max);
            // Their own head when the camera's picture showed one (the render's pose heads run
            // large), else the render's.
            let head = if p.head > 0.0 { p.head } else { extra };
            let f = Found { area: n as f32 / (w * h) as f32, saliency: (sal / n as f64) as f32, head, near: head, ..p.clone() };
            seen.push((f, inside as f32 / n as f32));
        }
        let max_near = seen.iter().map(|p| p.0.near).fold(0f32, f32::max).max(1e-6);
        let max_area = seen.iter().map(|p| p.0.area).fold(0f32, f32::max).max(1e-9);
        for (p, _) in &mut seen {
            p.score = (0.25 + p.saliency) * (p.near / max_near).powi(2) * (p.area / max_area).sqrt();
        }
        seen.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
        let Some(best) = seen.first().map(|p| p.0.score.max(1e-9)) else { return vec![] };
        let mut out: Vec<Decided> = vec![];
        let mut subjects: Vec<&Found> = vec![];
        for (p, within) in &seen {
            let s = p.score / best;
            if s >= KEEP || *within >= INSIDE {
                subjects.push(p);
                let why = if s >= KEEP && out.is_empty() {
                    "the best score: salient, near, large".to_string()
                } else if s >= KEEP {
                    format!("{s:.2} of the best score")
                } else {
                    format!("{:.0}% inside the subject ellipse", within * 100.0)
                };
                out.push(Decided { at: p.at, role: LiftRole::Subject, why, score: s });
            }
        }
        let mut partners = 0;
        for (p, _) in &seen {
            let s = p.score / best;
            if subjects.iter().any(|q| q.label == p.label) {
                continue;
            }
            let joined = subjects.iter().find_map(|q| {
                let scale = p.near.min(q.near) / p.near.max(q.near).max(1e-6);
                let j = self.joined(p.label, q.label).max(self.joined(q.label, p.label));
                (j >= JOINED * p.head.min(q.head) && scale >= SCALE).then_some((j, scale))
            });
            let (role, why) = match joined {
                Some((j, _)) if s >= PARTNER && partners < 2 => {
                    partners += 1;
                    (
                        LiftRole::Partner,
                        format!(
                            "joined to a subject (outlines together over {:.0}% of the long edge) at {s:.2} of the best score",
                            j * 100.0
                        ),
                    )
                }
                Some(_) if s >= PARTNER => (LiftRole::Crowd, "joined to a subject, but two partners already".to_string()),
                Some(_) => (LiftRole::Crowd, format!("joined to a subject but only {s:.2} of the best score")),
                None if s >= PARTNER => {
                    // The closest subject: how long their outlines run together, and the scale.
                    let (j, sc) = subjects
                        .iter()
                        .map(|q| {
                            (
                                self.joined(p.label, q.label).max(self.joined(q.label, p.label)),
                                p.near.min(q.near) / p.near.max(q.near).max(1e-6),
                            )
                        })
                        .fold((0f32, 0f32), |a, b| if b.0 > a.0 { b } else { a });
                    (
                        LiftRole::Crowd,
                        format!(
                            "{s:.2} of the best score, not joined to a subject (outlines together over {:.0}% of the long edge, {:.0}% of the needed; scale {sc:.2})",
                            j * 100.0,
                            100.0 * j / (JOINED * p.head.max(1e-6))
                        ),
                    )
                }
                None => (LiftRole::Crowd, format!("{s:.2} of the best score")),
            };
            let within = seen.iter().find(|q| q.0.label == p.label).map_or(0.0, |q| q.1);
            let why = if within > 0.05 { format!("{why}; {:.0}% inside the subject ellipse", within * 100.0) } else { why };
            out.push(Decided { at: p.at, role, why, score: s });
        }
        out
    }

    /// The labels lifted by `people` (each point's person, its role).
    pub fn lifted(&self, people: &[PersonRole]) -> Vec<u8> {
        let mut lift: HashMap<u8, bool> = HashMap::new();
        for p in people {
            if let Some(f) = self.at(p.at[0], p.at[1]) {
                // A later point wins (an override sent after the found roles).
                lift.insert(f.label, p.role.lifted());
            }
        }
        lift.into_iter().filter(|(_, l)| *l).map(|(k, _)| k).collect()
    }
}

/// The matte over the people `people` lift only (see the module): each matte pixel belongs to the
/// nearest person within [`REACH`]; those of a lifted person keep their value, the rest (the crowd,
/// and matte nobody is near) go, over a short soft edge. `people` empty: the matte as it is.
pub fn selected(matte: &Matte, layout: &Layout, people: &[PersonRole]) -> Matte {
    if people.is_empty() {
        return matte.clone();
    }
    let lifted = layout.lifted(people);
    let (w, h) = (matte.w as usize, matte.h as usize);
    let labels: Vec<u8> = if (layout.w, layout.h) == (matte.w, matte.h) {
        layout.labels.clone()
    } else {
        let g = GrayImage::from_raw(layout.w, layout.h, layout.labels.clone()).unwrap_or_default();
        image::imageops::resize(&g, matte.w, matte.h, image::imageops::FilterType::Nearest).into_raw()
    };
    let near = nearest(&labels, w, h, ((REACH * w.max(h) as f32).round() as usize).max(1));
    let keep: Vec<f32> = near.iter().map(|l| if *l != 0 && lifted.contains(l) { 1.0 } else { 0.0 }).collect();
    let g = image::ImageBuffer::<image::Luma<f32>, Vec<f32>>::from_raw(w as u32, h as u32, keep).unwrap_or_default();
    let soft = image::imageops::blur(&g, (0.004 * w.max(h) as f32).max(0.5)).into_raw();
    let data: Vec<u8> = matte.data.iter().zip(&soft).map(|(&m, &k)| (m as f32 * smoothstep(0.2, 0.8, k)).round() as u8).collect();
    // The falloff eases where the surroundings are lit only round the lifted people (no cut-out
    // look at their outline); elsewhere the room keeps the full falloff, as dark as the ellipses
    // alone made it (DSC01151, DSC01015: a lit room no longer dark).
    let near: Vec<f32> = data.iter().map(|&v| if v > 127 { 1.0 } else { 0.0 }).collect();
    let g = image::ImageBuffer::<image::Luma<f32>, Vec<f32>>::from_raw(w as u32, h as u32, near).unwrap_or_default();
    let around = image::imageops::blur(&g, (EASE_AROUND * w.max(h) as f32).max(0.5)).into_raw();
    let dark = matte
        .dark
        .iter()
        .zip(&around)
        .map(|(&d, &a)| {
            let k = smoothstep(0.02, 0.3, a);
            (255.0 - (255.0 - d as f32) * k).round() as u8
        })
        .collect();
    Matte { w: matte.w, h: matte.h, data, dark }
}

// ---------- per photo, cached ----------

fn cache_dir() -> PathBuf {
    std::env::var_os("SIFTSHOT_PEOPLE_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("siftshot").join("people"))
        .join(format!("v{VERSION}"))
}

fn key(file: &Path) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some(blake3::hash(format!("{}|{}|{t}|{}", file.display(), m.len(), super::matte::EDGE).as_bytes()).to_hex().to_string())
}

static MEMORY: Mutex<Option<HashMap<String, Option<Arc<Layout>>>>> = Mutex::new(None);

#[derive(Serialize, Deserialize)]
struct Stored {
    w: u32,
    h: u32,
    people: Vec<Found>,
}

/// A photo's people (its shot's key file), found once and cached; None where Vision doesn't run or
/// finds no one. `SIFTSHOT_TEST_MATTE` (tests): none, so a `people` edit lifts its whole matte.
pub fn for_photo(file: &Path) -> Option<Arc<Layout>> {
    if std::env::var_os("SIFTSHOT_TEST_MATTE").is_some() {
        return None;
    }
    let file = super::edit_key(file);
    let k = key(&file)?;
    {
        let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = mem.get_or_insert_with(HashMap::new).get(&k) {
            return m.clone();
        }
    }
    let (png, json) = (cache_dir().join(format!("{k}.png")), cache_dir().join(format!("{k}.json")));
    let cached = (|| {
        let s: Stored = serde_json::from_slice(&std::fs::read(&json).ok()?).ok()?;
        if s.people.is_empty() {
            return Some(None);
        }
        let g = image::open(&png).ok()?.to_rgb8();
        ((g.width(), g.height()) == (s.w, s.h)).then(|| {
            let labels = g.pixels().map(|p| p[0]).collect();
            let saliency = g.pixels().map(|p| p[1]).collect();
            Some(Arc::new(Layout { w: s.w, h: s.h, labels, saliency, people: s.people }))
        })
    })();
    let made = match cached {
        Some(m) => m,
        None => {
            let m = compute(&file)?;
            let _ = std::fs::create_dir_all(cache_dir());
            let stored = Stored {
                w: m.as_ref().map_or(0, |l| l.w),
                h: m.as_ref().map_or(0, |l| l.h),
                people: m.as_ref().map(|l| l.people.clone()).unwrap_or_default(),
            };
            // Red the labels, green the saliency.
            if let Some(l) = &m
                && let Some(g) = image::RgbImage::from_raw(
                    l.w,
                    l.h,
                    l.labels.iter().enumerate().flat_map(|(i, &v)| [v, l.saliency.get(i).copied().unwrap_or(0), 0]).collect(),
                )
            {
                let _ = g.save(&png);
            }
            if let Ok(b) = serde_json::to_vec(&stored) {
                let _ = std::fs::write(&json, b);
            }
            m.map(Arc::new)
        }
    };
    let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
    let mem = mem.get_or_insert_with(HashMap::new);
    if mem.len() > 64 {
        mem.clear();
    }
    mem.insert(k, made.clone());
    made
}

/// The bodies in what Vision saw (px of `img`) as fractions: each pose with the head fused on it,
/// and the heads no pose is on (a face, or the top of an upper body Vision is sure of).
pub fn bodies_of(seen: &crate::faces::heads::Seen, img: &image::RgbImage) -> Vec<Body> {
    let (w, h) = (seen.w.max(1) as f32, seen.h.max(1) as f32);
    let heads: Vec<[f32; 4]> = crate::faces::heads::fuse(seen, img)
        .iter()
        .filter(|hd| hd.score >= 0.3 && (hd.by != crate::faces::heads::By::Body || hd.score >= 0.5))
        .map(|hd| [hd.x, hd.y, hd.w, hd.h])
        .collect();
    let mut taken = vec![false; heads.len()];
    let mut out = vec![];
    for p in &seen.poses {
        let joints: Vec<(String, [f32; 2], f32)> =
            p.joints.iter().filter(|j| j.score >= 0.1).map(|j| (j.name.clone(), [j.at[0] / w, j.at[1] / h], j.score)).collect();
        let face: Vec<[f32; 2]> = joints
            .iter()
            .filter(|(n, _, _)| ["nose", "left_eye", "right_eye", "left_ear", "right_ear"].contains(&n.as_str()))
            .map(|(_, p, _)| *p)
            .collect();
        let head = heads.iter().enumerate().find(|(k, b)| {
            !taken[*k]
                && face.iter().any(|f| {
                    f[0] >= b[0] - b[2] * 0.3 && f[0] <= b[0] + b[2] * 1.3 && f[1] >= b[1] - b[3] * 0.3 && f[1] <= b[1] + b[3] * 1.3
                })
        });
        let head = head.map(|(k, b)| {
            taken[k] = true;
            *b
        });
        out.push(Body { head, joints });
    }
    for (k, b) in heads.iter().enumerate() {
        if !taken[k] {
            out.push(Body { head: Some(*b), joints: vec![] });
        }
    }
    out
}

/// Vision's layers of the photo's camera picture, lifted, as the matte sees it. Some(None): looked,
/// no one; None: can't look.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn compute(file: &Path) -> Option<Option<Layout>> {
    #[cfg(target_os = "macos")]
    {
        if matches!(std::env::var("SIFTSHOT_FACES").as_deref(), Ok("onnx") | Ok("off")) || !crate::faces::vision::available() {
            return None;
        }
        let aspect = super::subjects::aspect_of(file)?;
        let d = super::decode_base(file, 1024, super::Base::Camera)?;
        let img = super::autoface::lift(&crate::preview::orient(d.image, d.orientation));
        let seg = crate::faces::vision::person_matte(&img).ok()?;
        let Some(seg) = seg.filter(|g| g.pixels().any(|p| p[0] > 127)) else { return Some(None) };
        let saliency = crate::faces::vision::saliency(&img).ok().flatten();
        // Four turns, as the keep-outs look (a tilted dancer is upright in one of them).
        let seen = crate::faces::heads::look(&img, None)?;
        let (w, h) = dims(aspect);
        let seg = image::imageops::resize(&seg, w, h, image::imageops::FilterType::Triangle);
        let sal = saliency.as_ref().map(|g| image::imageops::resize(g, w, h, image::imageops::FilterType::Triangle));
        let bodies = bodies_of(&seen, &img);
        let l = layout(&seg, sal.as_ref(), &bodies);
        Some((!l.people.is_empty()).then_some(l))
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// The roles in a photo for an edit (see the module): its people judged in the edit's frame, with
/// the heads `autoface` finds on the edit's render. None where the people can't be told apart (no
/// Vision, no one found).
pub fn roles_for(file: &Path, edit: &super::Edit, engine: Option<&crate::faces::Engine>) -> Option<Vec<Decided>> {
    let layout = for_photo(file)?;
    let aspect = super::subjects::aspect_of(file)?;
    let (uw, uh) = if aspect >= 1.0 { (1.0, 1.0 / aspect) } else { (aspect, 1.0) };
    let heads: Vec<[f32; 4]> = super::autoface::detect(file, edit, &[], engine)
        .map(|d| {
            let (ow, oh) = (d.seen.w.max(1) as f32, d.seen.h.max(1) as f32);
            d.heads
                .iter()
                .filter(|h| h.kept)
                .map(|h| {
                    // The face's size (the box's smaller side) as a share of the output's long edge,
                    // mapped with the centre into the upright photo; a square box there.
                    let size = (h.w * ow).min(h.h * oh) / ow.max(oh);
                    let e = super::grade::Ellipse {
                        cx: h.x + h.w / 2.0,
                        cy: h.y + h.h / 2.0,
                        rx: size / 2.0,
                        ry: size / 2.0,
                        feather: 0.0,
                        angle: 0.0,
                    };
                    let k = super::keepout::to_source(&e, edit.quarter, &edit.geometry_of(), aspect);
                    let (bw, bh) = (k.rx * 2.0 / uw, k.ry * 2.0 / uh);
                    [k.cx - bw / 2.0, k.cy - bh / 2.0, bw, bh]
                })
                .collect()
        })
        .unwrap_or_default();
    Some(layout.roles(&Frame::of(edit, aspect, heads)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joint(n: &str, x: f32, y: f32) -> (String, [f32; 2], f32) {
        (n.to_string(), [x, y], 0.8)
    }

    /// A body from the back, as Vision sees one: ears, neck, shoulders, hips (fractions).
    fn body(cx: f32, top: f32, s: f32) -> Body {
        Body {
            head: Some([cx - s * 0.35, top, s * 0.7, s * 0.8]),
            joints: vec![
                joint("left_ear", cx - s * 0.3, top + s * 0.4),
                joint("right_ear", cx + s * 0.3, top + s * 0.4),
                joint("neck", cx, top + s),
                joint("left_shoulder", cx - s * 0.8, top + s * 1.1),
                joint("right_shoulder", cx + s * 0.8, top + s * 1.1),
                joint("left_hip", cx - s * 0.6, top + s * 3.0),
                joint("right_hip", cx + s * 0.6, top + s * 3.0),
            ],
        }
    }

    /// The segmentation of people: discs for heads, boxes for bodies (px of a 400×300 picture).
    fn segment(shapes: &[(f32, f32, f32, f32)]) -> GrayImage {
        GrayImage::from_fn(400, 300, |x, y| {
            let (u, v) = (x as f32 / 400.0, y as f32 / 300.0);
            image::Luma([if shapes.iter().any(|s| u >= s.0 && u < s.0 + s.2 && v >= s.1 && v < s.1 + s.3) { 255 } else { 0 }])
        })
    }

    /// DSC01001: the woman the frame is about, and a man beside her whom the segmentation joins to
    /// her (one piece) but no body, face or pose was found on: he is not lifted. Her own body,
    /// shoulders to the frame's foot, is.
    #[test]
    fn a_man_joined_to_her_in_the_segmentation_but_with_no_body_is_crowd() {
        // Her: head and body from x 0.35 to 0.65; him: x 0.02 to 0.2, touching her on the left.
        let seg = segment(&[(0.42, 0.1, 0.16, 0.2), (0.33, 0.28, 0.34, 0.72), (0.02, 0.25, 0.32, 0.75)]);
        let sal = GrayImage::from_fn(400, 300, |x, _| image::Luma([if x > 120 && x < 280 { 200 } else { 10 }]));
        let l = layout(&seg, Some(&sal), &[body(0.5, 0.1, 0.1)]);
        let roles = l.roles(&Frame { ellipses: vec![], ..Default::default() });
        let at = |u: f32, v: f32| {
            l.at(u, v).map(|p| p.label).and_then(|lab| roles.iter().find(|d| l.at(d.at[0], d.at[1]).map(|p| p.label) == Some(lab)))
        };
        assert_eq!(at(0.5, 0.6).map(|d| d.role), Some(LiftRole::Subject), "{roles:#?}");
        assert_eq!(at(0.5, 0.95).map(|d| d.role), Some(LiftRole::Subject), "her legs, carried down: {roles:#?}");
        assert_eq!(at(0.08, 0.6).map(|d| d.role), Some(LiftRole::Crowd), "the man beside her: {roles:#?}");
        // Lifted: her, not him.
        let people: Vec<PersonRole> = roles.iter().map(|d| PersonRole { at: d.at, role: d.role }).collect();
        let matte = Matte { w: 400, h: 300, data: seg.as_raw().clone(), dark: vec![0; 400 * 300] };
        let sel = selected(&matte, &l, &people);
        assert!(sel.at(0.5, 0.6) > 0.95 && sel.at(0.08, 0.6) < 0.05, "{} {}", sel.at(0.5, 0.6), sel.at(0.08, 0.6));
        // Away from her the falloff is full (no easing over a lit room), at her outline eased.
        assert!(sel.dark(0.9, 0.2) > 0.99 && sel.dark(0.5, 0.6) < 0.05, "{} {}", sel.dark(0.9, 0.2), sel.dark(0.5, 0.6));
        // No roles: everyone, as before.
        assert_eq!(selected(&matte, &l, &[]), matte);
    }

    /// A couple in an embrace at the same scale: the less striking one is a partner, lifted; a
    /// smaller figure behind, not touching, is crowd.
    #[test]
    fn an_embrace_is_a_partner_and_the_crowd_behind_is_not() {
        let seg = segment(&[(0.2, 0.1, 0.2, 0.9), (0.4, 0.12, 0.2, 0.88), (0.8, 0.1, 0.06, 0.3)]);
        let sal = GrayImage::from_fn(400, 300, |x, _| image::Luma([if x < 160 { 220 } else { 40 }]));
        let behind = Body { head: Some([0.81, 0.1, 0.04, 0.05]), joints: vec![] };
        let l = layout(&seg, Some(&sal), &[body(0.3, 0.1, 0.07), body(0.5, 0.12, 0.065), behind]);
        let roles = l.roles(&Frame::default());
        let role_at = |u: f32| {
            let lab = l.at(u, 0.6).map(|p| p.label);
            roles.iter().find(|d| l.at(d.at[0], d.at[1]).map(|p| p.label) == lab).map(|d| d.role)
        };
        assert_eq!(role_at(0.3), Some(LiftRole::Subject), "{roles:#?}");
        assert!(matches!(role_at(0.5), Some(LiftRole::Partner) | Some(LiftRole::Subject)), "{roles:#?}");
        let lab = l.at(0.83, 0.2).map(|p| p.label);
        assert_eq!(
            roles.iter().find(|d| l.at(d.at[0], d.at[1]).map(|p| p.label) == lab).map(|d| d.role),
            Some(LiftRole::Crowd),
            "{roles:#?}"
        );
    }

    /// Someone mostly inside the edit's subject ellipse is a subject whatever their score.
    #[test]
    fn the_subject_ellipse_names_a_subject() {
        let seg = segment(&[(0.1, 0.1, 0.2, 0.9), (0.7, 0.4, 0.1, 0.6)]);
        let l = layout(&seg, None, &[body(0.2, 0.1, 0.08)]);
        let e = crate::develop::grade::Ellipse { cx: 0.75, cy: 0.7, rx: 0.12, ry: 0.25, feather: 0.2, angle: 0.0 };
        let roles = l.roles(&Frame { ellipses: vec![e], ..Default::default() });
        let lab = l.at(0.75, 0.7).map(|p| p.label);
        let d = roles.iter().find(|d| l.at(d.at[0], d.at[1]).map(|p| p.label) == lab).unwrap();
        assert_eq!(d.role, LiftRole::Subject, "{roles:#?}");
        assert!(d.why.contains("ellipse"), "{}", d.why);
    }
}
