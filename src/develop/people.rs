//! Who the photo is about (stream AUTOFIX, ADR 0026): the subject, their partner, the crowd. A mask in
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
//!   [`JOINED`] head sizes, or whose hand is in a subject's (or a subject's hand on them), at a
//!   similar scale ([`SCALE`]): an embrace, a dance hold, hands joined (stream CROWDBLUR: DSC01001);
//!   joined so to a partner counts too (one person found as two bodies); at most two; everyone else
//!   is **crowd**;
//! - the lift ([`selected`], stream MATTEEDGE, ADR 0027) keeps the matte over the subjects and
//!   partners, whole: where claims meet, the photo's edges decide (the crowd starts only past one),
//!   limbs and holes are taken in, and each body's brightness is kept for the lift that adapts
//!   (`matte::tame`); the falloff eases where lit only round them ([`EASE_AROUND`]): the room and
//!   the crowd stay as dark as the ellipses alone made them.
//!
//! Kept per photo in `<cache>/shotseer/people` (labels and saliency as a PNG, the people as JSON),
//! from the camera's picture lifted where dark, upright, like the matte. An edit carries its roles
//! as points in the upright photo (`Mask::people`, [`PersonRole`]), so the choice survives turns and
//! crops and an agent can override it; an edit with none lifts everyone (as before, so no saved edit
//! changes until its roles are set).

use super::matte::Matte;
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
/// Limbs the lift grows along count from this confidence (stream MATTEEDGE: a motion-blurred arm
/// under a slow shutter and flash is what Vision's segmentation drops and its pose is least sure
/// of, DSC01033).
pub const LIMB_GROW: f32 = 0.15;
/// The bump when how people are found or scored changes (cache key). 2: limbs kept. 3: hands kept.
/// 4: the segmentation from `masks` (ADR 0033).
const VERSION: u32 = 4;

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
    /// Their arms and thighs as found by the pose: (from, to) in fractions of the upright photo and a
    /// radius as a share of its long edge (the lift grows along them where the photo shows a limb).
    #[serde(default)]
    pub limbs: Vec<([f32; 2], [f32; 2], f32)>,
    /// Their hands as the pose found them (the wrist carried on past it a little), fractions of the
    /// upright photo: hand in hand with a subject is a partner (DSC01001).
    #[serde(default)]
    pub hands: Vec<[f32; 2]>,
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
    /// Arms (to the hand) and thighs, px, with a radius, from joints at [`LIMB_GROW`].
    limbs: Vec<([f32; 2], [f32; 2], f32)>,
    /// Hands, px, from joints at [`LIMB_GROW`].
    hands: Vec<[f32; 2]>,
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
    // Limbs for the lift: generous (a blurred arm is wider than a sharp one), the forearm carried on
    // to the hand.
    let grow = |n: &str| b.joints.iter().find(|(k, _, c)| k == n && *c >= LIMB_GROW).map(|(_, p, _)| [p[0] * w, p[1] * h]);
    let mut limbs = vec![];
    let mut hands = vec![];
    for side in ["left", "right"] {
        let (s, e, wr) = (grow(&format!("{side}_shoulder")), grow(&format!("{side}_elbow")), grow(&format!("{side}_wrist")));
        if let (Some(s), Some(e)) = (s, e) {
            limbs.push((s, e, width * 0.3));
        }
        if let (Some(e), Some(wr)) = (e, wr) {
            let hand = [wr[0] + (wr[0] - e[0]) * 0.25, wr[1] + (wr[1] - e[1]) * 0.25];
            limbs.push((e, hand, width * 0.25));
            hands.push(hand);
        } else if let Some(wr) = wr {
            hands.push(wr);
        }
        if let (Some(hp), Some(k)) = (grow(&format!("{side}_hip")), grow(&format!("{side}_knee"))) {
            limbs.push((hp, k, width * 0.35));
        }
    }
    Some(Claim { segs, quad, head_box, legs_from, legs_x, head: size / w.max(h), reach: width * 0.5, limbs, hands })
}

