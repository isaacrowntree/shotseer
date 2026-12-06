//! Light, non-destructive editing on the camera's own full-resolution rendering:
//! straighten + crop (Lightroom-style, auto-filling the frame), exposure, contrast,
//! highlights/shadows, white balance and colour, then export as JPEG with the
//! camera metadata carried over. The same code renders the live preview and the export.

use crate::preview::{Buf, Px};
use anyhow::{Context, Result};
use image::RgbImage;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub mod autoface;
pub mod export;
pub mod frame;
pub mod gpu;
pub mod grade;
pub mod halation;
pub mod history;
pub mod keepout;
pub mod liftcheck;
pub mod looks;
pub mod matte;
pub mod mist;
pub mod people;
pub mod presence;
pub mod retouch;
pub mod skin;
pub mod subjects;
pub mod suggest;
pub mod vignette;

// ---------- sliders and process versions (defined once: the UI's tables are generated) ----------

/// One develop slider: what the panel shows and the range `Edit::sanitize` holds it to. The panel's
/// table is generated from this (`SLIDERS` in bindings.ts, `cargo xtask gen`), so the UI and the
/// renderer can never disagree about a range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Slider {
    /// The `Edit` field it sets.
    pub id: &'static str,
    pub label: &'static str,
    /// Panel section: "Straighten", "Light", "Presence", "Colour" or "Vignette".
    pub group: &'static str,
    pub min: f64,
    pub max: f64,
    /// One arrow-key step; Shift is a tenth of it, Alt/⌥ ten of them.
    pub step: f64,
    /// Decimals shown in the typed value.
    pub decimals: u8,
    /// Shown after the number ("°", " EV").
    pub unit: &'static str,
}

const fn range(id: &'static str, label: &'static str, group: &'static str, min: f64, max: f64, step: f64, unit: &'static str) -> Slider {
    Slider { id, label, group, min, max, step, decimals: 0, unit }
}

const fn slider(
    id: &'static str,
    label: &'static str,
    group: &'static str,
    lim: f64,
    step: f64,
    decimals: u8,
    unit: &'static str,
) -> Slider {
    Slider { id, label, group, min: -lim, max: lim, step, decimals, unit }
}

/// Every develop slider, in panel order. Zero is always untouched; all but Highlight roll-off, Pop,
/// Sheen, Mist and Halation (0…100) are centred on it. Blacks, Highlight roll-off and the purple/skin sliders are
/// process 2's (ADR 0019 addendum, stream AIEDIT): an edit using them renders with process 2 or later.
/// Pop and Sheen (local contrast through the subject mask, `presence`) are process 3's (stream POP),
/// Mist (a Black Pro-Mist filter on the whole frame, `mist`) process 4's (stream MIST), Halation
/// (CineStill's red fringe around the brightest lights, `halation`) process 5's (stream FILM), the
/// Face retouch (Wrinkles, Under-eyes: `retouch`, ADR 0032) process 6's.
pub const SLIDERS: &[Slider] = &[
    slider("angle", "Angle", "Straighten", 45.0, 0.1, 1, "°"),
    slider("exposure", "Exposure", "Light", 4.0, 0.05, 2, " EV"),
    slider("contrast", "Contrast", "Light", 100.0, 1.0, 0, ""),
    slider("highlights", "Highlights", "Light", 100.0, 1.0, 0, ""),
    slider("shadows", "Shadows", "Light", 100.0, 1.0, 0, ""),
    slider("blacks", "Blacks", "Light", 100.0, 1.0, 0, ""),
    range("rolloff", "Highlight roll-off", "Light", 0.0, 100.0, 1.0, ""),
    slider("hdr", "HDR", "Light", 100.0, 1.0, 0, ""),
    range("pop", "Pop", "Presence", 0.0, 100.0, 1.0, ""),
    range("sheen", "Sheen", "Presence", 0.0, 100.0, 1.0, ""),
    range("mist", "Mist", "Presence", 0.0, 100.0, 1.0, ""),
    range("halation", "Halation", "Presence", 0.0, 100.0, 1.0, ""),
    // Process 6's face retouch (`retouch`, ADR 0032): facial skin only.
    range("retouch", "Wrinkles", "Face retouch", 0.0, 100.0, 1.0, ""),
    range("retouch_eyes", "Under-eyes", "Face retouch", 0.0, 100.0, 1.0, ""),
    slider("temp", "Temperature", "Colour", 100.0, 1.0, 0, ""),
    slider("tint", "Tint", "Colour", 100.0, 1.0, 0, ""),
    slider("vibrance", "Vibrance", "Colour", 100.0, 1.0, 0, ""),
    slider("saturation", "Saturation", "Colour", 100.0, 1.0, 0, ""),
    slider("purple_sat", "Purple saturation", "Colour", 100.0, 1.0, 0, ""),
    slider("purple_lum", "Purple luminance", "Colour", 100.0, 1.0, 0, ""),
    slider("skin_lum", "Skin luminance", "Colour", 100.0, 1.0, 0, ""),
    slider("skin_sat", "Skin saturation", "Colour", 100.0, 1.0, 0, ""),
    slider("skin_hue", "Skin hue", "Colour", 100.0, 1.0, 0, ""),
    slider("vignette", "Amount", "Vignette", 100.0, 1.0, 0, ""),
    slider("vignette_mid", "Midpoint", "Vignette", 100.0, 1.0, 0, ""),
    slider("vignette_round", "Roundness", "Vignette", 100.0, 1.0, 0, ""),
    slider("vignette_feather", "Feather", "Vignette", 100.0, 1.0, 0, ""),
    range("vignette_highlights", "Highlights", "Vignette", 0.0, 100.0, 1.0, ""),
    // A merged set's (rawdev::merge): shown only for one, with its kind's (HDR, NR).
    slider("merge_highlights", "Amount", "Merge", 100.0, 1.0, 0, ""),
    slider("merge_shadows", "Shadows", "Merge", 100.0, 1.0, 0, ""),
    slider("merge_smooth", "Smoothness", "Merge", 100.0, 1.0, 0, ""),
    slider("merge_ghost", "Ghosting", "Merge", 100.0, 1.0, 0, ""),
];

/// The develop maths' tunable constants for one process version. A saved edit keeps the version it
/// was made with, so retuning the maths (a new row here, mirrored by `gldevelop.ts` through the
/// generated `PROCESSES`) never changes how an existing edit renders or exports (ADR 0001, 0019).
/// Never edit a row that has shipped: add one and bump [`PROCESS`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Process {
    pub version: u32,
    /// White balance gain per unit of Temperature / Tint (linear light).
    pub wb: f32,
    /// How far Highlights / Shadows at ±100 move display luminance.
    pub tone: f32,
    /// The grading tools (Blacks, Highlight roll-off, purple/skin, the subject mask) render: process 2 on.
    pub grade: bool,
    /// Highlight roll-off's knee (linear light): channels above it are compressed.
    pub knee: f32,
    /// Blacks act on tones below this linear luminance (channel mean), fully at black.
    pub floor: f32,
    /// Pop (process 3, `presence`): the blur's sigma as a share of the output's long edge (0: no Pop),
    /// the long edge of the grid the luminance is averaged on before blurring, and the gain at 100.
    pub pop_radius: f32,
    pub pop_grid: u32,
    pub pop_gain: f32,
    /// Sheen (process 3): long hair only (never faces or skin): strands in the dark-detail band lifted
    /// by up to `sheen_lift` EV at 100, then local contrast at a fine radius (as Pop's fields).
    pub sheen_radius: f32,
    pub sheen_grid: u32,
    pub sheen_gain: f32,
    pub sheen_lift: f32,
    /// Halo limit: a luminance difference from the local mean of `halo` counts half (d / (1 + |d| / halo)).
    pub halo: f32,
    /// Mist (process 4, `mist`): a Black Pro-Mist filter, in linear light on the developed picture.
    /// Micro-diffusion: luminance pulled toward its blur (sigma `mist_micro_radius` × the long edge, on
    /// a grid of `mist_micro_grid` cells) by up to `mist_micro` at 100, mid-tones most.
    pub mist_micro_radius: f32,
    pub mist_micro_grid: u32,
    pub mist_micro: f32,
    /// Halation: the light of pixels whose brightest channel is above `mist_knee` (linear), blurred at two radii (shares of the
    /// long edge, on a grid of `mist_glow_grid` cells) mixed `mist_near_share` : 1 − it, less a faint
    /// veil `mist_veil` (so the black room stays black), added × `mist_glow` at 100 (0: no Mist).
    pub mist_near_radius: f32,
    pub mist_far_radius: f32,
    pub mist_near_share: f32,
    pub mist_glow_grid: u32,
    pub mist_glow: f32,
    pub mist_knee: f32,
    pub mist_veil: f32,
    /// Highlight compression at 100: `v / (1 + mist_compress · v)` (linear).
    pub mist_compress: f32,
    /// Halation (process 5, `halation`): CineStill 800T's red-orange fringe, in linear light on the
    /// picture after Mist. What glows: `hi = clamp((max(Y, 0.8·max RGB) − halation_knee) / (1 − knee))²`,
    /// blurred at two radii (shares of the long edge, on a grid of `halation_grid` cells) mixed
    /// `halation_near_share` : 1 − it, less `halation_core × hi` (a fringe around the source, not
    /// over it), added × `halation_gain` at 100 in `halation_tint` (0 gain: no Halation).
    pub halation_knee: f32,
    pub halation_near_radius: f32,
    pub halation_far_radius: f32,
    pub halation_near_share: f32,
    pub halation_grid: u32,
    pub halation_core: f32,
    pub halation_gain: f32,
    pub halation_tint: [f32; 3],
    /// Face retouch (process 6, `retouch`, ADR 0032): the wrinkle band between two normalised blurs
    /// over the facial skin, at `retouch_fine` and `retouch_coarse` × the main face's width (0: no
    /// retouch), each on a grid giving about `retouch_cells` cells of sigma; taken back at 100 by
    /// `retouch_fill` where darker than its surroundings (creases), `retouch_flatten` where lighter,
    /// differences past `retouch_core` (display luminance) held by the coring.
    pub retouch_fine: f32,
    pub retouch_coarse: f32,
    pub retouch_cells: f32,
    pub retouch_fill: f32,
    pub retouch_flatten: f32,
    pub retouch_core: f32,
}

/// Process 1 and 2: no presence tools (nor Mist).
const NO_PRESENCE: Process = Process {
    version: 0,
    wb: 0.004,
    tone: 0.35,
    grade: false,
    knee: 0.55,
    floor: 0.02,
    pop_radius: 0.0,
    pop_grid: 0,
    pop_gain: 0.0,
    sheen_radius: 0.0,
    sheen_grid: 0,
    sheen_gain: 0.0,
    sheen_lift: 0.0,
    halo: 0.0,
    mist_micro_radius: 0.0,
    mist_micro_grid: 0,
    mist_micro: 0.0,
    mist_near_radius: 0.0,
    mist_far_radius: 0.0,
    mist_near_share: 0.0,
    mist_glow_grid: 0,
    mist_glow: 0.0,
    mist_knee: 0.0,
    mist_veil: 0.0,
    mist_compress: 0.0,
    halation_knee: 0.0,
    halation_near_radius: 0.0,
    halation_far_radius: 0.0,
    halation_near_share: 0.0,
    halation_grid: 0,
    halation_core: 0.0,
    halation_gain: 0.0,
    halation_tint: [0.0; 3],
    retouch_fine: 0.0,
    retouch_coarse: 0.0,
    retouch_cells: 0.0,
    retouch_fill: 0.0,
    retouch_flatten: 0.0,
    retouch_core: 0.0,
};

