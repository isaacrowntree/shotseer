//! The Edit view's GPU develop, defined once here (stream CORE item 4): the shaders as WGSL and the
//! values their uniforms take. The CPU renderer (`develop::tone_hdr`, `mist`, `halation`, …) stays the
//! reference for exports; these mirror it pass by pass, and `app/frontend/scripts/glparity.mjs` holds
//! the two together.
//!
//! - [`wgsl`]: each pass's WGSL, composed from the pieces in `shaders/` (WGSL has no includes), with the
//!   HDR constants written in from their Rust definitions. The frontend runs it as it is on WebGPU, and
//!   as GLSL ES 3.00 (naga, at `cargo xtask gen`: `tests::generated_shaders_are_current` writes
//!   `app/frontend/src/lib/gpu/shaders.gen.ts`) on WebGL2. A wgpu renderer can take the same strings.
//! - Uniform structs hold only f32, i32, vec2/3/4 of them and arrays of vec4<f32>, so their WGSL layout
//!   is GLSL's std140 layout and one buffer fills both.
//! - Rows: every pass reads and writes its targets by fragment position (texel row j = output row j
//!   from the top in both APIs); the pass drawn onto the canvas takes `flip` 1 on WebGL, whose canvas
//!   shows row 0 at the bottom.
//! - [`uniforms`]: what each pass is given for an edit (and the grids' sizes and blurs). The preview
//!   can't ask Rust 60 times a second, so `lib/gpu/uniforms.ts` computes the same; `tests` writes
//!   `vectors.gen.json` and `scripts/gpu-vectors-check.mjs` (run by `cargo xtask check`) asserts the
//!   TypeScript gives these values.

use super::grade::{Ellipse, SubjectShape};
use super::presence::grid_dims;
use super::{Edit, HDR_MAX_STOPS, HDR_OFFSET, HDR_ROOM, Process, fill_scale, keepout, process};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A pass of the GPU develop, in the order they can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pass {
    /// The develop: geometry, dust, lens, tone, grade, Pop and Sheen, colour (and each pixel's
    /// luminance for presence's grids, mode 1).
    Develop,
    /// A presence grid's cell means (`presence::Presence::new`).
    Down,
    /// The separable Gaussian on a grid (`presence::blur`), every effect's.
    Blur,
    /// Mist's grids (`mist::Grid::new`).
    MistDown,
    /// Mist itself (`mist::apply`).
    Mist,
    /// Halation's grid.
    HalDown,
    /// Halation itself (`halation::apply`).
    Hal,
    /// The Face retouch's grids (`retouch::Grid::new`).
    RetouchDown,
    /// The Face retouch itself (`retouch::apply`).
    Retouch,
}

impl Pass {
    pub const ALL: [Pass; 9] =
        [Pass::Develop, Pass::Down, Pass::Blur, Pass::MistDown, Pass::Mist, Pass::HalDown, Pass::Hal, Pass::RetouchDown, Pass::Retouch];

    /// Its name in the generated TypeScript.
    pub fn name(self) -> &'static str {
        match self {
            Pass::Develop => "develop",
            Pass::Down => "down",
            Pass::Blur => "blur",
            Pass::MistDown => "mdown",
            Pass::Mist => "mist",
            Pass::HalDown => "hdown",
            Pass::Hal => "hal",
            Pass::RetouchDown => "rdown",
            Pass::Retouch => "retouch",
        }
    }
}

const COMMON: &str = include_str!("shaders/common.wgsl");
const GRID: &str = include_str!("shaders/grid.wgsl");
const CELLS: &str = include_str!("shaders/cells.wgsl");
const SKIN: &str = include_str!("shaders/skin.wgsl");

/// The Face retouch's grids, in the order its pass binds them: the fine blur's `l·m` and `m`, then the
/// coarse blur's (`retouch::Grid`).
pub const RETOUCH_LEVELS: [&str; 4] = ["fa", "fm", "ca", "cm"];

/// The grid sampler for one grid texture (`presence::Level::sample`), named `grid_<tex>`.
fn grid_fn(tex: &str) -> String {
    GRID.replace("TEX", tex)
}

