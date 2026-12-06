use super::*;
use crate::develop::grade::Mask;
use naga::back::glsl;
use naga::{AddressSpace, ArraySize, ScalarKind, ShaderStage, TypeInner, VectorSize};
use serde_json::{Value, json};
use std::path::Path;

/// A pass translated: its module (WGSL), GLSL ES 3.00 for WebGL2, and what the frontend binds.
struct Translated {
    wgsl: String,
    vs: String,
    fs: String,
    uniform: Value,
    textures: Vec<Value>,
}

/// A uniform member's type, as the frontend writes it: only these keep WGSL's layout equal to std140.
fn type_name(m: &naga::Module, ty: naga::Handle<naga::Type>) -> (String, Option<u32>) {
    let scalar = |s: &naga::Scalar| match (s.kind, s.width) {
        (ScalarKind::Float, 4) => "f",
        (ScalarKind::Sint, 4) => "i",
        other => panic!("uniform scalar {other:?}: only f32 and i32"),
    };
    match &m.types[ty].inner {
        TypeInner::Scalar(s) => (if scalar(s) == "f" { "f32" } else { "i32" }.into(), None),
        TypeInner::Vector { size, scalar: s } => {
            let n = match size {
                VectorSize::Bi => 2,
                VectorSize::Tri => 3,
                VectorSize::Quad => 4,
            };
            assert!(!(n == 3 && scalar(s) == "i"), "vec3<i32> in a uniform");
            (format!("vec{n}{}", scalar(s)), None)
        }
        TypeInner::Array { base, size: ArraySize::Constant(n), stride } => {
            let (t, inner) = type_name(m, *base);
            assert!(t == "vec4f" && inner.is_none() && *stride == 16, "uniform arrays are array<vec4<f32>, N> (std140's stride)");
            (t, Some(n.get()))
        }
        other => panic!("uniform member {other:?}: only f32, i32, vectors and array<vec4<f32>, N>"),
    }
}

fn translate(pass: Pass) -> Translated {
    let wgsl = wgsl(pass);
    let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}: {}", pass.name(), e.emit_to_string(&wgsl)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}: {}", pass.name(), e.emit_to_string(&wgsl)));
    let options = glsl::Options {
        version: glsl::Version::Embedded { version: 300, is_webgl: true },
        writer_flags: glsl::WriterFlags::empty(),
        ..Default::default()
    };
    let write = |stage: ShaderStage, entry: &str| {
        let mut out = String::new();
        let po = glsl::PipelineOptions { shader_stage: stage, entry_point: entry.into(), multiview: None };
        let mut w = glsl::Writer::new(&mut out, &module, &info, &options, &po, naga::proc::BoundsCheckPolicies::default())
            .unwrap_or_else(|e| panic!("{} {entry}: {e}", pass.name()));
        let r = w.write().unwrap_or_else(|e| panic!("{} {entry}: {e}", pass.name()));
        (out, r)
    };
    let (vs, _) = write(ShaderStage::Vertex, "vs");
    let (fs, refl) = write(ShaderStage::Fragment, "fs");
    // The uniform block: its GLSL name, size and every member's offset and type.
    let (handle, var) = module.global_variables.iter().find(|(_, v)| v.space == AddressSpace::Uniform).expect("a uniform block");
    let TypeInner::Struct { members, span } = &module.types[var.ty].inner else { panic!("uniforms are a struct") };
    let mut fields = serde_json::Map::new();
    for m in members {
        let (t, count) = type_name(&module, m.ty);
        let mut f = json!({ "offset": m.offset, "type": t });
        if let Some(n) = count {
            f["count"] = json!(n);
        }
        fields.insert(m.name.clone().expect("named member"), f);
    }
    let block = refl.uniforms.get(&handle).cloned().unwrap_or_default();
    assert!(!block.is_empty(), "{}: the uniform block is used", pass.name());
    let uniform = json!({ "binding": var.binding.as_ref().map(|b| b.binding), "block": block, "size": span, "fields": fields });
    // Textures: binding, WGSL name, the combined sampler's GLSL name, sampled (filtering) or read exactly.
    let mut textures = vec![];
    for (h, v) in module.global_variables.iter() {
        if !matches!(module.types[v.ty].inner, TypeInner::Image { .. }) {
            continue;
        }
        let (glsl_name, map) = refl
            .texture_mapping
            .iter()
            .find(|(_, m)| m.texture == h)
            .unwrap_or_else(|| panic!("{}: texture {:?} unused", pass.name(), v.name));
        textures.push(
            json!({ "binding": v.binding.as_ref().unwrap().binding, "name": v.name, "glsl": glsl_name, "sampled": map.sampler.is_some() }),
        );
    }
    textures.sort_by_key(|t| t["binding"].as_u64());
    Translated { wgsl, vs, fs, uniform, textures }
}