/// Every process version, oldest first (`version` = index + 1). Version 2 renders version 1's tools
/// exactly as version 1 did and adds the grading tools (`grade`), so an old edit taking up a new tool
/// can move to version 2 without changing what it already showed; version 3 adds Pop and Sheen the
/// same way, version 4 Mist, version 5 Halation, version 6 the Face retouch.
pub const PROCESSES: &[Process] = &[
    Process { version: 1, wb: 0.004, tone: 0.35, grade: false, knee: 0.55, floor: 0.02, ..NO_PRESENCE },
    Process { version: 2, wb: 0.004, tone: 0.35, grade: true, knee: 0.55, floor: 0.02, ..NO_PRESENCE },
    Process {
        version: 3,
        wb: 0.004,
        tone: 0.35,
        grade: true,
        knee: 0.55,
        floor: 0.02,
        pop_radius: 0.015,
        pop_grid: 256,
        pop_gain: 1.6,
        sheen_radius: 0.0035,
        sheen_grid: 1024,
        sheen_gain: 3.5,
        sheen_lift: 0.6,
        halo: 0.12,
        ..NO_PRESENCE
    },
    Process {
        version: 4,
        wb: 0.004,
        tone: 0.35,
        grade: true,
        knee: 0.55,
        floor: 0.02,
        pop_radius: 0.015,
        pop_grid: 256,
        pop_gain: 1.6,
        sheen_radius: 0.0035,
        sheen_grid: 1024,
        sheen_gain: 3.5,
        sheen_lift: 0.6,
        halo: 0.12,
        mist_micro_radius: 0.0018,
        mist_micro_grid: 2048,
        mist_micro: 0.75,
        mist_near_radius: 0.012,
        mist_far_radius: 0.035,
        mist_near_share: 0.6,
        mist_glow_grid: 256,
        mist_glow: 1.1,
        mist_knee: 0.5,
        mist_veil: 0.002,
        mist_compress: 0.25,
        ..NO_PRESENCE
    },
    Process {
        version: 5,
        wb: 0.004,
        tone: 0.35,
        grade: true,
        knee: 0.55,
        floor: 0.02,
        pop_radius: 0.015,
        pop_grid: 256,
        pop_gain: 1.6,
        sheen_radius: 0.0035,
        sheen_grid: 1024,
        sheen_gain: 3.5,
        sheen_lift: 0.6,
        halo: 0.12,
        mist_micro_radius: 0.0018,
        mist_micro_grid: 2048,
        mist_micro: 0.75,
        mist_near_radius: 0.012,
        mist_far_radius: 0.035,
        mist_near_share: 0.6,
        mist_glow_grid: 256,
        mist_glow: 1.1,
        mist_knee: 0.5,
        mist_veil: 0.002,
        mist_compress: 0.25,
        halation_knee: 0.5,
        halation_near_radius: 0.004,
        halation_far_radius: 0.014,
        halation_near_share: 0.55,
        halation_grid: 640,
        halation_core: 0.6,
        halation_gain: 6.0,
        halation_tint: [1.0, 0.30, 0.10],
        ..NO_PRESENCE
    },
    // Process 6: process 5 with the Face retouch (ADR 0032).
    Process {
        version: 6,
        wb: 0.004,
        tone: 0.35,
        grade: true,
        knee: 0.55,
        floor: 0.02,
        pop_radius: 0.015,
        pop_grid: 256,
        pop_gain: 1.6,
        sheen_radius: 0.0035,
        sheen_grid: 1024,
        sheen_gain: 3.5,
        sheen_lift: 0.6,
        halo: 0.12,
        mist_micro_radius: 0.0018,
        mist_micro_grid: 2048,
        mist_micro: 0.75,
        mist_near_radius: 0.012,
        mist_far_radius: 0.035,
        mist_near_share: 0.6,
        mist_glow_grid: 256,
        mist_glow: 1.1,
        mist_knee: 0.5,
        mist_veil: 0.002,
        mist_compress: 0.25,
        halation_knee: 0.5,
        halation_near_radius: 0.004,
        halation_far_radius: 0.014,
        halation_near_share: 0.55,
        halation_grid: 640,
        halation_core: 0.6,
        halation_gain: 6.0,
        halation_tint: [1.0, 0.30, 0.10],
        retouch_fine: 0.003,
        retouch_coarse: 0.025,
        retouch_cells: 4.0,
        retouch_fill: 1.0,
        retouch_flatten: 0.55,
        retouch_core: 0.1,
    },
];

/// The first process version with the grading tools.
pub const GRADE_PROCESS: u32 = 2;

/// The first process version with Pop and Sheen.
pub const PRESENCE_PROCESS: u32 = 3;

/// The first process version with Mist.
pub const MIST_PROCESS: u32 = 4;

/// The first process version with Halation.
pub const HALATION_PROCESS: u32 = 5;

/// The first process version with the Face retouch.
pub const RETOUCH_PROCESS: u32 = 6;

/// The process version new edits are made with.
pub const PROCESS: u32 = PROCESSES.len() as u32;

/// The constants of process `v` (an unknown newer one, e.g. from a newer copy over sync, renders as
/// the newest this build knows; 0 as the first).
pub fn process(v: u32) -> &'static Process {
    let i = (v.max(1) as usize).min(PROCESSES.len()) - 1;
    &PROCESSES[i]
}

/// Edits saved before process versions existed were made with the first.
fn first_process() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Edit {
    /// Straighten, degrees (positive = clockwise), −45…45.
    pub angle: f32,
    /// Crop as x, y, w, h (0…1) of the straightened, auto-filled frame.
    pub crop: Option<[f32; 4]>,
    /// Exposure in EV, −4…4.
    pub exposure: f32,
    /// −100…100 each.
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub temp: f32,
    pub tint: f32,
    pub vibrance: f32,
    pub saturation: f32,
    /// Quarter turns clockwise, 0–3 (the 90° rotate buttons), applied as the photo's orientation
    /// (`preview::turn`): straighten and crop act on the turned frame.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    #[specta(optional)]
    pub quarter: u8,
    /// Lens correction: automatic (default) or off (`crate::lens`, ADR 0016).
    #[specta(optional)]
    pub lens: crate::lens::LensMode,
    /// Dust spots taken out (sensor coordinates; `dust::remove`), before everything else: those
    /// "Remove dust" placed (`auto`, replaced when it runs again) and those placed by hand with the
    /// Spot tool (J5-11, `dust::hand`), which stay through Remove dust and Reset.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<crate::dust::Spot>,
    /// The develop process version this edit renders with ([`PROCESSES`]); new edits get [`PROCESS`],
    /// edits saved without one are version 1.
    #[serde(default = "first_process")]
    #[specta(optional)]
    pub process: u32,
    /// Process 2: pull (negative) or lift the darkest tones, −100…100 (Lightroom's Blacks2012).
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub blacks: f32,
    /// Process 2: compress highlights above a knee so light trails don't clip, 0…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub rolloff: f32,
    /// Process 2: purple/magenta saturation and luminance, −100…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub purple_sat: f32,
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub purple_lum: f32,
    /// Process 2: luminance of skin tones (orange hues with some saturation), −100…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub skin_lum: f32,
    /// Process 2: saturation of skin tones (Lightroom's Orange saturation, `grade::skin_tone`),
    /// −100…100. Zero changes nothing, so no process version of its own.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub skin_sat: f32,
    /// Process 2: hue of skin tones (Lightroom's Orange hue): negative turns them towards red, positive
    /// towards yellow, ±`grade::SKIN_HUE_DEG` at ±100. Zero changes nothing.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub skin_hue: f32,
    /// Process 2: the subject mask, in the coordinates of the cropped output (`grade::Mask`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub mask: Option<grade::Mask>,
    /// Process 3: local contrast at a large radius on luminance (Lightroom's Clarity), inside the
    /// subject mask (the whole frame without one), 0…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub pop: f32,
    /// Process 3: highlights on long hair (strands lifted, fine local contrast), inside the subject
    /// mask and never on faces (`Mask::faces`) or skin, 0…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub sheen: f32,
    /// Process 4: a Black Pro-Mist filter on the whole frame (`mist`): highlights bloom in their own
    /// colour, fine texture softens, blacks stay deep, 0…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub mist: f32,
    /// Process 5: CineStill-style halation (`halation`): a warm red-orange fringe around the brightest
    /// lights, never over skin, mid-tones or the blacks, 0…100.
    #[serde(skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub halation: f32,
    /// Process 6's Face retouch (`retouch`, ADR 0032), 0…100 each: wrinkles on facial skin softened
    /// (the mid band taken back, creases lifted; pores and features kept), and the same again under
    /// the eyes.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub retouch: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub retouch_eyes: f32,
    /// The facial-skin map placed in a render's output (`skin::resolve`): never saved.
    #[serde(skip)]
    #[specta(skip)]
    pub skin: Option<std::sync::Arc<skin::Placed>>,
    /// How much of the light above white an HDR rendition shows (ADR 0029), −100…100: 0 the default
    /// ([`hdr_stops`]), −100 none (SDR only), 100 twice the stops, up to [`HDR_MAX_STOPS`]. Never changes
    /// the SDR picture, so it needs no process version.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub hdr: f32,
    /// Vignette (`vignette`, Lightroom's Post-Crop Vignetting) on the cropped output, −100…100 each:
    /// Amount (below zero darkens the corners, above lightens them; zero is no vignette), Midpoint
    /// (where the falloff starts, 0 the default), Roundness (0 the frame's shape, 100 a circle, −100 a
    /// rounded rectangle), Feather (0 the default falloff, 100 the widest), Highlights (0…100: bright
    /// areas let through a darkening). LightCraft's maths (`craft-develop`). Default 0 changes nothing,
    /// so it needs no process version.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub vignette: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub vignette_mid: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub vignette_round: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub vignette_feather: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub vignette_highlights: f32,
    /// A merged set's sliders (`rawdev::merge::Params`, −100…100, 0 Shotseer's default): an HDR set's
    /// Highlights (how much of its range is rolled in) and Shadows, an NR set's Smoothness, and how
    /// strictly either leaves out what moved (Ghosting). They act on the merge, before the develop.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub merge_highlights: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub merge_shadows: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub merge_smooth: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub merge_ghost: f32,
    /// The base rendering the tools start from (stream UICLUB, ADR 0028): a raw developed from its
    /// sensor data and matched to the camera (the default), or the camera's own JPEG.
    #[serde(skip_serializing_if = "Profile::is_matched")]
    #[specta(optional)]
    pub profile: Profile,
}

/// The base rendering of a photo, before an edit's tools (ADR 0028). Only what the raw path gives
/// cleanly: a neutral (unmatched, scene-referred) rendering would need its own tone curve and cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// "Camera matched": a raw developed from its sensor data with the camera's colour and tone fitted
    /// per photo (`rawdev`, ADR 0023); a photo that isn't developed from raw is the camera's picture.
    #[default]
    Matched,
    /// "Camera JPEG": the camera's own picture (a RAW+JPEG twin, else the JPEG inside the RAW).
    CameraJpeg,
}

impl Profile {
    fn is_matched(&self) -> bool {
        *self == Profile::Matched
    }

    /// The pixels a render with this profile starts from, when `base` is asked for.
    pub fn base(self, base: Base) -> Base {
        if self == Profile::CameraJpeg { Base::Camera } else { base }
    }

    /// Its name in the panel.
    pub fn label(self) -> &'static str {
        match self {
            Profile::Matched => "Camera matched",
            Profile::CameraJpeg => "Camera JPEG",
        }
    }
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl Default for Edit {
    fn default() -> Edit {
        Edit {
            angle: 0.0,
            crop: None,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temp: 0.0,
            tint: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            quarter: 0,
            lens: crate::lens::LensMode::default(),
            spots: vec![],
            process: PROCESS,
            blacks: 0.0,
            rolloff: 0.0,
            purple_sat: 0.0,
            purple_lum: 0.0,
            skin_lum: 0.0,
            skin_sat: 0.0,
            skin_hue: 0.0,
            mask: None,
            pop: 0.0,
            sheen: 0.0,
            mist: 0.0,
            halation: 0.0,
            retouch: 0.0,
            retouch_eyes: 0.0,
            skin: None,
            hdr: 0.0,
            vignette: 0.0,
            vignette_mid: 0.0,
            vignette_round: 0.0,
            vignette_feather: 0.0,
            vignette_highlights: 0.0,
            merge_highlights: 0.0,
            merge_shadows: 0.0,
            merge_smooth: 0.0,
            merge_ghost: 0.0,
            profile: Profile::Matched,
        }
    }
}

