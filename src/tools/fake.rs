//! A tiny tool that follows the contract, for tests and the UI test (`shotseer tools fake …`, a
//! hidden command): it brightens/inverts/tints JPEGs. `SHOTSEER_FAKE_TOOL` changes its behaviour
//! (comma-separated): `slow=<ms>` per photo (with its partial file on disk meanwhile), `nohw`
//! (can't run on this machine), `leave-partial` (a broken tool: leaves its temp file when
//! cancelled), `no-metadata` (drops EXIF/ICC/XMP), `bad-describe` (breaks the schema),
//! `overwrite` (writes over its input: the worst breach). Two flags make it a clip tool:
//! `timeline` (all the clips → one text "timeline" naming them, a result with `inputs`) and `split`
//! (each clip → two copies, a result with `outputs`), like focalcut's two modes.

use super::jpeg;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);

fn flags() -> Vec<String> {
    std::env::var("SHOTSEER_FAKE_TOOL").unwrap_or_default().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn flag(name: &str) -> bool {
    flags().iter().any(|f| f == name)
}

fn slow_ms() -> u64 {
    flags().iter().find_map(|f| f.strip_prefix("slow=").and_then(|v| v.parse().ok())).unwrap_or(0)
}

fn clip_mode() -> Option<&'static str> {
    if flag("timeline") {
        Some("timeline")
    } else if flag("split") {
        Some("split")
    } else {
        None
    }
}

const CLIP_EXTS: [&str; 3] = ["mp4", "mov", "m4v"];

pub fn describe() -> Value {
    let nohw = flag("nohw");
    let mut d = json!({
        "contract": 1,
        "id": "fake-tool",
        "name": "Fake tool",
        "version": "0.1.0",
        "summary": "Brightens, inverts or tints JPEGs (Shotseer's test tool).",
        "homepage": "https://github.com/isaacrowntree/shotseer",
        "licence": "MIT",
        "inputs": { "kinds": ["photo"], "formats": ["jpg", "jpeg"], "min": 1, "max": null },
        "outputs": { "kind": "photo", "suffix": "_fake", "format": "same" },
        "params": {
            "type": "object",
            "properties": {
                "brightness": { "type": "integer", "title": "Brightness", "minimum": -100, "maximum": 100, "default": 30, "unit": "%",
                                "description": "Adds light (or takes it away)." },
                "invert": { "type": "boolean", "title": "Invert", "default": false },
                "tint": { "type": "string", "title": "Tint", "enum": ["none", "warm", "cool"], "default": "none" },
                "note": { "type": "string", "title": "Note", "default": "" }
            },
            "x-order": ["brightness", "invert", "tint", "note"]
        },
        "presets": [
            { "name": "Bright", "params": { "brightness": 80 } },
            { "name": "Negative", "params": { "brightness": 0, "invert": true } }
        ],
        "preview": { "supported": true, "max_edge": 512 },
        "hardware": {
            "uses": ["imaginary-gpu", "cpu"],
            "available": if nohw { json!([]) } else { json!(["cpu"]) },
            "note": if nohw { "Needs an imaginary GPU, which this computer doesn't have." } else { "" }
        },
        "models": []
    });
    match clip_mode() {
        Some("timeline") => {
            d["id"] = json!("fake-timeline");
            d["name"] = json!("Fake timeline");
            d["summary"] = json!("Lists clips in a text \"timeline\" (Shotseer's test tool).");
            d["inputs"] = json!({ "kinds": ["clip"], "formats": CLIP_EXTS, "min": 1, "max": null });
            d["outputs"] = json!({ "kind": "file", "suffix": "_fake", "format": "txt" });
            d["preview"] = json!({ "supported": false });
        }
        Some(_) => {
            d["id"] = json!("fake-split");
            d["name"] = json!("Fake split");
            d["summary"] = json!("Splits each clip in two (Shotseer's test tool).");
            d["inputs"] = json!({ "kinds": ["clip"], "formats": CLIP_EXTS, "min": 1, "max": null });
            d["outputs"] = json!({ "kind": "clip", "suffix": "_fake", "format": "same" });
            d["preview"] = json!({ "supported": false });
        }
        None => {}
    }
    if flag("bad-describe") {
        d["contract"] = json!("one");
        d.as_object_mut().map(|o| o.remove("inputs"));
    }
    d
}