/// The Rust constants the shaders use, as WGSL.
fn constants() -> String {
    format!(
        "const HDR_OFFSET: f32 = {:?};\nconst HDR_ROOM: f32 = {:?};\nconst HDR_MAX_STOPS: f32 = {:?};\nconst GAIN_STOPS: f32 = {:?};\n",
        HDR_OFFSET,
        HDR_ROOM,
        HDR_MAX_STOPS,
        crate::rawdev::GAIN_STOPS
    )
}

/// A pass's whole WGSL module: its vertex entry point `vs` (the full-screen triangle) and fragment
/// entry point `fs`.
pub fn wgsl(pass: Pass) -> String {
    let mut s = constants();
    s.push_str(COMMON);
    let parts: Vec<String> = match pass {
        Pass::Develop => vec![
            include_str!("shaders/develop_head.wgsl").into(),
            grid_fn("popTex"),
            grid_fn("sheenTex"),
            include_str!("shaders/spots.wgsl").into(),
            include_str!("shaders/lens.wgsl").into(),
            include_str!("shaders/develop.wgsl").into(),
        ],
        Pass::Down => vec![include_str!("shaders/down.wgsl").into(), CELLS.into()],
        Pass::Blur => vec![include_str!("shaders/blur.wgsl").into()],
        Pass::MistDown => vec![include_str!("shaders/mdown.wgsl").into(), CELLS.into()],
        Pass::Mist => {
            let mut v = vec![include_str!("shaders/mist.wgsl").to_string()];
            v.extend(MIST_LEVELS.iter().map(|l| grid_fn(l)));
            v
        }
        Pass::HalDown => vec![include_str!("shaders/hdown.wgsl").into(), CELLS.into()],
        Pass::Hal => vec![include_str!("shaders/hal.wgsl").into(), grid_fn("hnear"), grid_fn("hfar")],
        Pass::RetouchDown => vec![include_str!("shaders/rdown.wgsl").into(), SKIN.into()],
        Pass::Retouch => {
            let mut v = vec![include_str!("shaders/retouch.wgsl").to_string(), SKIN.into()];
            v.extend(RETOUCH_LEVELS.iter().map(|l| grid_fn(l)));
            v
        }
    };
    for p in parts {
        s.push('\n');
        s.push_str(&p);
    }
    s
}

/// Mist's grids, in the order its pass binds them: micro-diffusion's luminance, then each channel's
/// glow at the near and the far radius.
pub const MIST_LEVELS: [&str; 7] = ["micro", "nr", "ng", "nb", "fr", "fg", "fb"];

/// What the preview has loaded for the photo it develops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// The upright source picture's size.
    pub w: u32,
    pub h: u32,
    /// False while cropping: the whole straightened frame is shown.
    pub with_crop: bool,
    /// The lens table's optical centre (fractions of the frame), when a correction is loaded.
    pub lens: Option<[f32; 2]>,
    /// The person matte is loaded.
    pub matte: bool,
    /// The HDR gain plane is loaded and the screen shows HDR.
    pub hdr: Option<HdrView>,
    /// The facial-skin map is loaded (`skin::Wire`): its main face's width as a share of the
    /// upright photo's long edge.
    #[serde(default)]
    pub skin: Option<f32>,
}

/// An HDR preview: the gain plane's largest code and the screen's headroom (its white over SDR white).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HdrView {
    pub plane_max: u8,
    pub headroom: f32,
}

/// Uniform values by field name (scalars are one value; vectors and arrays flattened).
pub type Values = BTreeMap<String, Vec<f32>>;

/// One grid an effect builds: averaged from the picture (`what` says which quantity, for Mist's),
/// then blurred by `sigma` cells (`r` the kernel's reach), `n` the cell loop's bound.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Level {
    pub name: String,
    pub what: i32,
    pub grid: [u32; 2],
    pub sigma: f32,
    pub r: i32,
    pub n: i32,
}

/// Mist or Halation: the grids' threshold (`knee`, their down pass's), the grids, the pass's values.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Effect {
    pub knee: f32,
    pub levels: Vec<Level>,
    pub pass: Values,
}

/// Everything the passes are given for one edit: the frame (the source turned by the edit's quarter
/// turns), the output's size, the develop pass's values, presence's grids, Mist and Halation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub frame: [u32; 2],
    pub out: [u32; 2],
    pub develop: Values,
    pub presence: Vec<Level>,
    pub mist: Option<Effect>,
    pub halation: Option<Effect>,
    /// The Face retouch (process 6), before Mist: its grids from the developed picture and the skin
    /// map placed in the output (the develop pass in mode 2), then its pass.
    pub retouch: Option<Effect>,
}