impl Edit {
    /// Nothing changed (whatever process version it names).
    pub fn is_identity(&self) -> bool {
        Edit { process: PROCESS, ..self.clone() } == Edit::default()
    }

    /// The spots placed by hand (the Spot tool), in the edit's order.
    pub fn hand_spots(&self) -> impl Iterator<Item = &crate::dust::Spot> {
        self.spots.iter().filter(|s| !s.auto)
    }

    /// The spots "Remove dust" placed.
    pub fn auto_spots(&self) -> impl Iterator<Item = &crate::dust::Spot> {
        self.spots.iter().filter(|s| s.auto)
    }

    /// A slider's value by its [`Slider::id`].
    pub fn value(&self, id: &str) -> Option<f32> {
        Some(match id {
            "angle" => self.angle,
            "exposure" => self.exposure,
            "contrast" => self.contrast,
            "highlights" => self.highlights,
            "shadows" => self.shadows,
            "temp" => self.temp,
            "tint" => self.tint,
            "vibrance" => self.vibrance,
            "saturation" => self.saturation,
            "blacks" => self.blacks,
            "rolloff" => self.rolloff,
            "purple_sat" => self.purple_sat,
            "purple_lum" => self.purple_lum,
            "skin_lum" => self.skin_lum,
            "skin_sat" => self.skin_sat,
            "skin_hue" => self.skin_hue,
            "pop" => self.pop,
            "sheen" => self.sheen,
            "mist" => self.mist,
            "halation" => self.halation,
            "retouch" => self.retouch,
            "retouch_eyes" => self.retouch_eyes,
            "hdr" => self.hdr,
            "vignette" => self.vignette,
            "vignette_mid" => self.vignette_mid,
            "vignette_round" => self.vignette_round,
            "vignette_feather" => self.vignette_feather,
            "vignette_highlights" => self.vignette_highlights,
            "merge_highlights" => self.merge_highlights,
            "merge_shadows" => self.merge_shadows,
            "merge_smooth" => self.merge_smooth,
            "merge_ghost" => self.merge_ghost,
            _ => return None,
        })
    }

    fn value_mut(&mut self, id: &str) -> Option<&mut f32> {
        Some(match id {
            "angle" => &mut self.angle,
            "exposure" => &mut self.exposure,
            "contrast" => &mut self.contrast,
            "highlights" => &mut self.highlights,
            "shadows" => &mut self.shadows,
            "temp" => &mut self.temp,
            "tint" => &mut self.tint,
            "vibrance" => &mut self.vibrance,
            "saturation" => &mut self.saturation,
            "blacks" => &mut self.blacks,
            "rolloff" => &mut self.rolloff,
            "purple_sat" => &mut self.purple_sat,
            "purple_lum" => &mut self.purple_lum,
            "skin_lum" => &mut self.skin_lum,
            "skin_sat" => &mut self.skin_sat,
            "skin_hue" => &mut self.skin_hue,
            "pop" => &mut self.pop,
            "sheen" => &mut self.sheen,
            "mist" => &mut self.mist,
            "halation" => &mut self.halation,
            "retouch" => &mut self.retouch,
            "retouch_eyes" => &mut self.retouch_eyes,
            "hdr" => &mut self.hdr,
            "vignette" => &mut self.vignette,
            "vignette_mid" => &mut self.vignette_mid,
            "vignette_round" => &mut self.vignette_round,
            "vignette_feather" => &mut self.vignette_feather,
            "vignette_highlights" => &mut self.vignette_highlights,
            "merge_highlights" => &mut self.merge_highlights,
            "merge_shadows" => &mut self.merge_shadows,
            "merge_smooth" => &mut self.merge_smooth,
            "merge_ghost" => &mut self.merge_ghost,
            _ => return None,
        })
    }

    /// Every value in its range ([`SLIDERS`]), NaN/∞ → neutral, the crop inside the frame (or none),
    /// a known process version. Applied wherever edits come in (loaded, saved, received over sync),
    /// so a damaged or hostile edits.json can't ask the renderer for a 5 TB image.
    /// The pixels a render of this edit starts from when `base` is asked for: the camera's picture
    /// for the Camera JPEG profile, else `base` with the edit's Merge sliders (a merged set's).
    pub fn base(&self, base: Base) -> Base {
        match self.profile.base(base) {
            Base::Best => Base::Merged(crate::rawdev::merge::Params::of(self)),
            b => b,
        }
    }

    pub fn sanitize(&self) -> Edit {
        let mut e = self.clone();
        for s in SLIDERS {
            if let Some(v) = e.value_mut(s.id) {
                *v = if v.is_finite() { v.clamp(s.min as f32, s.max as f32) } else { 0.0 };
            }
        }
        e.crop = self.crop.and_then(clamp_crop);
        e.quarter = self.quarter % 4;
        e.spots = self.spots.iter().filter_map(crate::dust::Spot::sanitize).take(crate::dust::remove::MAX_SPOTS).collect();
        e.process = self.process.clamp(1, PROCESS);
        // A mask that darkens nothing still says where Pop and Sheen act, and carries the person
        // matte the skin sliders follow.
        e.mask = self.mask.as_ref().and_then(|m| m.sanitize_keep(e.keeps_flat_mask()));
        // A grading tool needs process 2, Pop or Sheen process 3, Mist process 4; each version renders
        // the earlier ones' tools the same, so moving up changes nothing the edit already showed.
        if e.uses_grade() && e.process < GRADE_PROCESS {
            e.process = GRADE_PROCESS;
        }
        if e.uses_presence() && e.process < PRESENCE_PROCESS {
            e.process = PRESENCE_PROCESS;
        }
        if e.mist != 0.0 && e.process < MIST_PROCESS {
            e.process = MIST_PROCESS;
        }
        if e.halation != 0.0 && e.process < HALATION_PROCESS {
            e.process = HALATION_PROCESS;
        }
        if e.uses_retouch() && e.process < RETOUCH_PROCESS {
            e.process = RETOUCH_PROCESS;
        }
        e
    }

    /// Any of process 2's grading tools set (Blacks, Highlight roll-off, purple/skin, the mask).
    pub fn uses_grade(&self) -> bool {
        self.blacks != 0.0
            || self.rolloff != 0.0
            || self.purple_sat != 0.0
            || self.purple_lum != 0.0
            || self.skin_lum != 0.0
            || self.skin_sat != 0.0
            || self.skin_hue != 0.0
            || self.mask.is_some()
    }

    /// The Face retouch set (process 6).
    pub fn uses_retouch(&self) -> bool {
        self.retouch != 0.0 || self.retouch_eyes != 0.0
    }

    /// Pop or Sheen set (process 3).
    pub fn uses_presence(&self) -> bool {
        self.pop != 0.0 || self.sheen != 0.0
    }

    /// Skin saturation or hue set: they follow the person matte the mask carries.
    pub fn uses_skin_tone(&self) -> bool {
        self.skin_sat != 0.0 || self.skin_hue != 0.0
    }

    /// A mask that darkens nothing still matters: Pop and Sheen act inside it, and the skin sliders
    /// follow its person matte (the Edit view's GPU keeps it too, so both draw the same).
    pub fn keeps_flat_mask(&self) -> bool {
        self.uses_presence() || self.uses_skin_tone()
    }

    /// The geometry half of the edit (straighten and crop): the owner's, never an agent's.
    pub fn geometry_of(&self) -> Geometry {
        let e = self.sanitize();
        Geometry { angle: e.angle, crop: e.crop }
    }
}

/// Straighten and crop: where the cropped output sits in the photo. A suggestion records the
/// geometry it was made for; a different one now makes it stale (`suggest`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Geometry {
    pub angle: f32,
    pub crop: Option<[f32; 4]>,
}

impl Geometry {
    /// The same within rounding (sliders store a few decimals).
    pub fn same(&self, o: &Geometry) -> bool {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        close(self.angle, o.angle)
            && match (self.crop, o.crop) {
                (None, None) => true,
                (Some(a), Some(b)) => a.iter().zip(b).all(|(x, y)| close(*x, y)),
                _ => false,
            }
    }

    /// A point of the cropped output (fractions of its width and height) → the upright photo
    /// (fractions of its width and height), for a photo `aspect` = width / height. As [`geometry`].
    pub fn to_source(&self, aspect: f32, u: f32, v: f32) -> (f32, f32) {
        let (w, h) = (aspect.max(1e-3), 1.0);
        let k = fill_scale(w, h, self.angle);
        let [cx, cy, cw, ch] = self.crop.and_then(clamp_crop).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let fx = (cx * w + u * cw * w - w / 2.0) / k;
        let fy = (cy * h + v * ch * h - h / 2.0) / k;
        let (sin, cos) = (-self.angle).to_radians().sin_cos();
        ((fx * cos - fy * sin + w / 2.0) / w, (fx * sin + fy * cos + h / 2.0) / h)
    }

    /// The inverse of [`Geometry::to_source`]: a point of the upright photo → the cropped output.
    pub fn from_source(&self, aspect: f32, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (aspect.max(1e-3), 1.0);
        let k = fill_scale(w, h, self.angle);
        let [cx, cy, cw, ch] = self.crop.and_then(clamp_crop).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (dx, dy) = (x * w - w / 2.0, y * h - h / 2.0);
        let (sin, cos) = (-self.angle).to_radians().sin_cos();
        // Un-rotate: R(-a)^-1 = R(a).
        let (fx, fy) = ((dx * cos + dy * sin) * k, (-dx * sin + dy * cos) * k);
        ((fx + w / 2.0 - cx * w) / (cw * w), (fy + h / 2.0 - cy * h) / (ch * h))
    }