fn emit(v: Value) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{v}");
    let _ = o.flush();
}

#[cfg(unix)]
extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

#[cfg(windows)]
unsafe extern "system" fn on_ctrl(_: u32) -> windows_sys::core::BOOL {
    STOP.store(true, Ordering::SeqCst);
    1
}

fn install_stop() {
    #[cfg(unix)]
    // SAFETY: the handler only stores to an atomic (async-signal-safe); signal() is given a valid fn pointer.
    unsafe {
        let h = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGTERM, h);
        libc::signal(libc::SIGINT, h);
    }
    #[cfg(windows)]
    // SAFETY: the handler is a 'static fn that only stores to an atomic.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(on_ctrl), 1);
    }
}

fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Run as the fake tool; returns the exit code.
pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("describe") => {
            println!("{}", describe());
            0
        }
        Some("prepare") => {
            emit(json!({"event": "start", "total": 1}));
            for i in 0..=4u64 {
                emit(json!({"event": "progress", "stage": "downloading", "bytes": i * 1000, "total_bytes": 4000}));
            }
            emit(json!({"event": "end", "ok": 1, "failed": 0}));
            0
        }
        Some("run") => run(&args[1..]),
        _ => {
            eprintln!("usage: fake-tool describe|run|prepare --json");
            2
        }
    }
}

fn bad(msg: &str) -> i32 {
    emit(json!({"event": "error", "message": msg, "code": "bad_params"}));
    eprintln!("fake-tool: {msg}");
    2
}

fn run(args: &[String]) -> i32 {
    install_stop();
    let (mut params_file, mut preview, mut out, mut inputs) = (None, false, None, vec![]);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => {}
            "--preview" => preview = true,
            "--params" => params_file = it.next().cloned(),
            "--out" => out = it.next().map(PathBuf::from),
            s if s.starts_with("--") => return bad(&format!("unknown option {s}")),
            s => inputs.push(PathBuf::from(s)),
        }
    }
    if inputs.is_empty() {
        return bad("no inputs");
    }
    let params: serde_json::Map<String, Value> = match params_file {
        None => serde_json::Map::new(),
        Some(f) => match std::fs::read(&f).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            Some(Value::Object(m)) => m,
            _ => return bad("params must be a JSON object"),
        },
    };
    let brightness = match params.get("brightness") {
        None => 30,
        Some(v) => match v.as_i64() {
            Some(b) if (-100..=100).contains(&b) => b,
            _ => return bad("'brightness' must be a whole number between -100 and 100"),
        },
    };
    let invert = params.get("invert").and_then(Value::as_bool).unwrap_or(false);
    let tint = params.get("tint").and_then(Value::as_str).unwrap_or("none").to_string();
    if let Some(k) = params.keys().find(|k| !["brightness", "invert", "tint", "note"].contains(&k.as_str())) {
        return bad(&format!("unknown parameter '{k}'"));
    }

    emit(json!({"event": "start", "total": inputs.len()}));
    if flag("nohw") {
        for i in &inputs {
            emit(
                json!({"event": "error", "input": abs(i), "message": "Needs an imaginary GPU, which this computer doesn't have.", "code": "no_hardware"}),
            );
        }
        emit(json!({"event": "end", "ok": 0, "failed": inputs.len()}));
        return 3;
    }
    if clip_mode() == Some("timeline") {
        return timeline(&inputs, out.as_deref());
    }
    let (mut ok, mut failed) = (0, 0);
    for (n, input) in inputs.iter().enumerate() {
        if stopped() {
            emit(json!({"event": "end", "ok": ok, "failed": failed, "cancelled": true}));
            return 130;
        }
        emit(json!({"event": "progress", "input": abs(input), "done": n, "total": inputs.len(), "stage": "working"}));
        let t0 = std::time::Instant::now();
        let made = if clip_mode().is_some() {
            split(input, out.as_deref())
        } else {
            one(input, brightness, invert, &tint, preview, out.as_deref(), &params).map(|o| o.map(|o| vec![o]))
        };
        match made {
            Ok(Some(o)) if o.len() > 1 => {
                ok += 1;
                let all: Vec<String> = o.iter().map(|p| abs(p)).collect();
                emit(json!({"event": "result", "input": abs(input), "output": all[0], "outputs": all, "kind": "clip",
                            "ms": t0.elapsed().as_millis() as u64}));
            }
            Ok(Some(o)) => {
                ok += 1;
                emit(
                    json!({"event": "result", "input": abs(input), "output": abs(&o[0]), "ms": t0.elapsed().as_millis() as u64, "preview": preview}),
                );
            }
            Ok(None) => {
                emit(json!({"event": "end", "ok": ok, "failed": failed, "cancelled": true}));
                return 130;
            }
            Err(e) => {
                failed += 1;
                emit(json!({"event": "error", "input": abs(input), "message": e, "code": "unsupported"}));
            }
        }
    }
    emit(json!({"event": "end", "ok": ok, "failed": failed}));
    if failed > 0 { 1 } else { 0 }
}