/// Writes `path` under the repository when its contents differ (`cargo xtask check` then fails on a
/// file that changed: it must be committed fresh, ADR 0009).
fn write(path: &str, text: &str) {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    if std::fs::read_to_string(&p).ok().as_deref() != Some(text) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
    }
}

/// Every pass parses, validates and becomes GLSL ES 3.00; `app/frontend/src/lib/gpu/shaders.gen.ts`
/// holds them with their bindings and uniform layouts (written here, checked fresh by `cargo xtask check`).
#[test]
fn generated_shaders_are_current() {
    let mut passes = serde_json::Map::new();
    for pass in Pass::ALL {
        let t = translate(pass);
        assert!(t.fs.contains("precision highp float"), "{}: highp", pass.name());
        passes.insert(pass.name().into(), json!({ "wgsl": t.wgsl, "vs": t.vs, "fs": t.fs, "uniform": t.uniform, "textures": t.textures }));
    }
    let constants = json!({
        "HDR_OFFSET": HDR_OFFSET, "HDR_ROOM": HDR_ROOM, "HDR_MAX_STOPS": HDR_MAX_STOPS, "GAIN_STOPS": crate::rawdev::GAIN_STOPS,
        "MIST_LEVELS": MIST_LEVELS, "RETOUCH_LEVELS": RETOUCH_LEVELS,
    });
    let names: Vec<String> = Pass::ALL.iter().map(|p| format!("{:?}", p.name())).collect();
    let ts = format!(
        "// Generated from src/develop/gpu (WGSL, and GLSL ES 3.00 by naga) by `cargo xtask gen`\n\
         // (develop::gpu::tests::generated_shaders_are_current): never edit; change the WGSL.\n\
         export type PassName = {};\n\
         export type FieldType = \"f32\" | \"i32\" | \"vec2f\" | \"vec3f\" | \"vec4f\" | \"vec2i\" | \"vec4i\";\n\
         export type Field = {{ offset: number; type: FieldType; count?: number }};\n\
         export type TextureBinding = {{ binding: number; name: string; glsl: string; sampled: boolean }};\n\
         export type PassDef = {{\n  wgsl: string;\n  vs: string;\n  fs: string;\n  \
         uniform: {{ binding: number; block: string; size: number; fields: Record<string, Field> }};\n  textures: TextureBinding[];\n}};\n\
         export const CONSTANTS = {} as const;\n\
         export const PASSES: Record<PassName, PassDef> = {};\n",
        names.join(" | "),
        serde_json::to_string_pretty(&constants).unwrap(),
        serde_json::to_string_pretty(&Value::Object(passes)).unwrap()
    );
    write("app/frontend/src/lib/gpu/shaders.gen.ts", &ts);
}

/// Every value [`uniforms`] gives the develop pass is a field of its uniform block, of the right length.
#[test]
fn uniforms_fit_the_develop_block() {
    let t = translate(Pass::Develop);
    let src = Source {
        w: 400,
        h: 300,
        with_crop: true,
        lens: Some([0.5, 0.5]),
        matte: true,
        hdr: Some(HdrView { plane_max: 200, headroom: 4.0 }),
        skin: Some(0.2),
    };
    let e = Edit { pop: 30.0, sheen: 20.0, mist: 30.0, halation: 30.0, retouch: 40.0, retouch_eyes: 20.0, ..Default::default() };
    let plan = uniforms(&e, &src);
    let len = |f: &Value| {
        let n = match f["type"].as_str().unwrap() {
            "f32" | "i32" => 1,
            t => t[3..4].parse().unwrap(),
        };
        n * f["count"].as_u64().unwrap_or(1) as usize
    };
    for (k, v) in &plan.develop {
        let f = &t.uniform["fields"][k];
        assert!(!f.is_null(), "develop has no field {k}");
        assert_eq!(len(f), v.len(), "{k}");
    }
    for (pass, effect) in [(Pass::Mist, &plan.mist), (Pass::Hal, &plan.halation), (Pass::Retouch, &plan.retouch)] {
        let t = translate(pass);
        for (k, v) in &effect.as_ref().unwrap().pass {
            let f = &t.uniform["fields"][k];
            assert!(!f.is_null(), "{} has no field {k}", pass.name());
            assert_eq!(len(f), v.len(), "{k}");
        }
    }
}