    /// Pixels of the cropped output per pixel of the upright photo, and the output's long edge as a
    /// share of the photo's long edge (both for a photo `aspect` = width / height).
    pub fn scale(&self, aspect: f32) -> (f32, f32) {
        let (w, h) = (aspect.max(1e-3), 1.0f32);
        let k = fill_scale(w, h, self.angle);
        let [_, _, cw, ch] = self.crop.and_then(clamp_crop).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        (k, (cw * w).max(ch * h) / w.max(h))
    }
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

/// A crop (x, y, w, h as fractions of the frame) clamped inside the frame: x, y in 0…1, w, h > 0,
/// x + w ≤ 1, y + h ≤ 1. Not a number anywhere, or nothing left → no crop. Mirrored in
/// `app/frontend/src/lib/gldevelop.ts` (`clampCrop`).
pub fn clamp_crop(c: [f32; 4]) -> Option<[f32; 4]> {
    if c.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let x = c[0].clamp(0.0, 1.0);
    let y = c[1].clamp(0.0, 1.0);
    let w = c[2].min(1.0 - x);
    let h = c[3].min(1.0 - y);
    (w > 0.0 && h > 0.0).then_some([x, y, w, h])
}

/// Scale that makes a W×H image, rotated by `deg`, still fill a W×H frame (no empty corners).
pub(crate) fn fill_scale(w: f32, h: f32, deg: f32) -> f32 {
    let t = deg.abs().to_radians();
    let (c, s) = (t.cos(), t.sin());
    ((w * c + h * s) / w).max((w * s + h * c) / h)
}

/// Straighten + crop, by inverse mapping each output pixel (bilinear). Any layout ([`Px`]).
pub fn geometry<P: Px>(src: &Buf<P>, e: &Edit) -> Buf<P> {
    let (w, h) = (src.width() as f32, src.height() as f32);
    let e = &e.sanitize();
    if e.angle == 0.0 && e.crop.is_none() {
        return src.clone();
    }
    let k = fill_scale(w, h, e.angle);
    let [cx, cy, cw, ch] = e.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (ow, oh) = ((w * cw).round().max(1.0) as u32, (h * ch).round().max(1.0) as u32);
    let (sin, cos) = (-e.angle).to_radians().sin_cos();
    let n = P::CHANNEL_COUNT as usize;
    let mut out = Buf::<P>::new(ow, oh);
    let row_len = ow as usize * n;
    out.par_chunks_mut(row_len).enumerate().for_each(|(y, row)| {
        for x in 0..ow as usize {
            // Output pixel → frame coords (0..w, 0..h) → centred → un-zoom → un-rotate → source.
            let fx = cx * w + x as f32 + 0.5 - w / 2.0;
            let fy = cy * h + y as f32 + 0.5 - h / 2.0;
            let (fx, fy) = (fx / k, fy / k);
            let sx = fx * cos - fy * sin + w / 2.0 - 0.5;
            let sy = fx * sin + fy * cos + h / 2.0 - 0.5;
            bilinear(src, sx, sy, &mut row[x * n..x * n + n]);
        }
    });
    out
}

fn bilinear<P: Px>(img: &Buf<P>, x: f32, y: f32, o: &mut [u8]) {
    let n = P::CHANNEL_COUNT as usize;
    let (w, h) = (img.width() as i32, img.height() as i32);
    let raw = img.as_raw();
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (xa, xb) = (x0.clamp(0, w - 1) as usize, (x0 + 1).clamp(0, w - 1) as usize);
    let (ya, yb) = (y0.clamp(0, h - 1) as usize, (y0 + 1).clamp(0, h - 1) as usize);
    let stride = w as usize * n;
    let (ra, rb) = (&raw[ya * stride..], &raw[yb * stride..]);
    for (i, o) in o.iter_mut().enumerate() {
        let (a, b, c, d) = (ra[xa * n + i] as f32, ra[xb * n + i] as f32, rb[xa * n + i] as f32, rb[xb * n + i] as f32);
        let top = a + (b - a) * fx;
        let bot = c + (d - c) * fx;
        *o = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
    }
}

/// Tone and colour, per pixel, with the edit's process version. Works in linear light for
/// exposure/WB, display space for contrast.
pub fn tone(img: &mut RgbImage, e: &Edit) {
    // Sanitized: an edit taking up a grading tool renders with the process that has it.
    let e = e.sanitize();
    tone_with(img, &e, process(e.process));
}

/// [`tone`] with the given process constants (mirrored in `gldevelop.ts`).
pub fn tone_with(img: &mut RgbImage, e: &Edit, p: &Process) {
    tone_quantised(img, e, p, Quantise::Round);
}

/// How a render's floats become 8-bit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantise {
    /// The nearest code: what Shotseer shows (thumbnails, the Edit view's CPU preview).
    Round,
    /// Triangular-PDF dither of ±1 code (±0.5/255 TPDF) before rounding, seeded by the pixel's position
    /// so the same edit gives the same bytes: files that leave Shotseer (exports, Publish, Copy picture,
    /// `shotseer render`), where smooth dark gradients (the club look's −2.3 EV falloff) would band in
    /// 8-bit JPEG and again when a site recompresses them. Invisible: about 0.4 of a code per pixel.
    Dither,
}

impl Quantise {
    /// `v` (0…1, display space) as a code at pixel (`x`, `y`), channel `c`. Exact black and white stay
    /// exact, so the blacks never lift.
    #[inline]
    fn code(self, v: f32, x: u32, y: u32, c: u32) -> u8 {
        let v = v.clamp(0.0, 1.0) * 255.0;
        match self {
            Quantise::Round => v.round() as u8,
            Quantise::Dither if v <= 0.0 || v >= 255.0 => v as u8,
            Quantise::Dither => (v + tpdf(x, y, c)).round().clamp(0.0, 255.0) as u8,
        }
    }
}

/// Triangular-PDF noise in (−1, 1) for pixel (`x`, `y`), channel `c`: the sum of two uniform numbers
/// from a hash of the position (deterministic, no state, the same on every machine).
#[inline]
fn tpdf(x: u32, y: u32, c: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    // lowbias32 (Chris Wellons): every input bit moves every output bit.
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    let (a, b) = ((h & 0xFFFF) as f32, (h >> 16) as f32);
    (a + b) / 65535.0 - 1.0
}

/// [`tone_with`] with a chosen [`Quantise`]: the dither goes on the develop's own float → 8-bit
/// step, where the frame's gradients are made; Mist and Halation after it keep those codes wherever
/// they leave a pixel as it was (the blacks, the mid-tones away from the lights).
pub fn tone_quantised(img: &mut RgbImage, e: &Edit, p: &Process, q: Quantise) {
    tone_hdr(img, e, p, q, None);
}

/// The offset HDR gain maps add to both renditions' linear light (`(HDR + o) / (SDR + o)`): the
/// Ultra HDR / ISO 21496-1 default, so black pixels need no gain.
pub const HDR_OFFSET: f32 = 1.0 / 64.0;

/// The HDR rendition's white over SDR white: where its highlights end (`rawdev::fit::HDR_STOPS`).
pub const HDR_ROOM: f32 = 5.656_854;
/// The most an HDR rendition rises above SDR white at any HDR amount, in stops (Edit's HDR at +100 on
/// the brightest lights; the screens that show more are rare, and past this lights glare).
pub const HDR_MAX_STOPS: f32 = 4.0;

/// The HDR gain a pixel gets with the edit's HDR amount: the rendition's own `gain` (≥ 1) in stops,
/// times 1 + `hdr`/100, at most [`HDR_MAX_STOPS`]. 1 at −100.
pub fn hdr_gain(e: &Edit, gain: f32) -> f32 {
    let w = 1.0 + e.hdr.clamp(-100.0, 100.0) / 100.0;
    (gain.max(1.0).log2() * w).clamp(0.0, HDR_MAX_STOPS).exp2()
} // 2^2.5

/// [`tone_quantised`], and with the source's HDR gain plane (`plane`, the image's size: `rawdev`'s
/// codes, mapped through the same geometry) the HDR rendition's gain over the SDR one per output
/// pixel (ADR 0029): `(Y_hdr + o) / (Y_sdr + o)` in linear light ([`HDR_OFFSET`]), where the HDR
/// rendition is the same edit (exposure, white balance, the grade's linear steps, highlights and
/// shadows, contrast) on the source brightened by its plane and not clipped at white, and the SDR one
/// the same up to contrast, clipped. What comes after (Pop and Sheen, purple and skin, saturation,
/// Mist, Halation) is drawn into the SDR picture and carried into HDR by the gain. The SDR codes are
/// exactly [`tone_quantised`]'s. Mirrored in `gldevelop.ts` (mode 2).
pub fn tone_hdr(img: &mut RgbImage, e: &Edit, p: &Process, q: Quantise, plane: Option<&image::GrayImage>) -> Option<Vec<f32>> {
    let mut gains = tone_hdr_full(img, e, p, q, plane)?;
    if e.hdr != 0.0 {
        gains.par_iter_mut().for_each(|g| *g = hdr_gain(e, *g));
    }
    Some(gains)
}

/// [`tone_hdr`] at the default HDR amount.
fn tone_hdr_full(img: &mut RgbImage, e: &Edit, p: &Process, q: Quantise, plane: Option<&image::GrayImage>) -> Option<Vec<f32>> {
    let plane = plane.filter(|g| g.dimensions() == img.dimensions());
    let graded = p.grade && e.uses_grade();
    let presence = p.pop_radius > 0.0 && e.uses_presence();
    let misted = p.mist_glow > 0.0 && e.mist > 0.0;
    let halated = p.halation_gain > 0.0 && e.halation > 0.0;
    let retouched = p.retouch_coarse > 0.0 && e.uses_retouch() && e.skin.is_some();
    if e.exposure == 0.0
        && e.contrast == 0.0
        && e.highlights == 0.0
        && e.shadows == 0.0
        && e.temp == 0.0
        && e.tint == 0.0
        && e.vibrance == 0.0
        && e.saturation == 0.0
        && !graded
        && !presence
        && e.vignette == 0.0
    {
        // Retouch, Mist or Halation alone: the developed picture is the photo as it is.
        let gains = plane.map(|g| plain_gains(img, g));
        if retouched {
            retouch::apply(img, e, p);
        }
        if misted {
            mist::apply(img, e.mist, p);
        }
        if halated {
            halation::apply(img, e.halation, p);
        }
        return gains;
    }
    let gp = graded.then(|| grade::Grade::new(e, p, img.width(), img.height()));
    let vig = vignette::Vignette::new(e, img.width(), img.height());
    // A 3×256 → output LUT isn't enough (channels interact), so do it per pixel; it's cheap.
    let lin: Vec<f32> = (0..256).map(|v| srgb_to_lin(v as f32 / 255.0)).collect();
    let gain = 2f32.powf(e.exposure);
    let (wr, wg, wb) = (1.0 + p.wb * e.temp, 1.0 - p.wb * e.tint, 1.0 - p.wb * e.temp);
    let k = p.tone;
    let (hi, sh, con) = (e.highlights / 100.0, e.shadows / 100.0, e.contrast / 100.0);
    let (sat, vib) = (e.saturation / 100.0, e.vibrance / 100.0);
    // powf is most of the cost; tables are exact to well under one 8-bit step.
    const N: usize = 1 << 14;
    const RANGE: f32 = 4.0;
    let enc_t: Vec<f32> = (0..=N).map(|i| lin_to_srgb(i as f32 / N as f32 * RANGE)).collect();
    let dec_t: Vec<f32> = (0..=N).map(|i| srgb_to_lin(i as f32 / N as f32)).collect();
    let lookup = |t: &[f32], x: f32| {
        let f = x * N as f32;
        let i = (f as usize).min(N - 1);
        let w = f - i as f32;
        t[i] + (t[i + 1] - t[i]) * w
    };
    let enc = |v: f32| {
        if v <= 0.0 {
            0.0
        } else if v < RANGE {
            lookup(&enc_t, v / RANGE)
        } else {
            lin_to_srgb(v)
        }
    };
    let dec = |v: f32| lookup(&dec_t, v.clamp(0.0, 1.0));
    // Everything up to contrast, display space (the luminance Pop and Sheen work against); `hdr` the
    // HDR rendition with the source's gain there (None: the SDR rendition, as it always was).
    let base_g = |p: [u8; 3], x: f32, y: f32, hdr: Option<f32>| -> [f32; 3] {
        let boost = hdr.unwrap_or(1.0);
        let mut r = lin[p[0] as usize] * gain * wr * boost;
        let mut g = lin[p[1] as usize] * gain * wg * boost;
        let mut b = lin[p[2] as usize] * gain * wb * boost;
        // Process 2's grading in linear light: the subject mask, blacks, highlight roll-off.
        if let Some(gr) = &gp {
            [r, g, b] = gr.linear_in([r, g, b], x, y, if hdr.is_some() { HDR_ROOM } else { 1.0 });
        }
        // Highlights / shadows on luminance (in display space), applied as a ratio to keep hue. Above
        // white (HDR) the ratio at white: the light over it moves with white.
        let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-6);
        let l = if hdr.is_some() { l.min(1.0) } else { l };
        let ld = enc(l);
        let ws = (1.0 - ld / 0.5).clamp(0.0, 1.0).powi(2);
        let wh = ((ld - 0.5) / 0.5).clamp(0.0, 1.0).powi(2);
        let ld2 = (ld + sh * k * ws + hi * k * wh).clamp(0.0, 1.0);
        let ratio = dec(ld2) / l;
        r *= ratio;
        g *= ratio;
        b *= ratio;
        // To display space; contrast around mid-grey.
        let mut c = [enc(r), enc(g), enc(b)];
        if con != 0.0 {
            for v in c.iter_mut() {
                *v = (*v - 0.5) * (1.0 + con) + 0.5;
            }
        }
        c
    };
    let base = |p: [u8; 3], x: f32, y: f32| base_g(p, x, y, None);
    let rolls = graded && e.rolloff != 0.0;
    // The HDR gain at one pixel: the rendition on the brightened source (plane code `code`) against
    // the SDR one (`sdr`, clipped at white), luminance in linear light.
    let hdr_gain = |p: [u8; 3], x: f32, y: f32, code: u8, sdr: [f32; 3]| -> f32 {
        // Below the camera's knee and inside white the renditions differ only by the roll-off.
        let over = sdr.iter().any(|&v| v > 1.0);
        if code == 0 && !over && !rolls {
            return 1.0;
        }
        // sRGB decoding past white: a display value above 1 is light above SDR white.
        let lum = |c: [f32; 3]| 0.2126 * srgb_to_lin(c[0]) + 0.7152 * srgb_to_lin(c[1]) + 0.0722 * srgb_to_lin(c[2]);
        let ys = lum(sdr.map(|v| v.clamp(0.0, 1.0)));
        let h = base_g(p, x, y, Some(crate::rawdev::gain_of(code)));
        ((lum(h.map(|v| v.max(0.0))) + HDR_OFFSET) / (ys + HDR_OFFSET)).max(1.0)
    };
    let mut gains = plane.map(|_| vec![1f32; (img.width() * img.height()) as usize]);
    // Process 3: Pop and Sheen need the frame's blurred luminance first (`presence`).
    let row_len = img.width() as usize * 3;
    let pres = if presence {
        let src: &RgbImage = img;
        presence::Presence::new(e, p, img.width(), img.height(), |x, y| {
            presence::luma(base(src.get_pixel(x, y).0, x as f32 + 0.5, y as f32 + 0.5))
        })
    } else {
        None
    };
    let width = img.width() as usize;
    let mut gain_rows: Vec<Option<&mut [f32]>> = match gains.as_mut() {
        Some(g) => g.chunks_mut(width.max(1)).map(Some).collect(),
        None => (0..img.height()).map(|_| None).collect(),
    };
    img.par_chunks_mut(row_len.max(3)).zip(gain_rows.par_iter_mut()).enumerate().for_each(|(row, (chunk, grow))| {
        for (x, p) in chunk.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (fx, fy) = (x as f32 + 0.5, row as f32 + 0.5);
            let mut c = base(*p, fx, fy);
            if let (Some(pl), Some(grow)) = (plane, grow.as_deref_mut()) {
                grow[x] = hdr_gain(*p, fx, fy, pl.as_raw()[row * width + x], c);
            }
            // Process 3: local contrast on luminance through the subject mask, hue kept.
            if let Some(pr) = &pres {
                c = pr.apply(c, fx, fy);
            }
            // Process 2: purple/magenta and skin, hue kept (HSV), as the prototype grade.
            if let Some(gr) = &gp {
                c = gr.display(c, fx, fy);
            }
            // Vibrance boosts muted colours more; saturation boosts all.
            let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let mx = c[0].max(c[1]).max(c[2]);
            let mn = c[0].min(c[1]).min(c[2]);
            let s_now = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
            let amt = 1.0 + sat + vib * (1.0 - s_now);
            let mut o = c.map(|v| y + (v - y) * amt);
            // The vignette on the finished picture (before Mist and Halation), in linear light.
            if let Some(vg) = &vig {
                o = vg.apply(o, fx, fy);
            }
            for (i, v) in o.iter().enumerate() {
                p[i] = q.code(*v, x as u32, row as u32, i as u32);
            }
        }
    });
    // Process 6: the Face retouch on the developed picture (its blurs reach past their own pixel),
    // before the filters that act on the whole frame.
    if retouched {
        retouch::apply(img, e, p);
    }
    // Process 4: Mist, a filter over the developed picture (blooms reach past their own pixel).
    if misted {
        mist::apply(img, e.mist, p);
    }
    // Process 5: Halation, the film's red fringe around the brightest lights, after Mist.
    if halated {
        halation::apply(img, e.halation, p);
    }
    gains
}