/// Where the bodies reach, for bounding a person cut-out (`masks::combine`): each body's skeleton
/// shapes and its limbs carried on to the hands, and its head, as capsules in fractions of a
/// `w`×`h` picture (radius a share of the long edge).
pub fn reach(bodies: &[Body], w: f32, h: f32) -> Vec<crate::masks::combine::Capsule> {
    let l = w.max(h).max(1.0);
    let frac = |(a, b, r): &([f32; 2], [f32; 2], f32)| ([a[0] / w, a[1] / h], [b[0] / w, b[1] / h], r / l);
    let mut out = vec![];
    for c in bodies.iter().filter_map(|b| claim(b, w, h)) {
        out.extend(c.segs.iter().chain(&c.limbs).map(frac));
        out.extend(c.hands.iter().map(|p| frac(&(*p, *p, c.reach * 0.4))));
        if let Some(b) = c.head_box {
            let (cx, r) = (b[0] + b[2] / 2.0, b[2].max(b[3]) * 0.6);
            out.push(frac(&([cx, b[1] + b[3] * 0.3], [cx, b[1] + b[3] * 0.7], r)));
        }
    }
    out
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
        let l = w.max(h) as f32;
        let claimed = claims.get(lab as usize - 1).filter(|_| (lab as usize) <= claims.len());
        let limbs = claimed
            .map(|c| {
                c.limbs.iter().map(|(a, b, r)| ([a[0] / w as f32, a[1] / h as f32], [b[0] / w as f32, b[1] / h as f32], r / l)).collect()
            })
            .unwrap_or_default();
        let hands = claimed.map(|c| c.hands.iter().map(|p| [p[0] / w as f32, p[1] / h as f32]).collect()).unwrap_or_default();
        people.push(Found {
            label: lab,
            at: [((at.0 % w) as f32 + 0.5) / w as f32, ((at.0 / w) as f32 + 0.5) / h as f32],
            bbox: [x0 as f32 / w as f32, y0 as f32 / h as f32, (x1 - x0) as f32 / w as f32, (y1 - y0) as f32 / h as f32],
            area: cnt as f32 / n as f32,
            saliency: (sal / cnt as f64) as f32,
            head,
            near,
            score: 0.0,
            limbs,
            hands,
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

    /// Whether one of `a`'s hands lands on `b`: within [`TOUCH`] and half the smaller head of a pixel
    /// of theirs (hands joined, a hand on an arm or a back).
    fn hand_on(&self, a: &Found, b: &Found) -> bool {
        if a.hands.is_empty() {
            return false;
        }
        let (w, h) = (self.w as usize, self.h as usize);
        let l = w.max(h) as f32;
        let reach = ((TOUCH + 0.5 * a.head.min(b.head)) * l).round().max(1.0) as usize;
        let only_b: Vec<u8> = self.labels.iter().map(|&v| if v == b.label { 1 } else { 0 }).collect();
        let near_b = nearest(&only_b, w, h, reach);
        a.hands.iter().any(|p| {
            let (x, y) = ((p[0] * w as f32) as i64, (p[1] * h as f32) as i64);
            x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && near_b[y as usize * w + x as usize] != 0
        })
    }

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
        // Joined: outlines together for a while (an embrace, a dance hold), or hand in hand (a hand
        // of one on the other: DSC01001's man holding her outstretched hand), at a similar scale.
        let joined = |p: &Found, q: &Found| {
            let scale = p.near.min(q.near) / p.near.max(q.near).max(1e-6);
            let j = self.joined(p.label, q.label).max(self.joined(q.label, p.label));
            let along = j >= JOINED * p.head.min(q.head);
            let hand = !along && (self.hand_on(q, p) || self.hand_on(p, q));
            ((along || hand) && scale >= SCALE).then_some((j, hand))
        };
        // Partners: joined to a subject, or to a partner (one person found as two bodies, the
        // second a head alone: DSC01001's man), at most two, the best first.
        let mut partners: Vec<(u8, String)> = vec![];
        loop {
            let found = seen.iter().find_map(|(p, _)| {
                let s = p.score / best;
                if s < PARTNER
                    || partners.len() >= 2
                    || subjects.iter().any(|q| q.label == p.label)
                    || partners.iter().any(|q| q.0 == p.label)
                {
                    return None;
                }
                let to_subject = subjects.iter().find_map(|q| joined(p, q)).map(|x| (x, "a subject"));
                let to_partner = || {
                    seen.iter()
                        .filter(|q| partners.iter().any(|r| r.0 == q.0.label))
                        .find_map(|q| joined(p, &q.0))
                        .map(|x| (x, "a partner"))
                };
                let ((j, hand), whom) = to_subject.or_else(to_partner)?;
                let how =
                    if hand { "hand in hand".to_string() } else { format!("outlines together over {:.0}% of the long edge", j * 100.0) };
                Some((p.label, format!("joined to {whom} ({how}) at {s:.2} of the best score")))
            });
            match found {
                Some(x) => partners.push(x),
                None => break,
            }
        }
        for (p, _) in &seen {
            let s = p.score / best;
            if subjects.iter().any(|q| q.label == p.label) {
                continue;
            }
            let (role, why) = match (partners.iter().find(|q| q.0 == p.label), subjects.iter().find_map(|q| joined(p, q))) {
                (Some((_, why)), _) => (LiftRole::Partner, why.clone()),
                (None, Some(_)) if s >= PARTNER => (LiftRole::Crowd, "joined to a subject, but two partners already".to_string()),
                (None, Some(_)) => (LiftRole::Crowd, format!("joined to a subject but only {s:.2} of the best score")),
                (None, None) if s >= PARTNER => {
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
                (None, None) => (LiftRole::Crowd, format!("{s:.2} of the best score")),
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

/// How far either side of where two people's claims meet the photo decides who a pixel is (a share
/// of the long edge): the claims are shapes round skeletons, not outlines, so their line is a guess.
pub const CONTESTED: f32 = 0.03;
/// What crossing an edge of the photo costs, per unit of colour difference (0…1 sRGB, Euclidean),
/// in px of travel: a clear edge (0.3) costs about as much as 4% of the long edge of the same
/// surface at 512 px.
pub const EDGE_COST: f32 = 70.0;
/// Colour differences below this between neighbours are the surface's own (noise, shading).
pub const EDGE_NOISE: f32 = 0.02;
/// Crowd is only where the photo has an edge between it and the lifted people: a pixel the lifted
/// reach by a path whose every step changes colour by less than this (0…1 sRGB of the picture
/// lifted where dark, softened by a pixel) is theirs: the same garment or skin continuing, folds
/// and shading and all (DSC01123's skirt).
pub const EDGE_FREE: f32 = 0.08;
/// The crowd also starts past a change of hue, however gradual (stream CROWDBLUR): a crowd pixel
/// the lifted reach only across this much change of chromaticity in all ([`hue_travel`]: a
/// motion-blurred arm smeared over the next person's white shirt, DSC01001) seeds the crowd, in
/// pieces of at least [`HUE_PIECE`] of the frame (someone, not a fleck of light at an outline).
/// Shading changes brightness, not hue, so the same garment in its own shadow stays with the
/// lifted (DSC01123's white skirt). Where no edge stands between, what the lifted reach with less
/// than half this change is theirs whoever is nearer, fading out by this much (her own arm,
/// blurred over the haze, drifts 0.03–0.05; the shirt 0.08–0.17).
pub const HUE_FAR: f32 = 0.08;
/// Crowd seeds past a change of hue come in pieces at least this share of the frame.
pub const HUE_PIECE: f32 = 0.002;
/// Steps of chromaticity below this between neighbours are noise.
pub const HUE_NOISE: f32 = 0.002;
/// Generous to the lifted: a pixel is theirs unless the crowd is this many times nearer (in the
/// edge-aware distance).
pub const GENEROUS: f32 = 1.5;
/// Holes in a lifted person's matte are filled up to this share of the frame always, and up to
/// [`HOLE_MAX`] when the photo inside is as bright as the person round it (a sleeve, a forearm:
/// DSC01053) or Vision's segmentation calls it person (hair over a lit backdrop, which the tight
/// matte leaves out: DSC01123); a darker hole that big outside the segmentation is the room seen
/// between an arm and the body.
pub const HOLE_SMALL: f32 = 0.004;
pub const HOLE_MAX: f32 = 0.03;
/// Gaps in the lifted people narrower than this (a share of the long edge) are closed.
pub const CLOSE: f32 = 0.01;
/// How far round the lifted people their brightness is carried (Gaussian, a share of the long
/// edge): over the subject ellipses' inside, so the lift is tamed there as on them.
pub const BRIGHT_AROUND: f32 = 0.1;
/// How widely each lifted person's brightness is blended into the next's (the scale of the weights
/// `exp(−distance / this)` in the edge-aware distance, a share of the long edge): the lift adapts
/// per person, changing at an edge between them and gently over one surface.
pub const BRIGHT_BLEND: f32 = 0.03;

/// A float min-heap entry for [`geodesic`].
#[derive(PartialEq)]
struct Node(f32, usize);
impl Eq for Node {}
impl PartialOrd for Node {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Node {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// Edge-aware distance from `seeds` over `dom` (8-neighbours): each step costs its length plus
/// [`EDGE_COST`] × the colour difference above [`EDGE_NOISE`]. Returns, per pixel, the distance, the
/// edge part of it along the path taken, and the seed's label (`seed_label`, 0 unreached).
fn geodesic(dom: &[bool], guide: &[[f32; 3]], w: usize, h: usize, seeds: &[(usize, u8)]) -> (Vec<f32>, Vec<f32>, Vec<u8>) {
    let n = w * h;
    let (mut d, mut e, mut lab) = (vec![f32::INFINITY; n], vec![f32::INFINITY; n], vec![0u8; n]);
    let mut heap = std::collections::BinaryHeap::new();
    for &(i, l) in seeds {
        d[i] = 0.0;
        e[i] = 0.0;
        lab[i] = l;
        heap.push(Node(0.0, i));
    }
    let diff = |a: &[f32; 3], b: &[f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    while let Some(Node(di, i)) = heap.pop() {
        if di > d[i] {
            continue;
        }
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        for (dx, dy, len) in
            [(-1, 0, 1.0), (1, 0, 1.0), (0, -1, 1.0), (0, 1, 1.0), (-1, -1, 1.414), (1, -1, 1.414), (-1, 1, 1.414), (1, 1, 1.414)]
        {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                continue;
            }
            let j = ny as usize * w + nx as usize;
            if !dom[j] {
                continue;
            }
            let edge = EDGE_COST * (diff(&guide[i], &guide[j]) - EDGE_NOISE).max(0.0);
            let nd = di + len + edge;
            if nd < d[j] {
                d[j] = nd;
                e[j] = e[i] + edge;
                lab[j] = lab[i];
                heap.push(Node(nd, j));
            }
        }
    }
    (d, e, lab)
}

/// The bottleneck from `seeds` over `dom`: per pixel, the least over paths from a seed of the
/// largest colour step along the path (how strong an edge must be crossed to get there).
fn bottleneck(dom: &[bool], guide: &[[f32; 3]], w: usize, h: usize, seeds: &[(usize, u8)]) -> Vec<f32> {
    let mut b = vec![f32::INFINITY; w * h];
    let mut heap = std::collections::BinaryHeap::new();
    for &(i, _) in seeds {
        b[i] = 0.0;
        heap.push(Node(0.0, i));
    }
    let diff = |a: &[f32; 3], c: &[f32; 3]| ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2) + (a[2] - c[2]).powi(2)).sqrt();
    while let Some(Node(bi, i)) = heap.pop() {
        if bi > b[i] {
            continue;
        }
        let (x, y) = (i % w, i / w);
        for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
            if ok && dom[j] {
                let nb = bi.max(diff(&guide[i], &guide[j]));
                if nb < b[j] {
                    b[j] = nb;
                    heap.push(Node(nb, j));
                }
            }
        }
    }
    b
}

/// Chromaticity (each channel's share) and how sure it is (dark pixels' hue is noise).
fn chroma(c: &[f32; 3]) -> ([f32; 3], f32) {
    let s = (c[0] + c[1] + c[2]).max(1e-3);
    ([c[0] / s, c[1] / s, c[2] / s], smoothstep(0.03, 0.12, luma(c)))
}

/// The change of chromaticity between two neighbours, as sure as the darker.
fn hue_step(a: &([f32; 3], f32), b: &([f32; 3], f32)) -> f32 {
    ((a.0[0] - b.0[0]).powi(2) + (a.0[1] - b.0[1]).powi(2) + (a.0[2] - b.0[2]).powi(2)).sqrt() * a.1.min(b.1)
}

/// How much the hue changes along the gentlest path from `seeds` over `dom` (8-neighbours): the sum
/// of each step's change in chromaticity above `HUE_NOISE` (as sure as the darker end), so a ramp
/// counts in full however gradual (a motion blur from skin into a white shirt), while shading,
/// which changes only brightness, counts nothing (a white skirt into its shadow).
fn hue_travel(dom: &[bool], guide: &[[f32; 3]], w: usize, h: usize, seeds: &[(usize, u8)]) -> Vec<f32> {
    let c: Vec<([f32; 3], f32)> = guide.iter().map(chroma).collect();
    let mut d = vec![f32::INFINITY; w * h];
    let mut heap = std::collections::BinaryHeap::new();
    for &(i, _) in seeds {
        d[i] = 0.0;
        heap.push(Node(0.0, i));
    }
    while let Some(Node(di, i)) = heap.pop() {
        if di > d[i] {
            continue;
        }
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                continue;
            }
            let j = ny as usize * w + nx as usize;
            if !dom[j] {
                continue;
            }
            let nd = di + (hue_step(&c[i], &c[j]) - HUE_NOISE).max(0.0) + 1e-5;
            if nd < d[j] {
                d[j] = nd;
                heap.push(Node(nd, j));
            }
        }
    }
    d
}

/// Normalised Gaussian blur: `v` weighted by `wt`, so what's outside the weights doesn't pull it.
fn blur_norm(v: &[f32], wt: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let vw: Vec<f32> = v.iter().zip(wt).map(|(a, b)| a * b).collect();
    let (num, den) = (super::matte::blur_f(&vw, w, h, sigma), super::matte::blur_f(wt, w, h, sigma));
    num.iter().zip(&den).map(|(a, b)| if *b > 1e-4 { a / b } else { 0.0 }).collect()
}

/// Display luminance of an sRGB colour (0…1).
fn luma(c: &[f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The matte a `people` mask lifts (stream MATTEEDGE, ADR 0027): the subjects and partners
/// `people` name (everyone when it's empty), whole, with no edge the photo doesn't have.
///
/// 1. **Who each pixel is**, edge-aware: the claims round skeletons ([`layout`]) are shapes, so
///    where two meet inside one piece of the segmentation (within [`CONTESTED`]) their line is not
///    the people's. Each pixel goes to whoever is nearest in an edge-aware distance ([`geodesic`]:
///    crossing an edge of the photo costs [`EDGE_COST`]), the lifted [`GENEROUS`]ly; and a crowd
///    pixel the lifted reach crossing no edge stronger than [`EDGE_FREE`] ([`bottleneck`]) and with
///    less than [`HUE_FAR`] change of hue on the way ([`hue_travel`]: a gradual ramp counts in full)
///    is theirs (the same skirt or skin continuing: DSC01123, whose lower body was a headless piece
///    left to the crowd and cut along her hip line; not the man in white her motion-blurred arm
///    smears into, DSC01001). Where the photo shows the bodies' separation the change follows it;
///    it is then softened by `matte::SOFT`, like the matte.
/// 2. **Limbs**: each lifted person's arms (to the hand) and thighs as their pose found them
///    ([`LIMB_GROW`]) join where the photo is brighter there than the surroundings and continues
///    from the person without an edge ([`bottleneck`] under twice [`EDGE_FREE`]): a blurred arm
///    Vision's segmentation dropped (DSC01033), not the wall behind a raised hand (DSC00962).
/// 3. **No holes**: gaps narrower than [`CLOSE`] closed, holes filled ([`HOLE_SMALL`], or up to
///    [`HOLE_MAX`] when the photo inside is as bright as round it or is in the segmentation:
///    DSC01053's forearm and sleeve, DSC01123's hair).
/// 4. **Each person's brightness** for the lift that adapts (`matte::tame`): the 95th
///    percentile of their brightest channel, linear, in the camera's picture (each pixel theirs whose core is
///    nearest, edge-aware; people with no edge between them, and pieces with no head, measured as
///    one), blended across people by that distance ([`BRIGHT_BLEND`]).
///
/// The falloff eases where the surroundings are lit only round the lifted people (no cut-out look
/// at their outline); elsewhere the room keeps the full falloff (DSC01151, DSC01015).
pub fn selected(matte: &Matte, layout: &Layout, people: &[PersonRole]) -> Matte {
    let lifted: Vec<u8> = if people.is_empty() { layout.people.iter().map(|p| p.label).collect() } else { layout.lifted(people) };
    let (w, h) = (matte.w as usize, matte.h as usize);
    let (n, l) = (w * h, w.max(h) as f32);
    let labels: Vec<u8> = if (layout.w, layout.h) == (matte.w, matte.h) {
        layout.labels.clone()
    } else {
        let g = GrayImage::from_raw(layout.w, layout.h, layout.labels.clone()).unwrap_or_default();
        image::imageops::resize(&g, matte.w, matte.h, image::imageops::FilterType::Nearest).into_raw()
    };
    // The camera's picture as it is (brightness), and lifted where dark as Vision saw it (edges: a
    // club frame's edges are in its shadows).
    let rgb = |g: &image::RgbImage| -> Vec<[f32; 3]> {
        let ch = |c: usize| super::matte::blur_f(&g.pixels().map(|p| p[c] as f32 / 255.0).collect::<Vec<_>>(), w, h, 1.0);
        let (r, gg, b) = (ch(0), ch(1), ch(2));
        (0..n).map(|i| [r[i], gg[i], b[i]]).collect()
    };
    let (guide, edges) = match matte.guide.as_deref().filter(|g| (g.width(), g.height()) == (matte.w, matte.h)) {
        Some(g) => (rgb(g), rgb(&super::autoface::lift(g))),
        None => (vec![[0.0; 3]; n], vec![[0.0; 3]; n]),
    };
    let m: Vec<f32> = matte.data.iter().map(|&v| v as f32 / 255.0).collect();
    // 1. Who each pixel is. Cores: each person's pixels away from anyone else's.
    let dom: Vec<bool> = (0..n).map(|i| labels[i] != 0 || m[i] > 0.1).collect();
    let mut meet = vec![u32::MAX; n];
    let mut front = vec![];
    for i in 0..n {
        let (x, y) = (i % w, i / w);
        if labels[i] != 0
            && [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)]
                .iter()
                .any(|&(ok, j)| ok && labels[j] != 0 && labels[j] != labels[i])
        {
            meet[i] = 0;
            front.push(i);
        }
    }
    let reach = (CONTESTED * l).round().max(1.0) as u32;
    let mut step = 0;
    while !front.is_empty() && step < reach {
        step += 1;
        let mut next = vec![];
        for &i in &front {
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 0 && ny >= 0 && nx < w as i64 && ny < h as i64 {
                    let j = ny as usize * w + nx as usize;
                    if meet[j] == u32::MAX {
                        meet[j] = step;
                        next.push(j);
                    }
                }
            }
        }
        front = next;
    }
    let core = |i: usize| labels[i] != 0 && meet[i] == u32::MAX;
    let up: Vec<(usize, u8)> = (0..n).filter(|&i| core(i) && lifted.contains(&labels[i])).map(|i| (i, labels[i])).collect();
    let (ds, _, _) = geodesic(&dom, &edges, w, h, &up);
    let es = bottleneck(&dom, &edges, w, h, &up);
    // A crowd seed sits on a surface of its own (not on an edge's ramp, which every outline has).
    let flat = |i: usize| {
        let (x, y) = (i % w, i / w);
        let d = |j: usize| {
            let (a, c) = (&edges[i], &edges[j]);
            ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2) + (a[2] - c[2]).powi(2)).sqrt()
        };
        [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)]
            .iter()
            .all(|&(ok, j)| !ok || d(j) < EDGE_FREE / 2.0)
    };
    // Past a change of hue, however gradual (a motion blur from her skin over his shirt), in
    // pieces big enough to be someone.
    let hue = hue_travel(&dom, &edges, w, h, &up);
    let crowd = |i: usize| core(i) && !lifted.contains(&labels[i]) && flat(i);
    let past: Vec<bool> = (0..n).map(|i| crowd(i) && hue[i] >= HUE_FAR).collect();
    let (piece, sizes) = pieces(&past, w, h);
    let big = |i: usize| piece[i] != 0 && sizes[piece[i] as usize] as f32 >= HUE_PIECE * n as f32;
    let down: Vec<(usize, u8)> = (0..n).filter(|&i| crowd(i) && (es[i] >= EDGE_FREE || big(i))).map(|i| (i, labels[i])).collect();
    let (dc, _, _) = geodesic(&dom, &edges, w, h, &down);
    let keep: Vec<f32> = (0..n)
        .map(|i| {
            if !dom[i] || !ds[i].is_finite() {
                0.0
            } else if ds[i] <= GENEROUS * dc[i] {
                1.0
            } else if es[i] < EDGE_FREE {
                // No edge on the way and little change of hue: theirs, whoever is nearer (her own
                // arm blurred over the haze the crowd's seeds lie in).
                1.0 - smoothstep(HUE_FAR / 2.0, HUE_FAR, hue[i])
            } else {
                0.0
            }
        })
        .collect();
    let domf: Vec<f32> = dom.iter().map(|&b| if b { 1.0 } else { 0.0 }).collect();
    let keep = blur_norm(&keep, &domf, w, h, super::matte::SOFT * l);
    let mut p: Vec<f32> = (0..n).map(|i| m[i] * keep[i]).collect();
    // 2. Limbs, where the photo shows one against the surroundings.
    let mut limb = vec![0f32; n];
    for f in layout.people.iter().filter(|f| lifted.contains(&f.label)) {
        for (a, b, r) in &f.limbs {
            let (a, b, r) = ([a[0] * w as f32, a[1] * h as f32], [b[0] * w as f32, b[1] * h as f32], r * l);
            let (x0, x1) = ((a[0].min(b[0]) - 1.6 * r).max(0.0) as usize, ((a[0].max(b[0]) + 1.6 * r) as usize).min(w - 1));
            let (y0, y1) = ((a[1].min(b[1]) - 1.6 * r).max(0.0) as usize, ((a[1].max(b[1]) + 1.6 * r) as usize).min(h - 1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = y * w + x;
                    let d = to_segment([x as f32 + 0.5, y as f32 + 0.5], a, b);
                    let along = 1.0 - smoothstep(r, 1.6 * r, d);
                    // The surroundings' brightness from their darkness (`matte::refine`'s DARK…LIT).
                    let bg = super::matte::DARK + (super::matte::LIT - super::matte::DARK) * (1.0 - matte.dark[i] as f32 / 255.0);
                    let shows = smoothstep(bg + 0.02, 2.0 * bg + 0.06, luma(&guide[i]));
                    limb[i] = limb[i].max(along * shows);
                }
            }
        }
    }
    // Only what continues from the person without crossing an edge of the photo (an arm, not the
    // wall a pose's guess at a hand lands on: DSC00962).
    let body: Vec<(usize, u8)> = (0..n).filter(|&i| p[i] > 0.5).map(|i| (i, 1)).collect();
    let reach: Vec<bool> = (0..n).map(|i| limb[i] > 0.05 || p[i] > 0.5).collect();
    let joined = bottleneck(&reach, &edges, w, h, &body);
    for i in 0..n {
        limb[i] *= 1.0 - smoothstep(EDGE_FREE, 2.0 * EDGE_FREE, joined[i]);
    }
    let limb = super::matte::blur_f(&limb, w, h, super::matte::SOFT * l);
    for i in 0..n {
        p[i] = p[i].max(limb[i]);
    }
    // 3. No holes: close narrow gaps, fill what's enclosed.
    let on: Vec<f32> = p.iter().map(|&v| if v > 0.5 { 1.0 } else { 0.0 }).collect();
    let r = (CLOSE * l).round().max(1.0) as usize;
    let grown = super::matte::dilate(&on, w, h, r);
    let inv: Vec<f32> = grown.iter().map(|v| 1.0 - v).collect();
    let closed: Vec<bool> = super::matte::dilate(&inv, w, h, r).iter().map(|v| *v < 0.5).collect();
    let open: Vec<bool> = closed.iter().map(|b| !b).collect();
    let (piece, sizes) = pieces(&open, w, h);
    let mut fill = vec![false; sizes.len()];
    let (mut ring_l, mut ring_n, mut in_l) = (vec![0f32; sizes.len()], vec![0usize; sizes.len()], vec![0f32; sizes.len()]);
    let mut in_seg = vec![0usize; sizes.len()];
    let mut border = vec![false; sizes.len()];
    for i in 0..n {
        let k = piece[i] as usize;
        let (x, y) = (i % w, i / w);
        if k != 0 {
            in_l[k] += luma(&guide[i]);
            if labels[i] != 0 {
                in_seg[k] += 1;
            }
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                border[k] = true;
            }
        } else if closed[i] {
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && piece[j] != 0 {
                    ring_l[piece[j] as usize] += luma(&guide[i]);
                    ring_n[piece[j] as usize] += 1;
                }
            }
        }
    }
    for k in 1..sizes.len() {
        let share = sizes[k] as f32 / n as f32;
        let as_bright = ring_n[k] > 0 && in_l[k] / sizes[k] as f32 >= 0.5 * ring_l[k] / ring_n[k] as f32;
        // Vision's segmentation calls it person (hair the tight matte left out where lit).
        let theirs = in_seg[k] * 2 >= sizes[k];
        fill[k] = !border[k] && (share <= HOLE_SMALL || (share <= HOLE_MAX && (as_bright || theirs)));
    }
    let whole: Vec<f32> = (0..n).map(|i| if closed[i] || fill[piece[i] as usize] { 1.0 } else { 0.0 }).collect();
    let whole = super::matte::blur_f(&whole, w, h, super::matte::SOFT * l);
    for i in 0..n {
        p[i] = p[i].max(whole[i]);
    }
    let data: Vec<u8> = p.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    // 4. Each lifted person's brightness, blended by how near each is in the edge-aware distance:
    // across an edge between two people it changes at the edge, over one surface gently.
    let person: Vec<f32> = data.iter().map(|&v| smoothstep(0.3, 0.7, v as f32 / 255.0)).collect();
    // One brightness per body: a lifted piece with no head (an arm, a hip the claims left over) is
    // part of the headed lifted person nearest it, edge-aware (DSC01112: the man's arms and his
    // torso were three pieces, lifted differently).
    let headed = |id: u8| layout.people.iter().any(|p| p.label == id && p.head > 0.0);
    let heads: Vec<(usize, u8)> = up.iter().copied().filter(|s| headed(s.1)).collect();
    let (_, _, owner) = geodesic(&dom, &edges, w, h, &heads);
    let mut ids: Vec<u8> = lifted.clone();
    ids.sort_unstable();
    ids.dedup();
    let group = |id: u8| -> u8 {
        if headed(id) || heads.is_empty() {
            return id;
        }
        let mut votes: HashMap<u8, usize> = HashMap::new();
        for &(i, l) in &up {
            if l == id && owner[i] != 0 {
                *votes.entry(owner[i]).or_default() += 1;
            }
        }
        votes.into_iter().max_by_key(|(k, v)| (*v, *k)).map_or(id, |(k, _)| k)
    };
    let groups: Vec<(u8, u8)> = ids.iter().map(|&id| (id, group(id))).collect();
    let mut bodies: Vec<u8> = groups.iter().map(|g| g.1).collect();
    bodies.sort_unstable();
    bodies.dedup();
    // Bodies the photo shows no edge between (one surface: a claim's line through a man's arm,
    // DSC00972) share one brightness, so no one is lifted in parts.
    // Per body: its seeds, its edge-aware distance and its bottleneck.
    type Reach = (Vec<(usize, u8)>, Vec<f32>, Vec<f32>);
    let mut each: Vec<Reach> = vec![];
    for &body in &bodies {
        let seeds: Vec<(usize, u8)> = up.iter().copied().filter(|s| groups.iter().any(|g| g.0 == s.1 && g.1 == body)).collect();
        if seeds.is_empty() {
            continue;
        }
        let (d, _, _) = geodesic(&dom, &edges, w, h, &seeds);
        let b = bottleneck(&dom, &edges, w, h, &seeds);
        each.push((seeds, d, b));
    }
    let mut set: Vec<usize> = (0..each.len()).collect();
    fn root(set: &mut [usize], k: usize) -> usize {
        let mut r = k;
        while set[r] != r {
            r = set[r];
        }
        set[k] = r;
        r
    }
    for a in 0..each.len() {
        for c in a + 1..each.len() {
            if each[c].0.iter().any(|&(i, _)| each[a].2[i] < EDGE_FREE) {
                let (ra, rc) = (root(&mut set, a), root(&mut set, c));
                set[rc] = ra;
            }
        }
    }
    let mut near_each: Vec<(f32, Vec<f32>)> = vec![];
    let mut done: Vec<usize> = vec![];
    for k in 0..each.len() {
        let r = root(&mut set, k);
        if done.contains(&r) {
            continue;
        }
        done.push(r);
        let members: Vec<usize> = (0..each.len()).filter(|&j| root(&mut set, j) == r).collect();
        let d: Vec<f32> = (0..n).map(|i| members.iter().map(|&j| each[j].1[i]).fold(f32::INFINITY, f32::min)).collect();
        near_each.push((0.0, d));
    }
    let who: Vec<usize> =
        (0..n).map(|i| near_each.iter().enumerate().min_by(|a, b| a.1.1[i].total_cmp(&b.1.1[i])).map_or(usize::MAX, |(k, _)| k)).collect();
    let mut lums: Vec<Vec<f32>> = vec![vec![]; near_each.len()];
    for i in 0..n {
        if person[i] > 0.7 && who[i] != usize::MAX && near_each[who[i]].1[i].is_finite() {
            // The brightest channel: the roll-off acts per channel, and purple light on skin is
            // near clipping in red and blue while its luminance is moderate (DSC01112).
            let c = &guide[i];
            lums[who[i]].push(linear(c[0].max(c[1]).max(c[2])));
        }
    }
    for (k, mut v) in lums.into_iter().enumerate() {
        if v.len() >= 16 {
            v.sort_by(f32::total_cmp);
            near_each[k].0 = super::matte::bright_code(v[((v.len() - 1) as f32 * 0.95) as usize]);
        }
    }
    near_each.retain(|(code, _)| *code > 0.0);
    let tau = BRIGHT_BLEND * l;
    let code: Vec<f32> = (0..n)
        .map(|i| {
            let best = near_each.iter().map(|(_, d)| d[i]).fold(f32::INFINITY, f32::min);
            if !best.is_finite() {
                return 0.0;
            }
            let (mut num, mut den) = (0f32, 0f32);
            for (c, d) in &near_each {
                let wgt = (-(d[i] - best) / tau).exp();
                num += wgt * c;
                den += wgt;
            }
            num / den
        })
        .collect();
    // On the people their own; round them (the subject ellipses' inside, where the lift is theirs
    // too: `grade::Mask::darkening`) theirs carried out smoothly, so a bright subject isn't darker
    // than the lifted room beside her.
    let bright: Vec<u8> = if near_each.is_empty() {
        vec![]
    } else {
        let has: Vec<f32> = code.iter().map(|&c| if c > 0.0 { 1.0 } else { 0.0 }).collect();
        let near = blur_norm(&code, &has, w, h, super::matte::SOFT * l);
        let wt: Vec<f32> = (0..n).map(|i| has[i] * person[i]).collect();
        let far = blur_norm(&code, &wt, w, h, BRIGHT_AROUND * l);
        let far = if far.iter().all(|v| *v == 0.0) { near.clone() } else { far };
        (0..n).map(|i| ((person[i] * near[i] + (1.0 - person[i]) * far[i]).clamp(0.0, 1.0) * 255.0).round() as u8).collect()
    };
    // The falloff eases where lit only round the lifted people.
    let near: Vec<f32> = data.iter().map(|&v| if v > 127 { 1.0 } else { 0.0 }).collect();
    let around = super::matte::blur_f(&near, w, h, (EASE_AROUND * l).max(0.5));
    let dark = matte
        .dark
        .iter()
        .zip(&around)
        .map(|(&d, &a)| {
            let k = smoothstep(0.02, 0.3, a);
            (255.0 - (255.0 - d as f32) * k).round() as u8
        })
        .collect();
    Matte { w: matte.w, h: matte.h, data, dark, bright, guide: None }
}