/// The HDR amount as `develop::hdr_gain` takes it, and the screen's share: a screen with the whole peak
/// shows all of it, one with less shows the same share of every pixel's stops.
#[test]
fn hdr_scale_fits_the_peak_to_the_screen() {
    let p = process(crate::develop::PROCESS);
    let e = Edit::default();
    // Plane code 255 = GAIN_STOPS (4) stops: a 16× screen shows all of it, a 4× one half.
    assert_eq!(hdr_scale(&e, p, HdrView { plane_max: 255, headroom: 16.0 }), 1.0);
    assert!((hdr_scale(&e, p, HdrView { plane_max: 255, headroom: 4.0 }) - 0.5).abs() < 1e-6);
    // HDR −50 halves the peak, so the same screen shows all of it.
    assert_eq!(hdr_scale(&Edit { hdr: -50.0, ..e.clone() }, p, HdrView { plane_max: 255, headroom: 4.0 }), 1.0);
    let src = Source {
        w: 10,
        h: 10,
        with_crop: true,
        lens: None,
        matte: false,
        hdr: Some(HdrView { plane_max: 255, headroom: 4.0 }),
        skin: None,
    };
    assert_eq!(uniforms(&Edit { hdr: -100.0, ..e.clone() }, &src).develop["hdr"], vec![0.0], "−100: SDR only");
    assert_eq!(
        uniforms(&e, &Source { hdr: Some(HdrView { plane_max: 255, headroom: 1.0 }), ..src.clone() }).develop["hdr"],
        vec![0.0],
        "an SDR screen"
    );
    assert_eq!(uniforms(&e, &src).develop["hdr"], vec![1.0]);
    // The shader's stops are develop::hdr_gain's.
    for (hdr, g) in [(0.0, 3.0f32), (60.0, 3.0), (-40.0, 9.0), (100.0, 40.0)] {
        let e = Edit { hdr, ..Edit::default() };
        let w = uniforms(&e, &src).develop["hdrW"][0];
        let stops = (g.log2() * w).clamp(0.0, HDR_MAX_STOPS);
        assert!((stops.exp2() - crate::develop::hdr_gain(&e, g)).abs() < 1e-4, "hdr {hdr}");
    }
}