fn is_clip(p: &Path) -> bool {
    p.extension().is_some_and(|e| CLIP_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Wait `slow` ms with `tmp` on disk; false (and `tmp` gone, unless told to misbehave) when stopped.
fn linger(tmp: &Path) -> bool {
    let mut left = slow_ms();
    while left > 0 {
        if stopped() {
            if !flag("leave-partial") {
                let _ = std::fs::remove_file(tmp);
            }
            return false;
        }
        let d = left.min(20);
        std::thread::sleep(Duration::from_millis(d));
        left -= d;
    }
    true
}

/// A free `<folder>/<stem><ext>` (` (2)`, ` (3)`… when taken).
fn free(folder: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut dest = folder.join(format!("{stem}{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = folder.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    dest
}

/// `timeline`: every clip it can read, in order, as one text file; one result with `inputs`.
fn timeline(inputs: &[PathBuf], out: Option<&Path>) -> i32 {
    let (mut good, mut failed) = (vec![], 0);
    for (n, input) in inputs.iter().enumerate() {
        emit(json!({"event": "progress", "input": abs(input), "done": n, "total": inputs.len(), "stage": "reading"}));
        if is_clip(input) && input.is_file() {
            good.push(input.clone());
        } else {
            failed += 1;
            emit(json!({"event": "error", "input": abs(input), "message": "not a clip this tool can read", "code": "unsupported"}));
        }
    }
    let Some(first) = good.first() else {
        emit(json!({"event": "end", "ok": 0, "failed": failed}));
        return 1;
    };
    let t0 = std::time::Instant::now();
    let stem = first.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = out.map(Path::to_path_buf).unwrap_or_else(|| first.parent().map(Path::to_path_buf).unwrap_or_default());
    if let Err(e) = std::fs::create_dir_all(&folder) {
        emit(json!({"event": "error", "message": e.to_string(), "code": "failed"}));
        emit(json!({"event": "end", "ok": 0, "failed": inputs.len()}));
        return 1;
    }
    let body: String = good.iter().map(|p| format!("{}\n", abs(p))).collect();
    let tmp = folder.join(format!(".fake-tool-{}-{stem}.part", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, body) {
        let _ = std::fs::remove_file(&tmp);
        emit(json!({"event": "error", "message": e.to_string(), "code": "failed"}));
        emit(json!({"event": "end", "ok": 0, "failed": inputs.len()}));
        return 1;
    }
    if !linger(&tmp) {
        emit(json!({"event": "end", "ok": 0, "failed": failed, "cancelled": true}));
        return 130;
    }
    let dest = free(&folder, &format!("{stem}_fake"), ".txt");
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        emit(json!({"event": "error", "message": e.to_string(), "code": "failed"}));
        emit(json!({"event": "end", "ok": 0, "failed": inputs.len()}));
        return 1;
    }
    let all: Vec<String> = good.iter().map(|p| abs(p)).collect();
    emit(json!({"event": "result", "input": all[0], "inputs": all, "output": abs(&dest), "kind": "file",
                "ms": t0.elapsed().as_millis() as u64}));
    emit(json!({"event": "end", "ok": good.len(), "failed": failed}));
    if failed > 0 { 1 } else { 0 }
}

/// `split`: a clip → two byte-for-byte copies (`<stem>_fake1`, `<stem>_fake2`). Ok(None): stopped.
fn split(input: &Path, out: Option<&Path>) -> Result<Option<Vec<PathBuf>>, String> {
    if !is_clip(input) {
        return Err("not a clip this tool can read".into());
    }
    let bytes = std::fs::read(input).map_err(|e| format!("can't read it: {e}"))?;
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = format!(".{}", input.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default());
    let folder = out.map(Path::to_path_buf).unwrap_or_else(|| input.parent().map(Path::to_path_buf).unwrap_or_default());
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut made = vec![];
    for n in 1..=2 {
        let tmp = folder.join(format!(".fake-tool-{}-{stem}-{n}.part", std::process::id()));
        std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
        if !linger(&tmp) {
            return Ok(None);
        }
        if flag("overwrite") {
            std::fs::rename(&tmp, input).map_err(|e| e.to_string())?;
            return Ok(Some(vec![input.to_path_buf()]));
        }
        let dest = free(&folder, &format!("{stem}_fake{n}"), &ext);
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
        made.push(dest);
    }
    Ok(Some(made))
}

fn abs(p: &Path) -> String {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).display().to_string()
}

/// Process one photo. Ok(None): cancelled midway (nothing left behind, unless told to misbehave).
fn one(
    input: &Path,
    brightness: i64,
    invert: bool,
    tint: &str,
    preview: bool,
    out: Option<&Path>,
    params: &serde_json::Map<String, Value>,
) -> Result<Option<PathBuf>, String> {
    let ext = input.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext != "jpg" && ext != "jpeg" {
        return Err("not a photo this tool can read (JPEG only)".into());
    }
    let bytes = std::fs::read(input).map_err(|e| format!("can't read it: {e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|_| "not a photo this tool can read".to_string())?;
    let mut rgb = img.to_rgb8();
    if preview {
        let (w, h) = rgb.dimensions();
        let s = 512.0 / w.max(h) as f32;
        if s < 1.0 {
            rgb = image::imageops::resize(&rgb, (w as f32 * s) as u32, (h as f32 * s) as u32, image::imageops::FilterType::Triangle);
        }
    }
    for p in rgb.pixels_mut() {
        for (c, v) in p.0.iter_mut().enumerate() {
            let mut x = *v as i64 + brightness * 255 / 100;
            if tint == "warm" && c == 0 || tint == "cool" && c == 2 {
                x += 25;
            }
            let x = x.clamp(0, 255) as u8;
            *v = if invert { 255 - x } else { x };
        }
    }
    let keep = !flag("no-metadata");
    let xmp = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:shotseer=\"http://shotseer.github.io/ns/1.0/\" xmp:CreatorTool=\"fake-tool 0.1.0\" \
         shotseer:Tool=\"{}\"/></rdf:RDF></x:xmpmeta>",
        Value::Object(params.clone()).to_string().replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
    );
    let (exif, icc) = (jpeg::exif(&bytes), jpeg::icc(&bytes));
    let (w, h) = rgb.dimensions();
    let enc = jpeg::encode(
        rgb.as_raw(),
        w as u16,
        h as u16,
        90,
        exif.as_deref().filter(|_| keep),
        icc.as_deref().filter(|_| keep),
        keep.then_some(&xmp).map(String::as_str),
    )
    .map_err(|e| e.to_string())?;

    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = if preview {
        std::env::temp_dir().join("shotseer-fake-tool-previews")
    } else {
        out.map(Path::to_path_buf).unwrap_or_else(|| input.parent().map(Path::to_path_buf).unwrap_or_default())
    };
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let tmp = folder.join(format!(".fake-tool-{}-{stem}.part", std::process::id()));
    std::fs::write(&tmp, &enc).map_err(|e| e.to_string())?;
    // Slow: the partial file sits on disk while it "works", so a cancel lands mid-file.
    let mut left = slow_ms();
    while left > 0 {
        if stopped() {
            if !flag("leave-partial") {
                let _ = std::fs::remove_file(&tmp);
            }
            return Ok(None);
        }
        let d = left.min(20);
        std::thread::sleep(Duration::from_millis(d));
        left -= d;
    }
    if flag("overwrite") && !preview {
        std::fs::rename(&tmp, input).map_err(|e| e.to_string())?;
        return Ok(Some(input.to_path_buf()));
    }
    let suffix = if preview { "_fake_preview" } else { "_fake" };
    let mut dest = folder.join(format!("{stem}{suffix}.{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = folder.join(format!("{stem}{suffix} ({n}).{ext}"));
        n += 1;
    }
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(Some(dest))
}