fn level(name: &str, what: i32, grid: (u32, u32), radius: f32, out: [u32; 2]) -> Level {
    let sigma = radius * grid.0.max(grid.1) as f32;
    let cells = (out[0] as f32 / grid.0 as f32).max(out[1] as f32 / grid.1 as f32);
    Level {
        name: name.into(),
        what,
        grid: [grid.0, grid.1],
        sigma,
        r: ((3.0 * sigma).ceil() as i32).clamp(1, 32),
        n: (cells.ceil() as i32 + 1).min(96),
    }
}

fn ellipses(list: &[Ellipse]) -> (Vec<f32>, Vec<f32>) {
    let (mut a, mut b) = (vec![0f32; 32], vec![0f32; 32]);
    for (i, e) in list.iter().take(8).enumerate() {
        a[i * 4..i * 4 + 4].copy_from_slice(&[e.cx, e.cy, e.rx.max(0.01), e.ry.max(0.01)]);
        b[i * 4..i * 4 + 2].copy_from_slice(&[e.feather, e.angle]);
    }
    (a, b)
}

/// What every pass is given for edit `e` on source `src` (develop::tone_hdr's per-pixel values, the
/// presence/Mist/Halation grids' sizes and blurs, the HDR amount). The edit renders as the CPU renders
/// it: sanitized (a tool needs its process version), its keep-outs mapped into this output
/// (`keepout::in_output`).
pub fn uniforms(e: &Edit, src: &Source) -> Plan {
    let mut e = e.sanitize();
    if !src.with_crop {
        e.crop = None;
    }
    let p: &Process = process(e.process);
    let (w, h) = (src.w.max(1), src.h.max(1));
    let q = e.quarter % 4;
    let (fw, fh) = if q % 2 == 1 { (h, w) } else { (w, h) };
    let [cx, cy, cw, ch] = e.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let out = [((fw as f32 * cw).round().max(1.0)) as u32, ((fh as f32 * ch).round().max(1.0)) as u32];
    let mut v = Values::new();
    let mut put = |k: &str, x: &[f32]| {
        v.insert(k.to_string(), x.to_vec());
    };
    let (sn, cs) = (-e.angle).to_radians().sin_cos();
    put("size", &[w as f32, h as f32]);
    put("fsize", &[fw as f32, fh as f32]);
    put("outSize", &[out[0] as f32, out[1] as f32]);
    put("quarter", &[q as f32]);
    put("crop", &[cx, cy, cw, ch]);
    put("k", &[fill_scale(fw as f32, fh as f32, e.angle)]);
    put("sn", &[sn]);
    put("cs", &[cs]);
    put("gain", &[e.exposure.exp2()]);
    put("wb", &[1.0 + p.wb * e.temp, 1.0 - p.wb * e.tint, 1.0 - p.wb * e.temp]);
    put("toneK", &[p.tone]);
    put("con", &[e.contrast / 100.0]);
    put("hi", &[e.highlights / 100.0]);
    put("sh", &[e.shadows / 100.0]);
    put("sat", &[e.saturation / 100.0]);
    put("vib", &[e.vibrance / 100.0]);
    // Process 2's grading. The ellipses also say where Pop and Sheen act, so a mask that darkens nothing
    // still binds them; the face keep-outs in this output.
    let graded = p.grade && e.uses_grade();
    let mask = e.mask.as_ref().filter(|_| p.grade);
    let (ell, ellx) = ellipses(mask.map(|m| &m.ellipses[..]).unwrap_or(&[]));
    let upright = w as f32 / h as f32;
    let faces = if mask.is_some() { keepout::in_output(&e, upright) } else { vec![] };
    let (face, facex) = ellipses(&faces);
    put("grade", &[graded as i32 as f32]);
    put("nEll", &[mask.map_or(0, |m| m.ellipses.len().min(8)) as f32]);
    put("ell", &ell);
    put("ellx", &ellx);
    put("nFace", &[faces.len().min(8) as f32]);
    put("face", &face);
    put("facex", &facex);
    put("maskEv", &[mask.map_or(0.0, |m| m.ev)]);
    put("people", &[(mask.is_some_and(|m| m.subject == SubjectShape::People) && src.matte) as i32 as f32]);
    put("skinP", &[(mask.is_some() && src.matte && (e.skin_sat != 0.0 || e.skin_hue != 0.0)) as i32 as f32]);
    put("blacks", &[e.blacks / 100.0]);
    put("rolloff", &[e.rolloff / 100.0]);
    put("knee", &[p.knee]);
    put("floorL", &[p.floor]);
    put("psat", &[e.purple_sat / 100.0]);
    put("plum", &[e.purple_lum / 100.0]);
    put("slum", &[e.skin_lum / 100.0]);
    put("ssat", &[e.skin_sat / 100.0]);
    put("shue", &[e.skin_hue / 100.0]);
    // Process 3's presence: the Pop grid is also Sheen's backdrop, so it's built for either.
    let on = p.pop_radius > 0.0;
    let (pop, sheen) = (if on { e.pop / 100.0 } else { 0.0 }, if on { e.sheen / 100.0 } else { 0.0 });
    let mut presence = vec![];
    if pop != 0.0 || sheen != 0.0 {
        presence.push(level("pop", 0, grid_dims(out[0], out[1], p.pop_grid), p.pop_radius, out));
    }
    if sheen != 0.0 {
        presence.push(level("sheen", 0, grid_dims(out[0], out[1], p.sheen_grid), p.sheen_radius, out));
    }
    let size_of = |n: &str| presence.iter().find(|l| l.name == n).map_or([1.0, 1.0], |l| [l.grid[0] as f32, l.grid[1] as f32]);
    put("popSz", &size_of("pop"));
    put("sheenSz", &size_of("sheen"));
    put("popA", &[pop]);
    put("sheenA", &[sheen]);
    put("popGain", &[p.pop_gain]);
    put("sheenGain", &[p.sheen_gain]);
    put("sheenLift", &[p.sheen_lift]);
    put("halo", &[if p.halo > 0.0 { p.halo } else { 1.0 }]);
    // The lens, on when a correction is loaded and the edit doesn't turn it off.
    let lens = src.lens.filter(|_| e.lens != crate::lens::LensMode::Off);
    put("lensOn", &[lens.is_some() as i32 as f32]);
    put("lensC", &lens.unwrap_or([0.5, 0.5]));
    // HDR (ADR 0029): the edit's amount (develop::hdr_gain) and the share of it the screen can show.
    let hdr_w = 1.0 + e.hdr.clamp(-100.0, 100.0) / 100.0;
    let hdr = src.hdr.filter(|h| h.headroom > 1.0 && hdr_w > 0.0);
    put("hdr", &[hdr.is_some() as i32 as f32]);
    put("hdrW", &[hdr_w]);
    let hdr_scale = hdr.map_or(0.0, |h| hdr_scale(&e, p, h));
    put("hdrScale", &[hdr_scale]);
    // The vignette: craft-develop's shape for this output (develop::vignette).
    let vig = super::vignette::Vignette::new(&e, out[0], out[1]).map_or([0.0; 12], |v| v.uniforms());
    put("vig", &vig[0..4]);
    put("vigShape", &vig[4..8]);
    put("vigEdges", &vig[8..12]);
    // Process 4's Mist.
    let mist_k = if p.mist_glow > 0.0 { (e.mist / 100.0).clamp(0.0, 1.0) } else { 0.0 };
    let mist = (mist_k > 0.0).then(|| {
        let (micro, glow) = (grid_dims(out[0], out[1], p.mist_micro_grid), grid_dims(out[0], out[1], p.mist_glow_grid));
        let mut levels = vec![level("micro", 0, micro, p.mist_micro_radius, out)];
        for (i, n) in ["nr", "ng", "nb"].iter().enumerate() {
            levels.push(level(n, i as i32 + 1, glow, p.mist_near_radius, out));
        }
        for (i, n) in ["fr", "fg", "fb"].iter().enumerate() {
            levels.push(level(n, i as i32 + 1, glow, p.mist_far_radius, out));
        }
        let mut pass = Values::new();
        let mut put = |k: &str, x: &[f32]| {
            pass.insert(k.to_string(), x.to_vec());
        };
        put("microSz", &[micro.0 as f32, micro.1 as f32]);
        put("glowSz", &[glow.0 as f32, glow.1 as f32]);
        put("outSize", &[out[0] as f32, out[1] as f32]);
        put("soft", &[p.mist_micro * mist_k]);
        put("add", &[p.mist_glow * mist_k]);
        put("squash", &[p.mist_compress * mist_k]);
        put("veil", &[p.mist_veil]);
        put("share", &[p.mist_near_share]);
        put("hdrScale", &[hdr_scale]);
        Effect { knee: p.mist_knee, levels, pass }
    });
    // Process 5's Halation, after Mist.
    let hal_k = (e.halation / 100.0).clamp(0.0, 1.0) * p.halation_gain;
    let halation = (hal_k > 0.0).then(|| {
        let g = grid_dims(out[0], out[1], p.halation_grid);
        let levels = vec![level("near", 0, g, p.halation_near_radius, out), level("far", 0, g, p.halation_far_radius, out)];
        let mut pass = Values::new();
        let mut put = |k: &str, x: &[f32]| {
            pass.insert(k.to_string(), x.to_vec());
        };
        put("halSz", &[g.0 as f32, g.1 as f32]);
        put("outSize", &[out[0] as f32, out[1] as f32]);
        put("tint", &p.halation_tint.map(|t| t * hal_k));
        put("knee", &[p.halation_knee]);
        put("share", &[p.halation_near_share]);
        put("core", &[p.halation_core]);
        put("hdrScale", &[hdr_scale]);
        Effect { knee: p.halation_knee, levels, pass }
    });
    // Process 6's Face retouch, on the developed picture before Mist; only with the skin map loaded.
    let (ra, re) = ((e.retouch / 100.0).clamp(0.0, 1.0), (e.retouch_eyes / 100.0).clamp(0.0, 1.0));
    let retouch = src.skin.filter(|_| p.retouch_coarse > 0.0 && (ra > 0.0 || re > 0.0)).map(|face| {
        let face = super::skin::output_face(face, q, &e.geometry_of(), upright);
        let (rf, rc) = super::retouch::radii(p, face);
        let (df, _) = super::retouch::grid_for(out[0], out[1], rf, p.retouch_cells);
        let (dc, _) = super::retouch::grid_for(out[0], out[1], rc, p.retouch_cells);
        let levels =
            vec![level("fa", 0, df, rf, out), level("fm", 1, df, rf, out), level("ca", 0, dc, rc, out), level("cm", 1, dc, rc, out)];
        let mut pass = Values::new();
        let mut put = |k: &str, x: &[f32]| {
            pass.insert(k.to_string(), x.to_vec());
        };
        put("fineSz", &[df.0 as f32, df.1 as f32]);
        put("coarseSz", &[dc.0 as f32, dc.1 as f32]);
        put("outSize", &[out[0] as f32, out[1] as f32]);
        put("amount", &[ra]);
        put("eyes", &[re]);
        put("fill", &[p.retouch_fill]);
        put("flatten", &[p.retouch_flatten]);
        put("core", &[p.retouch_core]);
        put("hdrScale", &[hdr_scale]);
        Effect { knee: 0.0, levels, pass }
    });
    Plan { frame: [fw, fh], out, develop: v, presence, mist, halation, retouch }
}

/// The share of an HDR rendition's stops a screen of `headroom` shows (ADR 0029), as gain-map viewers
/// scale a map to the headroom they have: the rendition's peak (the gain plane's largest code, or the
/// roll-off's room, times the edit's HDR amount, at most [`HDR_MAX_STOPS`]) fitted to the screen's.
pub fn hdr_scale(e: &Edit, p: &Process, h: HdrView) -> f32 {
    let w = 1.0 + e.hdr.clamp(-100.0, 100.0) / 100.0;
    let plane = h.plane_max as f32 / 255.0 * crate::rawdev::GAIN_STOPS;
    let rolls = if p.grade && e.uses_grade() && e.rolloff != 0.0 { HDR_ROOM.log2() } else { 0.0 };
    let peak = (plane.max(rolls) * w).min(HDR_MAX_STOPS);
    if peak <= 0.0 { 1.0 } else { (h.headroom.max(1.0).log2() / peak).min(1.0) }
}

#[cfg(test)]
mod tests;
