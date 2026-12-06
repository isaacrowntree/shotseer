//! Inputs for the GPU ⇄ Rust parity check of the Edit view's preview (`app/frontend/scripts/glparity.mjs`):
//! `cargo run --release --example gpuparity -- <dir>` writes, per case, the upright source image, the
//! edit, the photo's orientation, the lens correction and person matte the preview is given, and the
//! Rust renderer's output for them (the steps `develop::frame::Placement::place` and `develop::tone`
//! take: orientation and quarter turns, dust, the lens, straighten and crop, then tone with the face
//! keep-outs and the matte placed in the output, as `render_decoded` does). The cases cover every tool
//! the preview draws: geometry (odd orientations, quarter turns), spots, the lens, process 2's grade with
//! a mask and a people matte, Pop and Sheen with keep-outs, Mist and Halation, the vignette, the Face
//! retouch through a facial-skin map.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use image::{Rgb, RgbImage};
use shotseer::develop::grade::{Ellipse, Mask, SubjectShape};
use shotseer::develop::matte::{Matte, OutputMap, Placed};
use shotseer::develop::people::{LiftRole, PersonRole};
use shotseer::develop::skin::{self, SkinMap};
use shotseer::develop::{Edit, geometry, keepout, spots, tone};
use shotseer::dust::remove::find_heal;
use shotseer::dust::synth::{Truth, scene};
use shotseer::dust::{Spot, to_upright};
use shotseer::lens::model::Correction;
use shotseer::preview::{Layer, orient, turn};
use std::sync::Arc;

/// A colourful scene over the dusty one: skin, purple, saturated patches, dark hair strands against a
/// black backdrop, and bright lights (for Mist and Halation).
fn colourful(w: u32, h: u32, dusty: &RgbImage) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        let d = dusty.get_pixel(x, y).0;
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let mut c = [d[0] as f32 * (0.6 + 0.5 * fx), d[1] as f32 * (0.7 + 0.3 * fy), d[2] as f32 * (1.1 - 0.5 * fx)];
        let near = |cx: f32, cy: f32, r: f32| ((fx - cx) * w as f32).hypot((fy - cy) * h as f32) < r;
        if near(0.3, 0.6, 70.0) {
            // skin, with fine "wrinkles" (the Face retouch's band) and pores
            let wr = 9.0 * (y as f32 * std::f32::consts::TAU / 7.0).sin() + if (x + y) % 2 == 0 { 4.0 } else { -4.0 };
            c = [200.0 + wr, 150.0 + wr, 120.0 + wr];
        } else if near(0.55, 0.65, 60.0) {
            c = [150.0, 60.0, 190.0]; // purple
        } else if (0.7..0.95).contains(&fx) && (0.55..0.9).contains(&fy) {
            // a black room with dark strands of hair
            c = if (x / 3) % 4 == 0 { [40.0, 30.0, 25.0] } else { [6.0, 5.0, 6.0] };
        }
        if near(0.8, 0.3, 9.0) || near(0.15, 0.85, 6.0) {
            c = [255.0, 250.0, 240.0]; // lights
        } else if near(0.62, 0.2, 7.0) {
            c = [255.0, 90.0, 220.0]; // a magenta LED
        }
        Rgb(c.map(|v| v.round().clamp(0.0, 255.0) as u8))
    })
}

/// A barrel-ish lens with lateral CA and vignetting (64 knots, as `lens::model`).
fn lens() -> Correction {
    let lut = (0..64)
        .map(|i| {
            let t = i as f32 / 63.0;
            [1.0 - 0.035 * t * t + 0.002 * t, 1.0 - 0.035 * t * t, 1.0 - 0.035 * t * t - 0.002 * t, 1.0 + 0.45 * t * t * t]
        })
        .collect();
    Correction { lut, center: [0.52, 0.48], scale: 1.0 }
}

/// A facial-skin map over the upright photo: the skin disc (the "face", feathered), the under-eye zone
/// its upper half; the face a fifth of the long edge.
fn skin_map(aspect: f32) -> SkinMap {
    let (w, h) = (300u32, (300.0 / aspect).round() as u32);
    let mut s = vec![0u8; (w * h) as usize];
    let mut e = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let r = ((u - 0.3) * aspect).hypot(v - 0.6) / (70.0 / 600.0);
            let i = (y * w + x) as usize;
            s[i] = ((1.0 - r).clamp(0.0, 0.25) * 4.0 * 255.0).round() as u8;
            e[i] = if v < 0.6 { s[i] } else { 0 };
        }
    }
    SkinMap { w, h, skin: s, eyes: e, face: 0.2 }
}