// ---------- per photo, cached ----------

fn cache_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_PEOPLE_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("people"))
        .join(format!("v{VERSION}"))
}

fn key(file: &Path) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let source = crate::masks::person_tag();
    Some(blake3::hash(format!("{}|{}|{t}|{}|{source}", file.display(), m.len(), super::matte::EDGE).as_bytes()).to_hex().to_string())
}

static MEMORY: Mutex<Option<HashMap<String, super::matte::Held<Layout>>>> = Mutex::new(None);

/// Drop what's held in memory for `file` (its people mask changed: `masks::on_landed`).
pub fn forget(file: &Path) {
    if let Some(k) = key(&super::edit_key(file))
        && let Some(m) = MEMORY.lock().unwrap_or_else(|p| p.into_inner()).as_mut()
    {
        m.remove(&k);
    }
}

/// Whether the people held in memory for  (the shot's key file) are a stand-in.
pub(crate) fn provisional(file: &Path) -> bool {
    let Some(k) = key(file) else { return false };
    MEMORY.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|m| m.get(&k)).is_some_and(|h| h.provisional)
}

#[derive(Serialize, Deserialize)]
struct Stored {
    w: u32,
    h: u32,
    people: Vec<Found>,
}

/// A photo's people (its shot's key file), found once and cached; None where Vision doesn't run or
/// finds no one. `SHOTSEER_TEST_MATTE` (tests): none, so a `people` edit lifts its whole matte.
pub fn for_photo(file: &Path) -> Option<Arc<Layout>> {
    if std::env::var_os("SHOTSEER_TEST_MATTE").is_some() {
        return None;
    }
    let file = super::edit_key(file);
    super::matte::follow_landings();
    let k = key(&file)?;
    {
        let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
        let mem = mem.get_or_insert_with(HashMap::new);
        let stale = match mem.get(&k) {
            Some(h) if h.current(&file) => return h.value.clone(),
            Some(_) => true,
            None => false,
        };
        if stale {
            // A stand-in whose cut-out has landed since: found again from it.
            mem.remove(&k);
        }
    }
    let begun = super::matte::landings(&file);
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
            let (m, provisional) = compute(&file)?;
            if provisional {
                // A stand-in while the people mask is made: memory only.
                let m = m.map(Arc::new);
                MEMORY
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(k, super::matte::Held::new(m.clone(), true, begun));
                return m;
            }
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
    mem.insert(k, super::matte::Held::new(made.clone(), false, begun));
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

/// Vision's layers of the photo's camera picture, lifted, as the matte sees it, with the people
/// mask from `masks`, and whether that is a stand-in (not to be kept). (None, _): looked, no one;
/// None: can't look.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn compute(file: &Path) -> Option<(Option<Layout>, bool)> {
    #[cfg(target_os = "macos")]
    {
        if matches!(std::env::var("SHOTSEER_FACES").as_deref(), Ok("onnx") | Ok("off")) || !crate::faces::vision::available() {
            return None;
        }
        let aspect = super::subjects::aspect_of(file)?;
        let d = super::decode_base(file, 1024, super::Base::Camera)?;
        let img = super::autoface::lift(&crate::preview::orient(d.image, d.orientation));
        let Some(found) = crate::masks::mask(&img, crate::masks::Concept::Person, Some(file)) else { return Some((None, false)) };
        let provisional = found.provisional;
        let Some(seg) = Some(found.mask).filter(|g| g.pixels().any(|p| p[0] > 127)) else { return Some((None, provisional)) };
        let saliency = crate::faces::vision::saliency(&img).ok().flatten();
        // Four turns, as the keep-outs look (a tilted dancer is upright in one of them).
        let seen = crate::faces::heads::look(&img, None)?;
        let (w, h) = super::matte::dims(aspect);
        let seg = image::imageops::resize(&seg, w, h, image::imageops::FilterType::Triangle);
        let sal = saliency.as_ref().map(|g| image::imageops::resize(g, w, h, image::imageops::FilterType::Triangle));
        let bodies = bodies_of(&seen, &img);
        let l = layout(&seg, sal.as_ref(), &bodies);
        Some(((!l.people.is_empty()).then_some(l), provisional))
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
        // He wears dark grey, she is lit: the photo has the edge between them.
        let guide = image::RgbImage::from_fn(400, 300, |x, _| image::Rgb(if x < 132 { [50, 50, 60] } else { [190, 150, 130] }));
        let matte = Matte {
            w: 400,
            h: 300,
            data: seg.as_raw().clone(),
            dark: vec![0; 400 * 300],
            bright: vec![],
            guide: Some(std::sync::Arc::new(guide)),
        };
        let sel = selected(&matte, &l, &people);
        assert!(sel.at(0.5, 0.6) > 0.95 && sel.at(0.08, 0.6) < 0.05, "{} {}", sel.at(0.5, 0.6), sel.at(0.08, 0.6));
        // Away from her the falloff is full (no easing over a lit room), at her outline eased.
        assert!(sel.dark(0.9, 0.2) > 0.99 && sel.dark(0.5, 0.6) < 0.05, "{} {}", sel.dark(0.9, 0.2), sel.dark(0.5, 0.6));
        // No roles: everyone, as before.
        let all = selected(&matte, &l, &[]);
        assert!(all.at(0.5, 0.6) > 0.95 && all.at(0.08, 0.6) > 0.95, "{} {}", all.at(0.5, 0.6), all.at(0.08, 0.6));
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

    /// The lift (EV, ≤ 0) over a 400×300 output of `sel`, the falloff 2.3 EV in a black room, no
    /// ellipse near.
    fn lift_map(sel: &Matte) -> Vec<f32> {
        use crate::develop::grade::{Ellipse, Mask, SubjectShape};
        use crate::develop::matte::{OutputMap, Placed};
        let placed = Placed {
            matte: std::sync::Arc::new(sel.clone()),
            map: OutputMap::new(0, &crate::develop::Geometry::default(), 400.0 / 300.0),
            exposure: 0.0,
            knee: 0.55,
        };
        let mask = Mask {
            ellipses: vec![Ellipse { cx: 0.02, cy: 0.02, rx: 0.01, ry: 0.01, feather: 0.2, angle: 0.0 }],
            ev: 2.3,
            subject: SubjectShape::People,
            matte: Some(std::sync::Arc::new(placed)),
            ..Default::default()
        };
        (0..300 * 400)
            .map(|i| {
                let (x, y) = ((i % 400) as f32 + 0.5, (i / 400) as f32 + 0.5);
                -mask.darkening(x, y, 400.0, 300.0)
            })
            .collect()
    }

    /// The photo for a test matte: `colour(u, v)` over a black room, at the matte's size.
    fn matte_of(seg: &GrayImage, colour: impl Fn(f32, f32) -> [u8; 3]) -> Matte {
        let mut m = Matte::from_gray(seg, 400.0 / 300.0);
        let guide =
            image::RgbImage::from_fn(m.w, m.h, |x, y| image::Rgb(colour((x as f32 + 0.5) / m.w as f32, (y as f32 + 0.5) / m.h as f32)));
        m.guide = Some(std::sync::Arc::new(guide));
        m
    }

    /// Stream MATTEEDGE (DSC01123): one piece of the segmentation, two skeletons, and a uniform
    /// garment across where their claims meet. The subject's claim ended at her hip line and the
    /// rest went to the crowd, cutting her white skirt in two. Now the garment continues, so the
    /// lift does: along the claim line the lift changes no faster than the photo (which doesn't
    /// change at all) plus a small tolerance.
    #[test]
    fn a_garment_across_two_claims_has_no_step() {
        // One blob from x 0.15 to 0.85; her body at 0.3, a second skeleton at 0.66 in the same white.
        let seg = segment(&[(0.15, 0.08, 0.7, 0.92)]);
        // A white under the roll-off's knee (a brighter one is brought down evenly: `matte::tame`).
        let white = |u: f32, v: f32| if (0.15..0.85).contains(&u) && v >= 0.08 { [180, 175, 170] } else { [6, 4, 10] };
        let matte = matte_of(&seg, white);
        let l = layout(&seg, None, &[body(0.3, 0.1, 0.07), body(0.66, 0.1, 0.07)]);
        assert!(l.people.len() >= 2, "two claims: {:?}", l.people);
        let her = l.at(0.3, 0.6).unwrap().label;
        let other = l.people.iter().find(|p| p.label != her).unwrap().at;
        let people = [PersonRole { at: [0.3, 0.6], role: LiftRole::Subject }, PersonRole { at: other, role: LiftRole::Crowd }];
        // Before (a claim's line, softened 0.4%): a step along the claim line.
        let sel = selected(&matte, &l, &people);
        let lift = lift_map(&sel);
        let mut worst = (0f32, 0, 0);
        for y in 150..290 {
            for x in 80..330 {
                let g = (lift[y * 400 + x + 1] - lift[y * 400 + x]).abs().max((lift[(y + 1) * 400 + x] - lift[y * 400 + x]).abs());
                if g > worst.0 {
                    worst = (g, x, y);
                }
            }
        }
        // The photo's own gradient there is 0; 0.02 EV per px at 400 px is 0.08 EV per 1% of the
        // long edge, invisible.
        assert!(worst.0 <= 0.02, "the lift steps {:.3} EV per px across the garment at ({}, {})", worst.0, worst.1, worst.2);
        assert!(lift[200 * 400 + 120] > -0.05 && lift[200 * 400 + 260] > -0.05, "the whole garment is lifted");
    }

    /// Stream CROWDBLUR: one blob of segmentation, her body on the right and on the left a headless
    /// piece of it (no body found: the crowd), joined across `ramp(t)` from x 0.4 to 0.44 (4% of
    /// the long edge, as a motion blur draws it) with no step a pixel could see. Returns the lift
    /// at a point.
    fn across_a_ramp(ramp: impl Fn(f32) -> [u8; 3]) -> impl Fn(f32, f32) -> f32 {
        let seg = segment(&[(0.08, 0.08, 0.84, 0.92)]);
        let colour = move |u: f32, v: f32| {
            if !((0.08..0.92).contains(&u) && v >= 0.08) { [6, 4, 10] } else { ramp(((u - 0.4) / 0.04).clamp(0.0, 1.0)) }
        };
        let matte = matte_of(&seg, colour);
        let l = layout(&seg, None, &[body(0.72, 0.1, 0.07)]);
        let her = l.at(0.72, 0.6).unwrap().label;
        let rest = l.at(0.15, 0.6).expect("a piece on the left").clone();
        assert_ne!(rest.label, her, "{:?}", l.people);
        assert_eq!(rest.head, 0.0);
        let people = [PersonRole { at: [0.72, 0.6], role: LiftRole::Subject }, PersonRole { at: rest.at, role: LiftRole::Crowd }];
        let lift = lift_map(&selected(&matte, &l, &people));
        move |u: f32, v: f32| lift[(v * 300.0) as usize * 400 + (u * 400.0) as usize]
    }

    /// DSC01001: her motion-blurred arm smears her skin over the shirt of the man beside her, a
    /// gradual ramp to another colour; he is the crowd, so he falls off with the room.
    #[test]
    fn a_motion_blur_into_someone_else_is_an_edge() {
        let (shirt, skin) = ([150.0, 142.0, 178.0], [196.0, 122.0, 88.0]);
        let lift = across_a_ramp(|t| std::array::from_fn(|c| (shirt[c] + (skin[c] - shirt[c]) * t) as u8));
        assert!(lift(0.75, 0.6) > -0.05, "her skin is lifted: {}", lift(0.75, 0.6));
        assert!(lift(0.15, 0.6) < -2.2 && lift(0.2, 0.8) < -2.2, "the man keeps the falloff: {} {}", lift(0.15, 0.6), lift(0.2, 0.8));
    }

    /// DSC01123: the same ramp in brightness alone (her white skirt into its shadow) is one surface:
    /// lifted whole, with no step.
    #[test]
    fn a_garment_into_its_shadow_stays_lifted() {
        // A white under the roll-off's knee (a brighter one is brought down evenly: `matte::tame`).
        let (shade, white) = ([56.0, 54.0, 53.0], [180.0, 175.0, 170.0]);
        let lift = across_a_ramp(|t| std::array::from_fn(|c| (shade[c] + (white[c] - shade[c]) * t) as u8));
        for u in [0.12, 0.2, 0.3, 0.45, 0.6, 0.75] {
            assert!(lift(u, 0.6) > -0.05, "the skirt at x {u}: {}", lift(u, 0.6));
        }
    }

    /// DSC01001: the man holding her outstretched hand is her partner, though their outlines barely
    /// meet; the same man with her hand short of him is crowd, and so is a far smaller figure her
    /// hand lands on (someone behind, not someone with her).
    #[test]
    fn hand_in_hand_is_a_partner() {
        let role = |wrist: [f32; 2], other_size: f32| {
            let seg = segment(&[(0.2, 0.1, 0.2, 0.9), (0.6, 0.1, 0.2, 0.9)]);
            let sal = GrayImage::from_fn(400, 300, |x, _| image::Luma([if x < 200 { 220 } else { 40 }]));
            let mut her = body(0.3, 0.1, 0.07);
            her.joints.push(("right_elbow".into(), [0.45, 0.3], 0.5));
            her.joints.push(("right_wrist".into(), wrist, 0.5));
            let l = layout(&seg, Some(&sal), &[her, body(0.7, 0.1, other_size)]);
            let roles = l.roles(&Frame::default());
            let lab = l.at(0.7, 0.6).map(|p| p.label);
            roles.iter().find(|d| l.at(d.at[0], d.at[1]).map(|p| p.label) == lab).map(|d| (d.role, d.why.clone())).unwrap()
        };
        let (r, why) = role([0.56, 0.35], 0.07);
        assert_eq!(r, LiftRole::Partner, "{why}");
        assert!(why.contains("hand in hand"), "{why}");
        assert_eq!(role([0.5, 0.32], 0.07).0, LiftRole::Crowd, "her hand short of him");
        assert_eq!(role([0.56, 0.35], 0.03).0, LiftRole::Crowd, "a far smaller figure");
    }

    /// The same blob, but the second person wears dark blue with a clear edge at x 0.5: the crowd
    /// keeps the falloff, and the change sits on the edge (within the matte's feather), not in
    /// the white.
    #[test]
    fn the_crowd_starts_at_a_real_edge() {
        let seg = segment(&[(0.15, 0.08, 0.7, 0.92)]);
        let colour = |u: f32, v: f32| {
            if !((0.15..0.85).contains(&u) && v >= 0.08) {
                [6, 4, 10]
            } else if u < 0.5 {
                [180, 175, 170]
            } else {
                [40, 40, 120]
            }
        };
        let matte = matte_of(&seg, colour);
        let l = layout(&seg, None, &[body(0.3, 0.1, 0.07), body(0.66, 0.1, 0.07)]);
        let other = l.people.iter().find(|p| p.label != l.at(0.3, 0.6).unwrap().label).unwrap().at;
        let people = [PersonRole { at: [0.3, 0.6], role: LiftRole::Subject }, PersonRole { at: other, role: LiftRole::Crowd }];
        let lift = lift_map(&selected(&matte, &l, &people));
        let at = |u: f32, v: f32| lift[(v * 300.0) as usize * 400 + (u * 400.0) as usize];
        assert!(at(0.4, 0.6) > -0.05, "her white is lifted: {}", at(0.4, 0.6));
        assert!(at(0.7, 0.6) < -2.2, "the crowd keeps the falloff: {}", at(0.7, 0.6));
        // Where it changes: from 10% to 90% of the way, within 3% of the long edge round x 0.5.
        let row: Vec<f32> = (120..400).map(|x| at(x as f32 / 400.0, 0.6)).collect();
        let first = (row.iter().position(|v| *v < -0.23).unwrap() + 120) as f32 / 400.0;
        let last = (row.iter().position(|v| *v < -2.07).unwrap() + 120) as f32 / 400.0;
        assert!(first > 0.47 && last < 0.53, "the change from {first} to {last}, the edge at 0.5");
    }

    /// DSC01053: a hole in the segmentation on a forearm (as bright as round it) is filled; the dark
    /// gap between an arm and the body (the room, outside the segmentation, darker) stays out.
    #[test]
    fn holes_are_filled_and_the_room_between_arm_and_body_is_not() {
        let hole = |u: f32, v: f32| ((u - 0.4) / 0.02).hypot((v - 0.5) / 0.03) < 1.0;
        // A torso (0.3…0.5) and an arm (0.55…0.6) joined at the top and bottom: the gap between.
        let gap = |u: f32, v: f32| (0.5..0.55).contains(&u) && (0.3..0.8).contains(&v);
        let body_at = |u: f32, v: f32| (0.3..0.6).contains(&u) && (0.15..0.95).contains(&v) && !gap(u, v);
        let seg = GrayImage::from_fn(400, 300, |x, y| {
            let (u, v) = (x as f32 / 400.0, y as f32 / 300.0);
            image::Luma([if body_at(u, v) && !hole(u, v) { 255 } else { 0 }])
        });
        let matte = matte_of(&seg, |u, v| if body_at(u, v) { [150, 120, 100] } else { [8, 6, 12] });
        let mut m = matte.clone();
        // A lit room round them: the matte stays tight (no growth over the gap).
        m.dark = vec![0; m.data.len()];
        let l = layout(&seg, None, &[body(0.42, 0.1, 0.07)]);
        let sel = selected(&m, &l, &[PersonRole { at: [0.35, 0.6], role: LiftRole::Subject }]);
        assert!(sel.person(0.4, 0.5) > 0.95, "the hole: {}", sel.person(0.4, 0.5));
        assert!(sel.person(0.525, 0.55) < 0.2, "the room between arm and body: {}", sel.person(0.525, 0.55));
    }

    /// DSC01033: a motion-blurred arm Vision's segmentation dropped, which the pose found, is lifted
    /// with the body; the black room beside it is not.
    #[test]
    fn a_blurred_arm_the_pose_found_is_lifted() {
        let torso = |u: f32, v: f32| (0.4..0.6).contains(&u) && v >= 0.25;
        let mut b = body(0.5, 0.1, 0.07);
        // The left arm out to the side: elbow (0.25, 0.45), wrist (0.12, 0.5), unsure but there.
        b.joints.push(("left_elbow".into(), [0.25, 0.45], 0.2));
        b.joints.push(("left_wrist".into(), [0.12, 0.5], 0.2));
        // The arm as the photo shows it: shoulder (the body's left), elbow, wrist, a hand past it.
        let arm = |u: f32, v: f32| {
            let p = [u * 400.0, v * 300.0];
            let (s, e, wr) = ([0.444 * 400.0, 0.177 * 300.0], [0.25 * 400.0, 0.45 * 300.0], [0.1 * 400.0, 0.51 * 300.0]);
            to_segment(p, s, e).min(to_segment(p, e, wr)) < 14.0
        };
        let seg = GrayImage::from_fn(400, 300, |x, y| image::Luma([if torso(x as f32 / 400.0, y as f32 / 300.0) { 255 } else { 0 }]));
        let matte = matte_of(&seg, |u, v| if torso(u, v) || arm(u, v) { [120, 90, 80] } else { [5, 4, 9] });
        let l = layout(&seg, None, &[b]);
        let sel = selected(&matte, &l, &[PersonRole { at: [0.5, 0.6], role: LiftRole::Subject }]);
        assert!(sel.person(0.2, 0.47) > 0.9, "the forearm: {}", sel.person(0.2, 0.47));
        assert!(sel.person(0.2, 0.75) < 0.05, "the room under it: {}", sel.person(0.2, 0.75));
    }

    /// The owner's DSC01088: a lift that adapts. A flash-lit subject already at the roll-off's knee
    /// under the falloff gains at most 0.1 EV from the lift and doesn't clip; a dark one beside her
    /// gets the whole lift; each is lifted evenly over their whole body.
    #[test]
    fn a_bright_subject_is_not_lifted_further_and_a_dark_one_is() {
        use crate::develop::grade::{Ellipse, Mask, SubjectShape};
        use crate::develop::matte::{OutputMap, Placed};
        // Two people apart (a dark gap between them), the left one bright (0.5 linear in the camera's
        // picture: at the +2.44 EV exposure, at the knee even under the 2.3 EV falloff), the right dark.
        let seg = segment(&[(0.1, 0.1, 0.3, 0.9), (0.6, 0.1, 0.3, 0.9)]);
        let lin_to_srgb = |v: f32| (if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 } * 255.0).round() as u8;
        let bright = lin_to_srgb(0.5);
        let dark = lin_to_srgb(0.03);
        let matte = matte_of(&seg, |u, v| {
            if v < 0.1 {
                [3, 3, 3]
            } else if (0.1..0.4).contains(&u) {
                [bright; 3]
            } else if (0.6..0.9).contains(&u) {
                [dark; 3]
            } else {
                [3, 3, 3]
            }
        });
        let l = layout(&seg, None, &[body(0.25, 0.1, 0.07), body(0.75, 0.1, 0.07)]);
        let sel = std::sync::Arc::new(selected(
            &matte,
            &l,
            &[PersonRole { at: [0.25, 0.6], role: LiftRole::Subject }, PersonRole { at: [0.75, 0.6], role: LiftRole::Partner }],
        ));
        let mask = |exposure: f32| Mask {
            ellipses: vec![Ellipse { cx: 0.5, cy: 0.02, rx: 0.01, ry: 0.01, feather: 0.2, angle: 0.0 }],
            ev: 2.3,
            subject: SubjectShape::People,
            matte: Some(std::sync::Arc::new(Placed {
                matte: sel.clone(),
                map: OutputMap::new(0, &crate::develop::Geometry::default(), 400.0 / 300.0),
                exposure,
                knee: 0.55,
            })),
            ..Default::default()
        };
        let exposure = 2.3 + 1.1f32.log2();
        let m = mask(exposure);
        // The darkening (EV) at a point; the falloff is 2.3 EV (a black room: no easing).
        let dim = |u: f32, v: f32| m.darkening(u * 400.0, v * 300.0, 400.0, 300.0);
        for v in [0.3, 0.6, 0.9] {
            for u in [0.15, 0.25, 0.35] {
                // Her lift over the falloff: 2.3 − dim.
                assert!(2.3 - dim(u, v) <= 0.1, "the bright subject at ({u}, {v}) gains {:.2} EV", 2.3 - dim(u, v));
                // Her brightest at the knee or under it: the roll-off keeps it from clipping.
                let p95 = 0.5 * 2f32.powf(exposure - dim(u, v));
                assert!(p95 <= 0.55 * 1.1, "her 95th percentile {p95:.3} past the knee");
            }
            for u in [0.65, 0.75, 0.85] {
                assert!(dim(u, v) < 0.05, "the dark partner at ({u}, {v}) keeps {:.2} EV of falloff", dim(u, v));
            }
        }
        // The same subject at −1 EV exposure is dark: the whole lift.
        let m = mask(-1.0);
        let dim = |u: f32, v: f32| m.darkening(u * 400.0, v * 300.0, 400.0, 300.0);
        assert!(dim(0.25, 0.6) < 0.05, "{}", dim(0.25, 0.6));
    }
}