/// The HDR gains of an unedited picture: each pixel's plane gain on its luminance in linear light.
fn plain_gains(img: &RgbImage, plane: &image::GrayImage) -> Vec<f32> {
    img.pixels()
        .zip(plane.as_raw())
        .map(|(p, &code)| {
            if code == 0 {
                return 1.0;
            }
            let y = 0.2126 * srgb_to_lin(p[0] as f32 / 255.0)
                + 0.7152 * srgb_to_lin(p[1] as f32 / 255.0)
                + 0.0722 * srgb_to_lin(p[2] as f32 / 255.0);
            ((y * crate::rawdev::gain_of(code) + HDR_OFFSET) / (y + HDR_OFFSET)).max(1.0)
        })
        .collect()
}

pub(crate) fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
pub(crate) fn lin_to_srgb(v: f32) -> f32 {
    let v = v.max(0.0);
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Take the edit's dust spots out of an upright image of a photo with EXIF `orientation`
/// (self-contained: the maths is `dust::remove`, mirrored in `gldust.ts`).
pub fn spots(img: &mut RgbImage, e: &Edit, orientation: u16) {
    crate::dust::remove::apply(img, &e.spots, orientation);
}

/// Which pixels a render starts from (ADR 0023).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    /// The best there is: the raw's sensor data developed (`rawdev`, when switched on and readable),
    /// else the camera's picture. Exports, Publish, Copy picture, the Edit view, `shotseer render`.
    Best,
    /// The camera's picture (a RAW's JPEG twin or embedded JPEG): fast, for edited thumbnails.
    Camera,
    /// [`Base::Best`] with a merged set's sliders (`rawdev::merge`; Best uses their defaults).
    Merged(crate::rawdev::merge::Params),
}

impl Base {
    /// Developed from the sensor data when it can be (Best, Merged).
    pub fn developed(self) -> bool {
        self != Base::Camera
    }

    fn merge(self) -> crate::rawdev::merge::Params {
        if let Base::Merged(p) = self { p } else { Default::default() }
    }
}

/// The file whose pixels develop renders for a photo: a raw developed from its sensor data is
/// itself; otherwise a RAW's camera JPEG beside it (a RAW+JPEG shot) when it's the same frame, else
/// the photo itself. The JPEG built into a RAW is the camera's picture too, but compressed far
/// harder (an A7 V: 1.1 MB inside the RAW against a 4.8 MB Fine JPEG, both 7008×4672), so without
/// raw develop, exports, Copy picture and edited tiles take the Fine one. Same frame = the same
/// upright aspect as the RAW's built-in picture (within 0.5%), so crops, spots and masks, which are
/// fractions of the frame, land in the same place; a JPEG the camera cut to another aspect (16:9,
/// 1:1) is passed over.
/// Bumped whenever the develop maths change what a saved edit renders to (not for new tools, which
/// change the edit): publishing keys renders by it, so `upload --replace` re-sends what now looks
/// different. 2: Sheen only against a dark backdrop. 3: renders that leave Shotseer are sized before
/// they're developed and dithered ([`Quantise::Dither`]). 4: a raw's coloured lights the camera
/// clipped keep their colour (`rawdev::fit::Model::apply`, ADR 0023). 5: a `people` lift is whole, with
/// no edge the photo doesn't have, and adapts to how bright each person already is (`people::selected`,
/// `matte::tame`, ADR 0027). 6: the crowd starts past a gradual change of hue too, and a hand in a
/// subject's makes a partner (stream CROWDBLUR, ADR 0027 addendum).
pub const RENDER_VERSION: u32 = 6;

pub fn pixels_of(path: &Path) -> std::borrow::Cow<'_, Path> {
    pixels_for(path, Base::Best)
}

/// [`pixels_of`] for a chosen [`Base`].
pub fn pixels_for(path: &Path, base: Base) -> std::borrow::Cow<'_, Path> {
    use std::borrow::Cow;
    if base.developed() && crate::rawdev::develops(path) {
        return Cow::Borrowed(path);
    }
    let Some(twin) = crate::publish::gather::jpeg_twin(path) else { return Cow::Borrowed(path) };
    let aspect = |p: &Path| export::source_size(p).map(|(w, h)| w as f32 / h.max(1) as f32);
    match (aspect(path), aspect(&twin)) {
        (Some(a), Some(b)) if (a / b - 1.0).abs() < 0.005 => Cow::Owned(twin),
        _ => Cow::Borrowed(path),
    }
}

/// Decoded pixels a render starts from: as stored, with their EXIF orientation, and whether they
/// are shotseer's raw develop (the lens correction differs: `lens::correction`).
#[derive(Debug, Clone)]
pub struct Decoded {
    pub image: RgbImage,
    pub orientation: u16,
    pub developed: bool,
    /// The raw develop's HDR gain plane (ADR 0029), the image's size; None for other pictures.
    pub gain: Option<image::GrayImage>,
}

/// Render an edit on a photo at most `max` px on the long edge.
pub fn render(path: &Path, e: &Edit, max: u32) -> Option<RgbImage> {
    render_from(path, e, max, Base::Best)
}

/// [`render`] from a chosen [`Base`].
pub fn render_from(path: &Path, e: &Edit, max: u32, base: Base) -> Option<RgbImage> {
    let d = decode_base(path, max, e.base(base))?;
    Some(render_decoded(path, d, e))
}

/// The pixels [`render`] starts from (see [`pixels_of`]), at most `max` px. Callers that render one
/// photo many times (the Edit preview) keep this and call [`render_decoded`].
pub fn decode_for_render(path: &Path, max: u32) -> Option<Decoded> {
    decode_base(path, max, Base::Best)
}

/// [`decode_for_render`] from a chosen [`Base`]: a raw's sensor data developed (falling back to the
/// camera's picture when it can't be), or the camera's picture.
pub fn decode_base(path: &Path, max: u32, base: Base) -> Option<Decoded> {
    // An HDR HEIF (Sony's HLG stills) brings its own gain plane, as a raw develop does (`heif`).
    if crate::preview::is_heif(path)
        && let Some(h) = crate::heif::decode(path, max)
    {
        return Some(Decoded { image: h.image, orientation: 1, developed: false, gain: h.gain });
    }
    // A frame of a set the camera shot to be merged: the set merged (`rawdev::merge`).
    if base.developed()
        && crate::rawdev::develops(path)
        && let Some(set) = crate::rawdev::merge::set_of(path)
        && let Some((image, gain)) = crate::rawdev::develop_merged(&set, base.merge(), max)
    {
        let orientation = crate::media::read_meta(path).map(|m| m.orientation).unwrap_or(1);
        return Some(Decoded { image, orientation, developed: true, gain: Some(gain) });
    }
    if base.developed()
        && let Some((image, gain)) = crate::rawdev::develop_planes(path, max)
    {
        let orientation = crate::media::read_meta(path).map(|m| m.orientation).unwrap_or(1);
        return Some(Decoded { image, orientation, developed: true, gain: Some(gain) });
    }
    let (image, orientation) = crate::preview::decode_unoriented(&pixels_for(path, Base::Camera), max, max)?;
    Some(Decoded { image, orientation, developed: false, gain: None })
}

/// [`render`] from already decoded pixels: the one render path, so the Edit preview and exports
/// can't drift apart.
pub fn render_decoded(path: &Path, d: Decoded, e: &Edit) -> RgbImage {
    render_decoded_to(path, d, e, None, false).0
}

/// An SDR render and, when its source had one, the HDR rendition's gain over it per pixel (ADR 0029:
/// [`tone_hdr`]), the picture's size.
pub struct Hdr {
    pub image: RgbImage,
    pub gain: Option<Vec<f32>>,
}