/// A person matte over the upright photo: a soft figure left of centre, a dark room on the right half,
/// and a brightness code for the person.
fn matte(aspect: f32) -> Matte {
    let (w, h) = (192u32, (192.0 / aspect).round() as u32);
    let mut data = vec![0u8; (w * h) as usize];
    let mut dark = vec![0u8; (w * h) as usize];
    let mut bright = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let r = ((u - 0.35) / 0.12).hypot((v - 0.55) / 0.3);
            let i = (y * w + x) as usize;
            data[i] = ((1.2 - r).clamp(0.0, 1.0) * 255.0) as u8;
            dark[i] = ((u * 1.6 - 0.3).clamp(0.0, 1.0) * 255.0) as u8;
            bright[i] = if r < 1.3 { 220 } else { 0 };
        }
    }
    Matte { w, h, data, dark, bright, guide: None }
}

struct Case {
    name: &'static str,
    orientation: u16,
    edit: Edit,
    lens: bool,
    matte: bool,
    /// The facial-skin map is given (the Face retouch's).
    skin: bool,
    /// 8-bit levels: mean, spot mean, spot max.
    limits: (f32, f32, f32),
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: gpuparity <dir>"));
    let (w, h) = (900u32, 600u32);
    let truth = [
        Truth { x: 150.0, y: 100.0, r: 3.0, depth: 0.25, hard: 1.0 },
        Truth { x: 420.0, y: 160.0, r: 9.0, depth: 0.08, hard: 1.0 },
        Truth { x: 700.0, y: 120.0, r: 20.0, depth: 0.04, hard: 1.0 },
        Truth { x: 300.0, y: 230.0, r: 6.0, depth: 0.9, hard: 2.0 },
        Truth { x: 600.0, y: 420.0, r: 5.0, depth: 0.3, hard: 1.0 },
    ];
    let dusty = scene(w, h, 9, &truth, 0.55);
    let photo = colourful(w, h, &dusty);
    let long = w.max(h) as f32;
    let mut sp: Vec<Spot> = truth
        .iter()
        .map(|t| Spot { x: t.x / w as f32, y: t.y / h as f32, r: t.r / long, hard: t.hard, depth: t.depth, heal: None, auto: true })
        .collect();
    let all = sp.clone();
    for s in sp.iter_mut().filter(|s| s.depth >= 0.5) {
        s.heal = find_heal(&dusty, s, &all);
    }
    let ell = |cx, cy, rx, ry, angle| Ellipse { cx, cy, rx, ry, feather: 0.6, angle };
    let grade = Edit {
        exposure: 0.3,
        temp: 12.0,
        tint: -6.0,
        vibrance: 20.0,
        saturation: -10.0,
        blacks: -35.0,
        rolloff: 55.0,
        purple_sat: -30.0,
        purple_lum: 15.0,
        skin_lum: 12.0,
        mask: Some(Mask {
            ellipses: vec![ell(0.35, 0.55, 0.22, 0.3, 20.0), ell(0.75, 0.3, 0.1, 0.08, 0.0)],
            ev: 1.4,
            ..Default::default()
        }),
        ..Default::default()
    };
    let keepouts = vec![ell(0.3, 0.6, 0.08, 0.1, 0.0)];
    let cases = vec![
        Case {
            name: "a-spots-only",
            orientation: 1,
            edit: Edit { spots: sp.clone(), ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (0.6, 0.6, 3.0),
        },
        Case {
            name: "b-portrait",
            orientation: 6,
            edit: Edit { spots: sp.clone(), ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (0.6, 0.6, 3.0),
        },
        Case {
            name: "c-straightened-toned",
            orientation: 1,
            edit: Edit { spots: sp.clone(), angle: -3.0, exposure: 0.4, contrast: 15.0, ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "d-turned-cropped",
            orientation: 3,
            edit: Edit {
                quarter: 1,
                angle: 4.5,
                crop: Some([0.1, 0.05, 0.75, 0.8]),
                highlights: -30.0,
                shadows: 25.0,
                spots: sp.clone(),
                ..Default::default()
            },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "e-lens",
            orientation: 1,
            edit: Edit { exposure: -0.2, ..Default::default() },
            lens: true,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "f-grade-mask",
            orientation: 1,
            edit: grade.clone(),
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "n-retouch",
            orientation: 1,
            edit: Edit { retouch: 80.0, retouch_eyes: 50.0, exposure: 0.1, ..Default::default() },
            lens: false,
            matte: false,
            skin: true,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "o-retouch-cropped-mist",
            orientation: 1,
            edit: Edit { retouch: 100.0, mist: 30.0, angle: 2.5, crop: Some([0.1, 0.25, 0.6, 0.7]), ..Default::default() },
            lens: false,
            matte: false,
            skin: true,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "g-people-matte",
            orientation: 1,
            edit: Edit {
                mask: Some(Mask {
                    subject: SubjectShape::People,
                    people: vec![PersonRole { at: [0.35, 0.55], role: LiftRole::Subject }],
                    ..grade.mask.clone().unwrap()
                }),
                pop: 30.0,
                angle: 2.0,
                crop: Some([0.05, 0.05, 0.9, 0.9]),
                ..grade.clone()
            },
            lens: false,
            matte: true,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "h-pop-sheen",
            orientation: 1,
            edit: Edit {
                pop: 45.0,
                sheen: 70.0,
                mask: Some(Mask {
                    ellipses: vec![ell(0.6, 0.6, 0.45, 0.45, 0.0)],
                    ev: 0.0,
                    keepouts: keepouts.clone(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "i-mist",
            orientation: 1,
            edit: Edit { mist: 60.0, exposure: 0.2, ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "j-halation",
            orientation: 1,
            edit: Edit { halation: 70.0, ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "l-vignette",
            orientation: 6,
            edit: Edit {
                vignette: -60.0,
                vignette_mid: -20.0,
                vignette_round: 50.0,
                vignette_feather: 20.0,
                vignette_highlights: 60.0,
                crop: Some([0.1, 0.05, 0.8, 0.9]),
                exposure: 0.3,
                ..Default::default()
            },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "m-vignette-light",
            orientation: 1,
            edit: Edit { vignette: 75.0, vignette_round: -70.0, vignette_feather: -40.0, ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "p-skin-tone",
            orientation: 1,
            edit: Edit { skin_sat: -45.0, skin_hue: -40.0, skin_lum: 8.0, contrast: 10.0, blacks: -25.0, ..Default::default() },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.0, 2.0, 12.0),
        },
        Case {
            name: "k-everything",
            orientation: 8,
            edit: Edit {
                quarter: 3,
                angle: -2.0,
                crop: Some([0.05, 0.1, 0.9, 0.85]),
                pop: 25.0,
                sheen: 40.0,
                mist: 40.0,
                halation: 50.0,
                spots: sp.clone(),
                mask: Some(Mask { keepouts, ..grade.mask.clone().unwrap() }),
                ..grade.clone()
            },
            lens: false,
            matte: false,
            skin: false,
            limits: (2.5, 2.5, 14.0),
        },
    ];
    for c in cases {
        let d = dir.join(c.name);
        std::fs::create_dir_all(&d).unwrap();
        let e = c.edit.clone();
        let src = orient(photo.clone(), c.orientation);
        src.save(d.join("src.png")).unwrap();
        let (sw, sh) = src.dimensions();
        let upright = sw as f32 / sh as f32;
        // As `render_decoded`: keep-outs and the matte into this output, the source turned by the edit's
        // quarter turns, then `frame::Placement::place`'s steps.
        let mut r = keepout::resolve(&e, upright);
        let m = c.matte.then(|| Arc::new(matte(upright)));
        let (map, exposure, knee) =
            (OutputMap::new(r.quarter, &r.geometry_of(), upright), r.exposure, shotseer::develop::process(r.sanitize().process).knee);
        if let (Some(m), Some(mask)) = (&m, r.mask.as_mut()) {
            mask.matte = Some(Arc::new(Placed { matte: m.clone(), map, exposure, knee }));
        }
        let sk = c.skin.then(|| Arc::new(skin_map(upright)));
        if let Some(s) = &sk {
            r.skin = Some(Arc::new(skin::Placed::new(s.clone(), r.quarter, &r.geometry_of(), upright)));
        }
        let o = turn(c.orientation, e.quarter % 4);
        let mut img = orient(photo.clone(), o);
        spots(&mut img, &e, o);
        let lc = lens();
        if c.lens {
            img = shotseer::lens::correct(&img, &lc, Layer::Light);
        }
        let mut out = geometry(&img, &e);
        tone(&mut out, &r);
        out.save(d.join("rust.png")).unwrap();
        std::fs::write(d.join("edit.json"), serde_json::to_string(&e).unwrap()).unwrap();
        // Spot areas in output pixels (exact only without geometry; with it, a generous radius).
        let spots_px: Vec<[f32; 3]> = if e.angle == 0.0 && e.crop.is_none() && e.quarter == 0 && !e.spots.is_empty() {
            truth
                .iter()
                .map(|t| {
                    let (ux, uy) = to_upright(t.x / w as f32, t.y / h as f32, c.orientation);
                    [ux * sw as f32, uy * sh as f32, 3.0 * t.r]
                })
                .collect()
        } else {
            vec![]
        };
        use base64::Engine as _;
        let matte_wire =
            m.map(|m| serde_json::json!({ "w": m.w, "h": m.h, "data": base64::engine::general_purpose::STANDARD.encode(m.rgb()) }));
        let skin_wire = sk.map(|s| {
            serde_json::json!({ "w": s.w, "h": s.h, "data": base64::engine::general_purpose::STANDARD.encode(s.rgb().into_raw()), "face": s.face })
        });
        let (l_mean, l_spot_mean, l_spot_max) = c.limits;
        let meta = serde_json::json!({ "orientation": c.orientation, "spots_px": spots_px,
            "lens": c.lens.then_some(&lc), "matte": matte_wire, "skin": skin_wire,
            "limits": { "mean": l_mean, "spotMean": l_spot_mean, "spotMax": l_spot_max } });
        std::fs::write(d.join("case.json"), meta.to_string()).unwrap();
        println!("{}", d.display());
    }
}