/// Edits covering every value the passes take, for `vectors.gen.json`.
fn vector_cases() -> Vec<(Edit, Source)> {
    let ell = |cx, cy, rx, ry, angle| Ellipse { cx, cy, rx, ry, feather: 0.6, angle };
    let src = |w, h| Source { w, h, with_crop: true, lens: None, matte: false, hdr: None, skin: None };
    let mask = Mask { ellipses: vec![ell(0.4, 0.5, 0.2, 0.3, 15.0), ell(0.8, 0.2, 0.05, 0.08, 0.0)], ev: 1.3, ..Default::default() };
    vec![
        (Edit::default(), src(2560, 1707)),
        (
            Edit {
                exposure: 0.7,
                contrast: 20.0,
                highlights: -40.0,
                shadows: 30.0,
                temp: 12.0,
                tint: -8.0,
                vibrance: 15.0,
                saturation: -5.0,
                ..Default::default()
            },
            src(2560, 1707),
        ),
        (Edit { angle: -3.2, crop: Some([0.1, 0.05, 0.7, 0.8]), ..Default::default() }, src(2560, 1707)),
        (Edit { quarter: 1, angle: 7.5, crop: Some([0.2, 0.1, 0.5, 0.6]), ..Default::default() }, src(1707, 2560)),
        (Edit { quarter: 3, crop: Some([0.0, 0.0, 0.5, 0.5]), ..Default::default() }, Source { with_crop: false, ..src(3000, 2000) }),
        (
            Edit {
                process: 1,
                blacks: -30.0,
                rolloff: 40.0,
                purple_sat: -20.0,
                purple_lum: 10.0,
                skin_lum: 12.0,
                skin_sat: -30.0,
                skin_hue: -20.0,
                mask: Some(mask.clone()),
                ..Default::default()
            },
            src(2560, 1440),
        ),
        (
            Edit {
                mask: Some(Mask {
                    subject: SubjectShape::People,
                    keepouts: vec![ell(0.3, 0.3, 0.05, 0.07, 0.0)],
                    faces: vec![ell(0.6, 0.4, 0.04, 0.05, 10.0)],
                    ..mask.clone()
                }),
                pop: 35.0,
                sheen: 50.0,
                angle: 2.0,
                crop: Some([0.05, 0.05, 0.9, 0.9]),
                ..Default::default()
            },
            Source { matte: true, ..src(2400, 1600) },
        ),
        (Edit { process: 3, pop: 40.0, ..Default::default() }, src(800, 600)),
        (Edit { process: 1, sheen: 60.0, mask: Some(Mask { ev: 0.0, ..mask.clone() }), ..Default::default() }, src(1200, 1800)),
        (Edit { mist: 45.0, ..Default::default() }, src(2560, 1707)),
        (Edit { process: 1, halation: 70.0, mist: 20.0, exposure: -0.5, ..Default::default() }, src(640, 427)),
        // The vignette: darkened and round, lightened and boxy (develop::vignette).
        (Edit { vignette: -45.0, vignette_mid: 20.0, vignette_round: 60.0, vignette_feather: -30.0, ..Default::default() }, src(640, 427)),
        (Edit { vignette: 70.0, vignette_round: -80.0, crop: Some([0.1, 0.1, 0.6, 0.8]), ..Default::default() }, src(427, 640)),
        // The Face retouch: cropped and straightened (the face's share grows), turned, and without its map.
        (
            Edit { retouch: 60.0, retouch_eyes: 30.0, angle: 3.0, crop: Some([0.2, 0.1, 0.5, 0.6]), ..Default::default() },
            Source { skin: Some(0.21), ..src(2560, 1707) },
        ),
        (Edit { retouch_eyes: 80.0, quarter: 1, mist: 20.0, ..Default::default() }, Source { skin: Some(0.05), ..src(1707, 2560) }),
        (Edit { retouch: 50.0, ..Default::default() }, src(2560, 1707)),
        (Edit { lens: crate::lens::LensMode::Off, ..Default::default() }, Source { lens: Some([0.48, 0.52]), ..src(2560, 1707) }),
        (Edit { exposure: 0.2, ..Default::default() }, Source { lens: Some([0.48, 0.52]), ..src(2560, 1707) }),
        (
            Edit { hdr: 40.0, rolloff: 30.0, ..Default::default() },
            Source { hdr: Some(HdrView { plane_max: 180, headroom: 3.2 }), ..src(2560, 1707) },
        ),
        (Edit { hdr: -60.0, ..Default::default() }, Source { hdr: Some(HdrView { plane_max: 255, headroom: 16.0 }), ..src(2560, 1707) }),
        (Edit { hdr: -100.0, ..Default::default() }, Source { hdr: Some(HdrView { plane_max: 255, headroom: 16.0 }), ..src(2560, 1707) }),
        (
            Edit {
                pop: 20.0,
                sheen: 50.0,
                mist: 40.0,
                halation: 50.0,
                blacks: -40.0,
                rolloff: 60.0,
                mask: Some(mask),
                quarter: 2,
                angle: -1.0,
                ..Default::default()
            },
            src(5, 3),
        ),
    ]
}

/// `app/frontend/src/lib/gpu/vectors.gen.json`: edits and sources with the values every pass gets.
/// `scripts/gpu-vectors-check.mjs` (run by `cargo xtask check`) asserts `lib/gpu/uniforms.ts` gives the same.
#[test]
fn uniform_vectors_are_current() {
    let cases: Vec<Value> = vector_cases().into_iter().map(|(e, s)| json!({ "edit": e, "source": s, "plan": uniforms(&e, &s) })).collect();
    write("app/frontend/src/lib/gpu/vectors.gen.json", &(serde_json::to_string_pretty(&cases).unwrap() + "\n"));
}