/// [`render_decoded`], brought to an output `(size, quantise)` before it is developed: the develop's
/// float → 8-bit step is then the last one, so its dither ([`Quantise::Dither`]) reaches the file
/// (resizing after it would average the dither away and round again). Mist, Halation, Pop and Sheen
/// are sized as shares of the output's long edge, so where the resize happens doesn't change them.
fn render_decoded_to(path: &Path, d: Decoded, e: &Edit, to: Option<(&export::Size, Quantise)>, hdr: bool) -> (RgbImage, Option<Vec<f32>>) {
    // Face keep-outs kept in the upright photo, and a people mask's matte, mapped into this render's
    // output (`keepout`, `matte`).
    let (sw, sh) = d.image.dimensions();
    let upright = if (5..=8).contains(&d.orientation) { sh as f32 / sw.max(1) as f32 } else { sw as f32 / sh.max(1) as f32 };
    let e = &skin::resolve(path, &matte::resolve(path, &keepout::resolve(e, upright), upright), upright);
    let o = crate::preview::turn(d.orientation, e.quarter % 4);
    let at = frame::Placement { path, orientation: o, edit: e, developed: d.developed };
    // The HDR gain plane only for a sized render that asks for it (ADR 0029).
    let layers = frame::Layers { picture: d.image, gain: d.gain.filter(|_| hdr && to.is_some()) }.place(&at);
    let g = e.sanitize();
    let Some((size, q)) = to else {
        let mut out = layers.picture;
        tone(&mut out, e);
        return (out, None);
    };
    let (w, h) = size.fit(layers.picture.width(), layers.picture.height());
    let frame::Layers { picture: mut out, gain } = layers.resize(w, h);
    let gains = tone_hdr(&mut out, &g, process(g.process), q, gain.as_ref());
    (out, gains)
}

/// The largest image [`render`] is asked for (a full-size export).
pub const FULL: u32 = 16384;

/// Render an edit at an export size: the source is decoded large enough that the **cropped** frame
/// still has the size's pixels (a 2048 px export of a 50% crop decodes ~4096 px), then the cropped
/// frame is resized to the size (Lanczos3; never enlarged) and developed. Sizes act on the cropped
/// output, never the source (J5-01). Exports, Publish's rendered JPEGs, Copy picture and `shotseer
/// render` come through here: dithered ([`Quantise::Dither`]), as files that leave Shotseer.
pub fn render_sized(path: &Path, e: &Edit, size: &export::Size) -> Option<RgbImage> {
    render_sized_as(path, e, size, Base::Best, Quantise::Dither)
}

/// [`render_sized`] from a chosen [`Base`], rounded (edited thumbnails: the camera's picture).
pub fn render_sized_from(path: &Path, e: &Edit, size: &export::Size, base: Base) -> Option<RgbImage> {
    render_sized_as(path, e, size, base, Quantise::Round)
}

fn render_sized_as(path: &Path, e: &Edit, size: &export::Size, base: Base, q: Quantise) -> Option<RgbImage> {
    let g = e.sanitize();
    let d = decode_base(path, decode_size(&g, size), g.base(base))?;
    Some(render_decoded_to(path, d, &g, Some((size, q)), false).0)
}

/// [`render_sized`] with the HDR rendition's gain (ADR 0029): None in [`Hdr::gain`] when the photo
/// isn't developed from its raw (the camera's picture holds nothing above white).
pub fn render_sized_hdr(path: &Path, e: &Edit, size: &export::Size) -> Option<Hdr> {
    let g = e.sanitize();
    let d = decode_base(path, decode_size(&g, size), g.base(Base::Best))?;
    let (image, gain) = render_decoded_to(path, d, &g, Some((size, Quantise::Dither)), true);
    Some(Hdr { image, gain })
}

/// How large [`render_sized`] decodes the source for an edit at an export size: enough that the
/// **cropped** frame still has the size's pixels. A raw develops at half size when this fits it
/// (`rawdev::half_serves` allows for the margin added here).
pub fn decode_size(e: &Edit, size: &export::Size) -> u32 {
    let [_, _, cw, ch] = e.sanitize().crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    match size.long_edge() {
        None => FULL,
        // The output's long side is at least decode × min(cw, ch) (whichever side of the frame is long);
        // a little more, so the final resize sets the exact size rather than the decoder's rounding.
        Some(n) => ((n as f32 / cw.min(ch) * 1.02).ceil() as u32 + 4).clamp(1, FULL),
    }
}

/// The rotation that levels a photo, when one is found with confidence (`horizon::level_photo`).
pub fn auto_straighten(path: &Path) -> Option<f32> {
    crate::horizon::level_photo(path).and_then(|l| l.angle)
}

// ---------- storage ----------

pub fn edits_path(library: &Path) -> PathBuf {
    library.join(crate::library::STATE_DIR).join("edits.json")
}

pub fn load_edits(library: &Path) -> HashMap<String, Edit> {
    let all: HashMap<String, Edit> =
        std::fs::read(edits_path(library)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.into_iter().map(|(k, e)| (k, e.sanitize())).collect()
}

/// The file a photo's edit is kept under: a shot is one photo, so a RAW+JPEG pair's edit belongs to
/// the RAW (marks are keyed the same way, and Lightroom reads the RAW's sidecar), whichever file the
/// editor showed. Anything else is its own key.
pub fn edit_key(file: &Path) -> PathBuf {
    if crate::media::classify(file) == Some(crate::media::Kind::Jpeg)
        && let Some(raw) = siblings(file).into_iter().find(|p| crate::media::classify(p) == Some(crate::media::Kind::Raw))
    {
        return raw;
    }
    file.to_path_buf()
}

/// Other files in the same folder with the same stem (any case).
fn siblings(file: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (file.parent(), file.file_stem().map(|s| s.to_string_lossy().to_lowercase())) else { return vec![] };
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p != file && p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == stem))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// A photo's edit from a loaded edits map: under its shot's key, else (edits saved before keys
/// followed the shot) under the pair's other file.
pub fn edit_in(edits: &HashMap<String, Edit>, root: &Path, file: &Path) -> Option<Edit> {
    let rel = |p: &Path| p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/"));
    let key = edit_key(file);
    if let Some(e) = rel(&key).and_then(|r| edits.get(&r)) {
        return Some(e.clone());
    }
    let mut others = vec![file.to_path_buf()];
    if crate::media::classify(&key) == Some(crate::media::Kind::Raw) {
        others.extend(siblings(&key).into_iter().filter(|p| crate::media::classify(p) == Some(crate::media::Kind::Jpeg)));
    }
    others.iter().filter_map(|p| rel(p)).find_map(|r| edits.get(&r).cloned())
}

/// Save a photo's edit (under its shot's key) and note it in the photo's history. Returns what
/// changed, in words ("Exposure +0.70 EV"), for undo labels.
pub fn save_edit(file: &Path, e: &Edit) -> Result<String> {
    let e = &e.sanitize();
    let root = crate::library::root_of(file).context("not in a shotseer library")?;
    let key = edit_key(file);
    let rel = key.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let mut all = load_edits(&root);
    let was = edit_in(&all, &root, file).unwrap_or_default();
    // Output-frame keep-outs (`Mask::faces`) move into the upright photo through the geometry they
    // were placed in: the saved edit's when they are its own, carried over unchanged, else this one's.
    let e = &if keepout::needs_migration(e) {
        let made_in = if was.mask.as_ref().map(|m| &m.faces) == e.mask.as_ref().map(|m| &m.faces) { &was } else { e };
        match subjects::aspect_of(&key) {
            Some(a) => keepout::migrate_from(e, made_in, a).sanitize(),
            None => e.clone(),
        }
    } else {
        e.clone()
    };
    // An edit saved under the pair's JPEG before (library data: moved to the shot's key, never lost).
    let mut moved: Vec<String> = vec![];
    if key != file
        && let Ok(r) = file.strip_prefix(&root)
    {
        let old = r.to_string_lossy().replace('\\', "/");
        if all.remove(&old).is_some() {
            moved.push(old);
        }
    }
    if e.is_identity() {
        all.remove(&rel);
    } else {
        all.insert(rel.clone(), e.clone());
    }
    crate::photo_state::save(&edits_path(&root), &serde_json::to_vec_pretty(&all)?)?;
    crate::records::touch(&root, &rel, crate::records::EDITS)?;
    for old in &moved {
        crate::records::touch(&root, old, crate::records::EDITS)?;
    }
    // In words against the saved edit as read (its keep-outs moved too), so a move alone says nothing.
    let what = history::record(&root, &rel, &keepout::migrate_for(&key, was), e, chrono::Utc::now().timestamp())?;
    crate::xmp::after_change(&key, crate::xmp::Force { develop: true, ..Default::default() });
    if let Some(f) = ON_SAVED.get() {
        // An identity edit falls back to Lightroom's read-back, as everything that renders does.
        f(&key, effective_stamp(&all, &root, &key, None).as_deref());
    }
    Ok(what)
}

/// A photo's edit history, newest last (`history`).
pub fn history_of(file: &Path) -> Vec<history::Step> {
    let Some(root) = crate::library::root_of(file) else { return vec![] };
    let key = edit_key(file);
    key.strip_prefix(&root).map(|r| history::steps(&root, &r.to_string_lossy().replace('\\', "/"))).unwrap_or_default()
}

/// A photo's saved edit (its old output-frame keep-outs moved into the upright photo: `keepout`).
pub fn edit_for(file: &Path) -> Edit {
    crate::library::root_of(file)
        .and_then(|root| edit_in(&load_edits(&root), &root, file))
        .map(|e| keepout::migrate_for(&edit_key(file), e))
        .unwrap_or_default()
}

/// Where the develop panel's starting settings come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EditSource {
    /// Shotseer's own saved edit.
    Shotseer,
    /// Lightroom's develop settings read back from the sidecar (ADR 0019): not saved until the user edits.
    Lightroom,
    None,
}

/// The develop panel's starting point: the shot's saved edit, else (ADR 0019) Lightroom's basic tone,
/// white balance and crop read back from its sidecar (`xmp::lightroom_edit_for`). Reads only: Lightroom's
/// values become Shotseer's edit (and go back to the sidecar) only when the user changes something.
/// With what Lightroom set that couldn't be carried, in words.
pub fn initial_edit(file: &Path) -> (Edit, EditSource, Vec<String>) {
    let root = crate::library::root_of(file);
    if let Some(e) = root.as_ref().and_then(|root| edit_in(&load_edits(root), root, file)) {
        return (keepout::migrate_for(&edit_key(file), e), EditSource::Shotseer, vec![]);
    }
    match crate::xmp::lightroom_edit_for(&edit_key(file)) {
        Some(l) => (l.edit, EditSource::Lightroom, l.not_carried),
        None => (Edit::default(), EditSource::None, vec![]),
    }
}

/// The edit a photo is shown, copied, shared, published and exported with: one rule everywhere
/// (exports, Publish, Copy picture, thumbnails, the develop panel). Shotseer's saved edit, else
/// Lightroom's develop settings read back from the sidecar (ADR 0019; approximate: see
/// [`initial_edit`]'s list of what couldn't be carried), else none.
pub fn effective_edit(file: &Path) -> Edit {
    initial_edit(file).0
}

/// What Lightroom set that a render of `file` leaves out, in one sentence for an export's result
/// ("Lightroom's edit (approximate): white balance (5200 K, tint 4): …"); None when Shotseer's own
/// edit (or no edit) is used, or Lightroom's carried over whole.
pub fn approximate_note(source: EditSource, not_carried: &[String]) -> Option<String> {
    (source == EditSource::Lightroom && !not_carried.is_empty())
        .then(|| format!("Lightroom's edit (approximate), not carried: {}", not_carried.join("; ")))
}

/// Bumped when what an edited thumbnail looks like changes without the edit changing (the render
/// path, its sizes or encoding): every [`stamp`] moves, so old cached renders are never served.
const RENDER: u32 = 1;

/// A short fingerprint of how an edit renders (the edit with its process version, and [`RENDER`]):
/// the edited thumbnails' cache key and the `e=` of their URLs. None for an edit that changes nothing.
pub fn stamp(e: &Edit) -> Option<String> {
    let e = e.sanitize();
    if e.is_identity() {
        return None;
    }
    let json = serde_json::to_vec(&e).ok()?;
    let mut h = blake3::Hasher::new();
    h.update(&RENDER.to_le_bytes());
    h.update(&json);
    Some(h.finalize().to_hex()[..16].to_string())
}

/// The [`stamp`] of a photo's effective edit, cheaply enough for every tile of a grid (no decoding):
/// Shotseer's edit (from a loaded `edits` map) by its own stamp; else, when the shot's sidecar holds
/// Lightroom develop settings Shotseer reads back, a stamp of that sidecar's text (any change to it
/// moves the stamp, so a Lightroom edit made since is drawn again). `names`: the photo's folder
/// listing when the caller has it (a day's grid lists each folder once).
pub fn effective_stamp(edits: &HashMap<String, Edit>, root: &Path, file: &Path, names: Option<&[String]>) -> Option<String> {
    if let Some(e) = edit_in(edits, root, file) {
        return stamp(&e);
    }
    let key = edit_key(file);
    let listed;
    let names = match names {
        Some(n) => n,
        None => {
            listed = crate::xmp::folder_names(key.parent()?);
            &listed
        }
    };
    let crate::xmp::Target::Sidecar(sidecar, _) = crate::xmp::target_in(&key, names) else { return None };
    let xml = std::fs::read_to_string(sidecar).ok()?;
    // Cheap first: a sidecar without develop settings (most of Shotseer's own) isn't parsed.
    if !xml.contains("crs:") && !xml.contains("camera-raw-settings") {
        return None;
    }
    let l = crate::xmp::lightroom_edit(&xml, None)?;
    // Without the frame a crop can't be placed (it's listed as not carried): that still counts as an edit.
    if l.edit.is_identity() && l.not_carried.is_empty() {
        return None;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"lightroom\0");
    h.update(&RENDER.to_le_bytes());
    h.update(&PROCESS.to_le_bytes());
    h.update(xml.as_bytes());
    Some(h.finalize().to_hex()[..16].to_string())
}

/// [`effective_stamp`] for one photo, loading what it needs.
pub fn effective_stamp_of(file: &Path) -> Option<String> {
    match crate::library::root_of(file) {
        Some(root) => effective_stamp(&load_edits(&root), &root, file, None),
        None => effective_stamp(&HashMap::new(), Path::new(""), file, None),
    }
}

/// Told after each saved edit (the app emits `edit-saved`, so tiles redraw with the new edit): the
/// shot's key file ([`edit_key`]) and its new [`stamp`].
type OnSaved = dyn Fn(&Path, Option<&str>) + Send + Sync;
static ON_SAVED: crate::util::Hook<OnSaved> = crate::util::Hook::new();

/// Install the [`ON_SAVED`] callback (the first one counts).
pub fn on_saved(f: impl Fn(&Path, Option<&str>) + Send + Sync + 'static) {
    ON_SAVED.set(Box::new(f));
}

#[cfg(test)]
mod tests {
    /// A quarter turn renders the photo turned (portrait from landscape), the crop a share of the turned
    /// frame, and the export plan says the turned size.
    #[test]
    fn a_quarter_turn_renders_turned_and_crops_the_turned_frame() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        // Left half dark, right half light.
        let img = RgbImage::from_fn(300, 200, |x, _| if x < 150 { image::Rgb([20, 20, 20]) } else { image::Rgb([230, 230, 230]) });
        std::fs::write(&p, crate::preview::encode_jpeg(&img, 95).unwrap()).unwrap();
        let right = Edit { quarter: 1, ..Default::default() };
        let out = render(&p, &right, FULL).unwrap();
        assert_eq!(out.dimensions(), (200, 300));
        assert!(out.get_pixel(100, 30)[0] < 60 && out.get_pixel(100, 270)[0] > 200, "turned right: the left half is on top");
        let left = Edit { quarter: 3, ..Default::default() };
        assert!(render(&p, &left, FULL).unwrap().get_pixel(100, 30)[0] > 200, "turned left: the right half is on top");
        let top = Edit { quarter: 1, crop: Some([0.0, 0.0, 1.0, 0.5]), ..Default::default() };
        let out = render(&p, &top, FULL).unwrap();
        assert_eq!(out.dimensions(), (200, 150));
        assert!(out.pixels().all(|px| px[0] < 60), "the crop is a share of the turned frame");
        assert_eq!(export::planned_size(&p, &right, &export::Size::Full), Some((200, 300)));
        assert_eq!(history::describe(&Edit::default(), &right), "Rotate right");
        assert_eq!(history::describe(&Edit { quarter: 2, ..Default::default() }, &right), "Rotate left");
    }

    /// A RAW+JPEG shot renders from the camera's Fine JPEG beside the RAW (the RAW's built-in one is
    /// compressed far harder); a JPEG cut to another aspect is passed over, since edits are fractions
    /// of the frame.
    #[test]
    fn a_raw_renders_from_its_jpeg_twin_when_it_is_the_same_frame() {
        let d = tempfile::tempdir().unwrap();
        let built_in = crate::preview::encode_jpeg(&RgbImage::from_pixel(600, 400, image::Rgb([90, 90, 90])), 60).unwrap();
        let raw = d.path().join("DSC00941.ARW");
        std::fs::write(&raw, crate::testkit::raw_bytes("2026:11:29 22:00:00", Some(&built_in), b"raw")).unwrap();
        let twin = d.path().join("DSC00941.JPG");
        let fine = |w, h| crate::preview::encode_jpeg(&RgbImage::from_pixel(w, h, image::Rgb([200, 40, 40])), 95).unwrap();

        std::fs::write(&twin, fine(1200, 800)).unwrap();
        assert_eq!(&*pixels_of(&raw), twin.as_path());
        let out = render(&raw, &Edit::default(), FULL).unwrap();
        assert_eq!(out.dimensions(), (1200, 800), "the Fine JPEG's pixels");
        assert!(out.get_pixel(600, 400)[0] > 150, "its colour, not the built-in picture's: {:?}", out.get_pixel(600, 400));
        assert_eq!(export::planned_size(&raw, &Edit::default(), &export::Size::Full), Some((1200, 800)));

        std::fs::write(&twin, fine(1280, 720)).unwrap();
        assert_eq!(&*pixels_of(&raw), raw.as_path(), "a 16:9 JPEG of a 3:2 RAW isn't the same frame");
        assert_eq!(render(&raw, &Edit::default(), FULL).unwrap().dimensions(), (600, 400));

        std::fs::remove_file(&twin).unwrap();
        assert_eq!(&*pixels_of(&raw), raw.as_path());
        assert_eq!(&*pixels_of(&d.path().join("DSC00941.JPG")), d.path().join("DSC00941.JPG").as_path());
    }

    /// The direction convention everything else relies on (Straighten tool, Lightroom import):
    /// a line that runs down to the right at t degrees on screen is levelled by angle = -t.
    #[test]
    fn positive_angle_rotates_clockwise_and_levels_upward_lines() {
        let (w, h) = (400u32, 300u32);
        let t = 5f32;
        let mut img = RgbImage::from_pixel(w, h, image::Rgb([0, 0, 0]));
        for x in 0..w {
            let y = (h as f32 / 2.0 + (x as f32 - w as f32 / 2.0) * t.to_radians().tan()).round() as i32;
            for dy in -1..=1 {
                if let Some(p) = img.get_pixel_mut_checked(x, (y + dy) as u32) {
                    *p = image::Rgb([255, 255, 255]);
                }
            }
        }
        let row_of = |im: &RgbImage, x: u32| (0..im.height()).max_by_key(|&y| im.get_pixel(x, y)[0]).unwrap() as i32;
        let tilt = |a: f32| {
            let o = geometry(&img, &Edit { angle: a, ..Default::default() });
            (row_of(&o, o.width() * 3 / 4) - row_of(&o, o.width() / 4)).abs()
        };
        assert!(tilt(-t) <= 1, "angle -t levels it (left {}, right {})", tilt(-t), tilt(t));
        assert!(tilt(t) > 10);
    }

    use super::*;
    #[test]
    fn identity_is_untouched_and_fill_scale_is_sane() {
        let img = RgbImage::from_fn(30, 20, |x, y| image::Rgb([x as u8 * 8, y as u8 * 12, 128]));
        let e = Edit::default();
        let mut out = geometry(&img, &e);
        tone(&mut out, &e);
        assert_eq!(out, img);
        assert!((fill_scale(3.0, 2.0, 0.0) - 1.0).abs() < 1e-6);
        assert!(fill_scale(3.0, 2.0, 5.0) > 1.0);
        let crop = Edit { crop: Some([0.25, 0.25, 0.5, 0.5]), ..Default::default() };
        assert_eq!(geometry(&img, &crop).dimensions(), (15, 10));
        let bright = Edit { exposure: 1.0, ..Default::default() };
        let mut b = img.clone();
        tone(&mut b, &bright);
        assert!(b.get_pixel(5, 5)[0] >= img.get_pixel(5, 5)[0]);
    }

    /// A photo's tone edit as process version 1 renders it, sampled: frozen. If this fails, the
    /// maths of a shipped version changed: put the old maths back and add a new process version.
    const V1_GOLDEN: [[u8; 3]; 6] = [[0, 0, 0], [13, 253, 92], [170, 150, 123], [255, 7, 132], [255, 255, 231], [94, 125, 80]];

    fn tone_sample(e: &Edit, table: &[Process]) -> Vec<[u8; 3]> {
        let src = RgbImage::from_fn(64, 48, |x, y| image::Rgb([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8]));
        let mut img = src.clone();
        let i = (e.process.max(1) as usize).min(table.len()) - 1;
        tone_with(&mut img, e, &table[i]);
        [(0, 0), (10, 40), (32, 24), (50, 5), (63, 47), (20, 20)].iter().map(|&(x, y)| img.get_pixel(x, y).0).collect()
    }

    fn graded(process: u32) -> Edit {
        Edit {
            exposure: 0.6,
            contrast: 20.0,
            highlights: -40.0,
            shadows: 35.0,
            temp: 25.0,
            tint: -10.0,
            vibrance: 15.0,
            saturation: 10.0,
            process,
            ..Default::default()
        }
    }

    /// LightCraft study: a retune never changes a saved edit. An edit saved with version 1 renders
    /// the same with today's table, with a table that gained a retuned version 2, and matches the
    /// frozen samples; edits saved before versions existed load as version 1.
    #[test]
    fn saved_edits_render_the_same_after_a_retune_bump() {
        let v1 = graded(1);
        let now = tone_sample(&v1, PROCESSES);
        let close = |a: &[[u8; 3]], b: &[[u8; 3]]| a.iter().zip(b).all(|(p, q)| (0..3).all(|k| (p[k] as i32 - q[k] as i32).abs() <= 1));
        assert!(close(&now, &V1_GOLDEN), "version 1 renders as it shipped: {now:?}");
        let bumped = [PROCESSES[0], Process { version: 2, wb: 0.006, tone: 0.5, ..PROCESSES[0] }];
        assert_eq!(tone_sample(&v1, &bumped), now, "a new version leaves version-1 edits alone");
        assert_ne!(tone_sample(&graded(2), &bumped), now, "edits made with the new version use it");
        // Saved before process versions: version 1, whatever PROCESS is now.
        let old: Edit = serde_json::from_str(r#"{"exposure":0.6}"#).unwrap();
        assert_eq!(old.process, 1);
        assert_eq!(Edit::default().process, PROCESS);
        // A version this build doesn't know (a newer copy over sync) renders as the newest it knows.
        assert_eq!(process(99).version, PROCESS);
        assert!(Edit { process: 99, ..Default::default() }.sanitize().process == PROCESS);
        assert!(Edit { process: 1, ..Default::default() }.is_identity(), "no change is no change, whatever the version");
    }

    /// Sliders are defined once: every one names an `Edit` field, and sanitize holds each to its range.
    #[test]
    fn sliders_drive_the_ranges() {
        for s in SLIDERS {
            let mut e = Edit::default();
            *e.value_mut(s.id).unwrap_or_else(|| panic!("{} is an Edit field", s.id)) = 1e9;
            assert_eq!(e.sanitize().value(s.id), Some(s.max as f32), "{}", s.id);
            *e.value_mut(s.id).unwrap() = f32::NAN;
            assert_eq!(e.sanitize().value(s.id), Some(0.0));
            assert!(s.min <= 0.0 && s.max > 0.0 && s.step > 0.0, "{}: zero is in range", s.id);
            assert!(
                s.min == -s.max
                    || ["rolloff", "pop", "sheen", "mist", "halation", "vignette_highlights", "retouch", "retouch_eyes"].contains(&s.id),
                "{}: centred on zero",
                s.id
            );
        }
        assert_eq!(SLIDERS.iter().find(|s| s.id == "angle").map(|s| s.max), Some(45.0), "±45° everywhere");
    }

    /// J5-01 at the render level: `render_sized` crops first, then scales the output.
    #[test]
    fn render_sized_scales_after_the_crop() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.jpg");
        std::fs::write(&p, crate::preview::encode_jpeg(&crate::testkit::picture(3, 3000, 2000), 90).unwrap()).unwrap();
        let e = Edit { angle: -3.0, crop: Some([0.2, 0.0, 2.0 / 3.0, 1.0]), ..Default::default() };
        let img = render_sized(&p, &e, &export::Size::LongEdge { px: 1024 }).unwrap();
        assert_eq!(img.dimensions(), (1024, 1024));
        let full = render_sized(&p, &e, &export::Size::Full).unwrap();
        assert_eq!(full.dimensions(), (2000, 2000));
    }

    /// J5-11: Lightroom's heal circles come back as hand spots every render uses, matched in colour to
    /// their surround as Lightroom heals (the source is darker here, so a plain copy would leave a dark
    /// disc); a clone copies as it is.
    #[test]
    fn lightroom_heal_spots_render_matched_in_colour() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-29");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        // Brighter to the right; a dark speck at the centre.
        let img = RgbImage::from_fn(1200, 800, |x, y| {
            let v = 60.0 + 120.0 * x as f32 / 1200.0;
            let d = (x as f32 - 600.0).hypot(y as f32 - 400.0);
            let v = if d < 10.0 { v * 0.3 } else { v };
            image::Rgb([v as u8, v as u8, v as u8])
        });
        let raw = day.join("DSC00612.ARW");
        let jpeg = crate::preview::encode_jpeg(&img, 95).unwrap();
        std::fs::write(&raw, crate::testkit::raw_bytes("2026:11:29 10:00:00", Some(&jpeg), b"raw")).unwrap();
        let area = |kind: &str| {
            format!(
                "   <crs:RetouchAreas>\n    <rdf:Seq>\n     <rdf:li>\n      <rdf:Description crs:SpotType=\"{kind}\" crs:SourceState=\"sourceSetExplicitly\" crs:Method=\"gaussian\" crs:SourceX=\"0.4\" crs:OffsetY=\"0.5\" crs:Opacity=\"1\" crs:Feather=\"0.5\" crs:Seed=\"2\">\n      <crs:Masks>\n       <rdf:Seq>\n        <rdf:li crs:What=\"Mask/Ellipse\" crs:MaskValue=\"1\" crs:X=\"0.5\" crs:Y=\"0.5\" crs:SizeX=\"0.02\" crs:SizeY=\"0.02\" crs:Alpha=\"0\" crs:CenterValue=\"1\" crs:PerimeterValue=\"0\"/>\n       </rdf:Seq>\n      </crs:Masks>\n      </rdf:Description>\n     </rdf:li>\n    </rdf:Seq>\n   </crs:RetouchAreas>\n   <crs:Look>"
            )
        };
        // Lightroom's sidecar, its one setting (a −26 vignette) taken back to Lightroom's default.
        let lr = &include_str!("../../tests/fixtures/xmp/lightroom-arw.xmp")
            .replace("PostCropVignetteAmount=\"-26\"", "PostCropVignetteAmount=\"0\"");
        let centre = |e: &Edit| {
            let out = render(&raw, e, 1200).unwrap();
            let (w, h) = out.dimensions();
            out.get_pixel(w / 2, h / 2)[1] as f32
        };
        let surround = 60.0 + 120.0 * 0.5;
        std::fs::write(day.join("DSC00612.xmp"), lr.replacen("   <crs:Look>", &area("heal"), 1)).unwrap();
        let (e, from, not) = initial_edit(&raw);
        assert_eq!((from, e.spots.len(), not.len()), (EditSource::Lightroom, 1, 0), "{not:?}");
        let h = e.spots[0].heal.unwrap();
        assert!(h.fixed && (h.dx + 0.1).abs() < 2e-3 && h.dy.abs() < 2e-3, "Lightroom's source kept: {h:?}");
        assert!(h.gain[1] > 0.1, "a darker source is lifted to the spot's surround: {h:?}");
        let healed = centre(&e);
        assert!((healed - surround).abs() < 8.0, "healed to {healed}, surround {surround}");
        assert!(centre(&Edit::default()) < 0.5 * surround, "the speck is there without the edit");
        // A clone copies the darker source as it is.
        std::fs::write(day.join("DSC00612.xmp"), lr.replacen("   <crs:Look>", &area("clone"), 1)).unwrap();
        let c = effective_edit(&raw);
        assert_eq!(c.spots[0].heal.unwrap().gain, [0.0; 3]);
        let copied = centre(&c);
        assert!(copied < surround - 6.0 && copied > 0.6 * surround, "copied {copied}");
    }

    /// J5-11: a spot placed by hand (its source chosen by `dust::hand`) is in every render: the export,
    /// the edited thumbnail's render and Copy picture take the speck out; the edit without it doesn't.
    #[test]
    fn exports_and_thumbnails_take_hand_spots_out() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-29");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let img = RgbImage::from_fn(900, 600, |x, y| {
            let v = 90.0 + 60.0 * y as f32 / 600.0;
            let d = (x as f32 - 300.0).hypot(y as f32 - 200.0);
            let v = if d < 6.0 { 20.0 } else { v };
            image::Rgb([v as u8, v as u8, (v * 1.1) as u8])
        });
        let jpg = day.join("IMG_0001.JPG");
        std::fs::write(&jpg, crate::preview::encode_jpeg(&img, 95).unwrap()).unwrap();
        let spot = crate::dust::hand::place(&jpg, &crate::dust::Spot::hand(300.0 / 900.0, 200.0 / 600.0, 12.0 / 900.0), &[], None).unwrap();
        save_edit(&jpg, &Edit { spots: vec![spot], ..Default::default() }).unwrap();
        let at = |i: &RgbImage| {
            let (w, h) = i.dimensions();
            i.get_pixel(w / 3, h / 3)[1] as f32
        };
        let want = 90.0 + 60.0 / 3.0;
        let e = effective_edit(&jpg);
        assert_eq!(e.hand_spots().count(), 1);
        let out = t.path().join("out");
        let o = export::Options { size: export::Size::Full, ..Default::default() };
        let f = match export::export(&jpg, &e, &out, &o, 0).unwrap() {
            export::Outcome::Written(f) => f,
            export::Outcome::Skipped(f) => panic!("skipped {}", f.display()),
        };
        let exported = image::open(&f).unwrap().to_rgb8();
        assert!((at(&exported) - want).abs() < 6.0, "exported: {} vs {want}", at(&exported));
        let thumb = render_sized(&jpg, &e, &export::Size::LongEdge { px: 450 }).unwrap();
        assert!((at(&thumb) - want).abs() < 8.0, "thumbnail render: {}", at(&thumb));
        assert!((at(&crate::share::picture(&jpg).unwrap()) - want).abs() < 8.0, "Copy picture");
        assert!(at(&render(&jpg, &Edit::default(), 900).unwrap()) < 40.0, "the speck is in the photo");
        // The stamp follows the hand spot, so tiles redraw.
        assert_ne!(stamp(&e), stamp(&Edit::default()));
    }

    /// One rule for every render: with no Shotseer edit, Lightroom's develop settings read back from
    /// the sidecar are the edit an export, Copy picture and the thumbnails use (a Lightroom-only photo
    /// used to export unedited); Shotseer's own edit, once made, wins; the grid's stamp is the one the
    /// thumbnail server checks, and moves when Lightroom's settings change.
    #[test]
    fn lightroom_read_back_is_the_edit_every_render_uses() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-29");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let jpeg = crate::preview::encode_jpeg(&RgbImage::from_pixel(600, 400, image::Rgb([90, 90, 90])), 95).unwrap();
        let raw = day.join("DSC00611.ARW");
        std::fs::write(&raw, crate::testkit::raw_bytes("2026:11:29 10:00:00", Some(&jpeg), b"raw")).unwrap();
        // Lightroom's sidecar, its one setting (a −26 vignette) taken back to Lightroom's default.
        let lr = &include_str!("../../tests/fixtures/xmp/lightroom-arw.xmp")
            .replace("PostCropVignetteAmount=\"-26\"", "PostCropVignetteAmount=\"0\"");
        let sidecar = lr.replacen("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+1.00\"", 1);
        std::fs::write(day.join("DSC00611.xmp"), &sidecar).unwrap();
        let mean = |i: &RgbImage| i.pixels().map(|p| p[1] as f64).sum::<f64>() / (i.width() * i.height()) as f64;

        let (e, from, _) = initial_edit(&raw);
        assert_eq!((from, e.exposure), (EditSource::Lightroom, 1.0));
        assert_eq!(effective_edit(&raw), e);
        assert!(edit_for(&raw).is_identity(), "nothing saved");
        // Export: brighter than the camera's picture.
        let out = t.path().join("out");
        let o = export::Options { size: export::Size::LongEdge { px: 300 }, ..Default::default() };
        let f = match export::export(&raw, &effective_edit(&raw), &out, &o, 0).unwrap() {
            export::Outcome::Written(f) => f,
            export::Outcome::Skipped(f) => panic!("skipped {}", f.display()),
        };
        let exported = image::open(&f).unwrap().to_rgb8();
        assert!(mean(&exported) > 115.0, "one stop brighter than 90: {}", mean(&exported));
        // Copy picture: the same.
        assert!(mean(&crate::share::picture(&raw).unwrap()) > 115.0);
        // Thumbnails: the grid's stamp is the server's, and changes with Lightroom's settings.
        let mut shots = crate::browse::shots_in(&day);
        crate::browse::fill_marks(&mut shots);
        let s1 = effective_stamp_of(&raw).expect("Lightroom's edit has a stamp");
        assert_eq!(shots[0].edit_stamp.as_deref(), Some(s1.as_str()));
        assert!(!shots[0].edited, "Edited is Shotseer's own edit (J5-09)");
        std::fs::write(day.join("DSC00611.xmp"), lr.replacen("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+0.50\"", 1)).unwrap();
        let s2 = effective_stamp_of(&raw).unwrap();
        assert_ne!(s1, s2, "a Lightroom edit made since is drawn again");
        // Lightroom's untouched settings (as Lightroom writes for every photo): no edit, no stamp.
        std::fs::write(day.join("DSC00611.xmp"), lr).unwrap();
        assert_eq!((effective_stamp_of(&raw), initial_edit(&raw).1), (None, EditSource::None));
        // Shotseer's own edit wins, and is what the stamp follows.
        std::fs::write(day.join("DSC00611.xmp"), &sidecar).unwrap();
        let mine = Edit { exposure: -1.0, ..Default::default() };
        save_edit(&raw, &mine).unwrap();
        assert_eq!(effective_edit(&raw).exposure, -1.0);
        assert_eq!(effective_stamp_of(&raw), stamp(&mine));
        assert!(mean(&crate::share::picture(&raw).unwrap()) < 90.0);
        // What couldn't be carried is said with Lightroom's edit only.
        assert!(approximate_note(EditSource::Lightroom, &["white balance (5200 K)".into()]).unwrap().contains("approximate"));
        assert_eq!(approximate_note(EditSource::Shotseer, &["x".into()]), None);
    }
}

#[cfg(test)]
mod hdr_tests;
