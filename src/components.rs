//! Downloadable components, installed on the fly at their latest versions (like SVP's installer):
//!
//! * **ffmpeg** — video previews. Skipped when an up-to-date ffmpeg is already on PATH.
//! * **AI runtime** — ONNX Runtime. On a PC with an NVIDIA GPU: the CUDA build plus NVIDIA's
//!   CUDA / cuDNN / cuBLAS runtime (the exact packages ONNX Runtime asks for, from PyPI);
//!   otherwise the DirectML build (any DirectX 12 GPU). Core ML on macOS, CPU elsewhere.
//! * **AI model** — SigLIP 2 (onnx-community export on Hugging Face), fp16 for GPUs.
//!
//! Everything lands in `<data>/siftshot/components/<id>/` with a `component.json` saying which
//! version is there. [`check`] asks the internet what's newest; [`install`] fetches what's missing
//! or out of date. Nothing here runs unless the user asks (setup screen or Settings → Components).

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use ts_rs::TS;

pub const FFMPEG: &str = "ffmpeg";
pub const RUNTIME: &str = "ai-runtime";
pub const MODEL: &str = "ai-model";
const HF_REPO: &str = "onnx-community/siglip2-base-patch16-512-ONNX";
const UA: &str = concat!("siftshot/", env!("CARGO_PKG_VERSION"), " (+https://github.com/siftshot)");

pub fn root() -> PathBuf {
    std::env::var_os("SIFTSHOT_COMPONENTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("siftshot").join("components"))
}

pub fn dir(id: &str) -> PathBuf {
    root().join(id)
}

/// What's on disk for a component.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Installed {
    pub version: String,
    /// Human summary of what came down, e.g. "onnxruntime-gpu 1.32.0, nvidia-cudnn-cu13 9.28.1.4, …".
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub files: Vec<String>,
}

/// What's installed for `id`, only if every file it lists is still there (a half-deleted or
/// antivirus-quarantined install counts as missing, so it's reinstalled rather than half-used).
pub fn installed(id: &str) -> Option<Installed> {
    recover(id);
    let i: Installed = serde_json::from_slice(&std::fs::read(dir(id).join("component.json")).ok()?).ok()?;
    i.files.iter().all(|f| dir(id).join(f).is_file()).then_some(i)
}

/// Finish or undo an install that was interrupted mid-swap: a parked `.old` with no current
/// version is put back; leftover staging folders are removed.
fn recover(id: &str) {
    let (target, old, stage) = (dir(id), root().join(format!("{id}.old")), root().join(format!("{id}.new")));
    if !target.join("component.json").is_file() && old.join("component.json").is_file() {
        let _ = std::fs::remove_dir_all(&target);
        let _ = std::fs::rename(&old, &target);
    } else if target.join("component.json").is_file() {
        let _ = std::fs::remove_dir_all(&old); // was in use when last replaced
    }
    let _ = std::fs::remove_dir_all(stage);
}

/// One row of the components list.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export, rename = "ComponentStatus")]
pub struct Status {
    pub id: &'static str,
    pub title: &'static str,
    pub purpose: &'static str,
    pub installed: Option<String>,
    pub latest: Option<String>,
    /// Download size of the latest version, bytes.
    pub size: u64,
    /// "ok" (up to date) | "install" | "update" | "system" (a good copy is already on this PC) | "error"
    pub action: &'static str,
    pub note: Option<String>,
    #[serde(skip)]
    plan: Option<Plan>,
}

#[derive(Debug, Clone)]
enum Plan {
    /// Download a zip and keep the files whose names match.
    Zip { url: String, keep: Vec<&'static str>, sha256: Option<String> },
    /// Download wheels (zips) and keep every shared library in them, flattened.
    Wheels(Vec<(String, String, Option<String>)>),
    /// Download single files: (url, saved name, sha256).
    Files(Vec<(String, String, Option<String>)>),
    /// Take only the tensors whose names start with `prefix` out of a remote safetensors file
    /// (one HTTP range request, as they're stored together) and save them as `file`.
    TensorSlice { url: String, prefix: String, file: String },
}

// ---------- hardware ----------

/// An NVIDIA driver is installed (so the CUDA build can run).
pub fn has_nvidia() -> bool {
    if let Ok(v) = std::env::var("SIFTSHOT_GPU") {
        return v.eq_ignore_ascii_case("nvidia");
    }
    #[cfg(windows)]
    {
        let sys = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        sys.join("System32").join("nvcuda.dll").is_file()
    }
    #[cfg(not(windows))]
    {
        Path::new("/proc/driver/nvidia/version").exists() || which("nvidia-smi").is_some()
    }
}

fn which(exe: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) { vec![format!("{exe}.exe")] } else { vec![exe.to_string()] };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // An app opened from Finder gets a minimal PATH: look where Homebrew and MacPorts put tools too.
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    }
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

fn quiet(exe: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

// ---------- where things are ----------

/// The ffmpeg to use: ours if installed, else the system's.
pub fn ffmpeg_path() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let ours = dir(FFMPEG).join(exe);
    if ours.is_file() {
        return Some(ours);
    }
    which("ffmpeg")
}

/// A system ffmpeg's version as (major, minor), e.g. "ffmpeg version n8.1-7-g…" → (8, 1).
fn ffmpeg_version(exe: &Path) -> Option<(u32, u32)> {
    let out = quiet(exe).arg("-version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let first = String::from_utf8_lossy(&out.stdout).lines().next()?.to_string();
    let v = first.split_whitespace().nth(2)?.trim_start_matches('n');
    let mut it = v.split(|c: char| !c.is_ascii_digit());
    Some((it.next()?.parse().ok()?, it.next().and_then(|m| m.parse().ok()).unwrap_or(0)))
}

/// Folder holding onnxruntime + provider libraries, if the component is installed.
pub fn runtime_dir() -> Option<PathBuf> {
    let d = dir(RUNTIME);
    installed(RUNTIME).is_some().then_some(d)
}

/// The model file from the component, if installed.
pub fn model_file() -> Option<PathBuf> {
    let i = installed(MODEL)?;
    i.files.first().map(|f| dir(MODEL).join(f)).filter(|p| p.is_file())
}

// ---------- network ----------

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(None)
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(60)))
        .user_agent(UA)
        .build()
        .into()
}

fn get_json(url: &str) -> Result<Value> {
    let mut r = agent().get(url).header("Accept", "application/json").call().with_context(|| format!("GET {url}"))?;
    let s = r.body_mut().with_config().limit(64 << 20).read_to_string()?;
    Ok(serde_json::from_str(&s)?)
}

/// Download to `dest` (via a .part file), reporting bytes as they arrive; with `sha256`, the
/// content must match it (else nothing is kept).
fn download(url: &str, dest: &Path, sha256: Option<&str>, progress: &mut dyn FnMut(u64)) -> Result<()> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    let tmp = dest.with_extension("part");
    let mut r = agent().get(url).call().with_context(|| format!("GET {url}"))?;
    let mut body = r.body_mut().with_config().limit(u64::MAX).reader();
    let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        h.update(&buf[..n]);
        progress(n as u64);
    }
    f.flush()?;
    drop(f);
    if let Some(want) = sha256.filter(|w| !w.is_empty()) {
        let got = h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
        if !got.eq_ignore_ascii_case(want) {
            let _ = std::fs::remove_file(&tmp);
            bail!("{url} didn't match its published checksum (damaged or tampered download)");
        }
    }
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

// ---------- latest versions ----------

fn plat_wheel_tag() -> &'static str {
    if cfg!(windows) {
        "win_amd64"
    } else if cfg!(target_os = "macos") {
        "macosx"
    } else {
        "manylinux"
    }
}

#[derive(Debug, Clone)]
struct Wheel {
    name: String,
    version: String,
    url: String,
    size: u64,
    sha256: Option<String>,
}

fn vparse(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect()
}

/// `~=13.0` → [13.0, 14); `~=9.0` → [9.0, 10); `>=x` → [x, ∞); `==x` → x only.
fn satisfies(v: &str, spec: &str) -> bool {
    let v = vparse(v);
    spec.split(',').map(str::trim).filter(|s| !s.is_empty()).all(|s| {
        if let Some(x) = s.strip_prefix("~=") {
            let x = vparse(x);
            let mut hi = x[..x.len().saturating_sub(1).max(1)].to_vec();
            if let Some(l) = hi.last_mut() {
                *l += 1;
            }
            v >= x && v < hi
        } else if let Some(x) = s.strip_prefix(">=") {
            v >= vparse(x)
        } else if let Some(x) = s.strip_prefix("==") {
            match x.strip_suffix(".*") {
                Some(prefix) => v.starts_with(&vparse(prefix)), // ==12.8.* : any 12.8.x
                None => v == vparse(x),
            }
        } else if let Some(x) = s.strip_prefix("<=") {
            v <= vparse(x)
        } else if let Some(x) = s.strip_prefix('<') {
            v < vparse(x)
        } else if let Some(x) = s.strip_prefix('>') {
            v > vparse(x)
        } else {
            true
        }
    })
}

/// Newest release of a PyPI package (matching `spec`) that has a wheel for this platform.
fn pypi_latest(name: &str, spec: &str) -> Result<(Wheel, Value)> {
    let j = get_json(&format!("https://pypi.org/pypi/{name}/json"))?;
    let rel = j["releases"].as_object().ok_or_else(|| anyhow!("{name}: no releases"))?;
    let mut versions: Vec<&String> =
        rel.keys().filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.') && satisfies(v, spec)).collect();
    versions.sort_by_key(|v| vparse(v));
    let py = ["cp313", "cp312", "py3"];
    for v in versions.into_iter().rev() {
        let files = rel[v].as_array().cloned().unwrap_or_default();
        let pick = files.iter().filter(|f| {
            let n = f["filename"].as_str().unwrap_or("");
            n.ends_with(".whl")
                && n.contains(plat_wheel_tag())
                && (n.contains("x86_64") || n.contains("amd64") || n.contains("arm64") || n.contains("universal"))
                && !f["yanked"].as_bool().unwrap_or(false)
        });
        // Prefer an abi-independent wheel, then the newest CPython one (the DLLs are the same).
        let best = pick.min_by_key(|f| {
            let n = f["filename"].as_str().unwrap_or("");
            py.iter().position(|p| n.contains(&format!("-{p}-"))).unwrap_or(9)
        });
        if let Some(f) = best {
            let meta = get_json(&format!("https://pypi.org/pypi/{name}/{v}/json"))?;
            return Ok((
                Wheel {
                    name: name.into(),
                    version: v.clone(),
                    url: f["url"].as_str().unwrap_or("").into(),
                    size: f["size"].as_u64().unwrap_or(0),
                    sha256: f["digests"]["sha256"].as_str().map(str::to_string),
                },
                meta,
            ));
        }
    }
    bail!("{name}: no {} wheel for {spec}", plat_wheel_tag())
}

/// ONNX Runtime and, for the CUDA build, every NVIDIA package it (transitively) asks for.
fn resolve_runtime(nvidia: bool) -> Result<Vec<Wheel>> {
    let top = if cfg!(target_os = "macos") || cfg!(not(any(windows, target_os = "linux"))) {
        "onnxruntime"
    } else if nvidia {
        "onnxruntime-gpu"
    } else if cfg!(windows) {
        "onnxruntime-directml"
    } else {
        "onnxruntime"
    };
    let extras: HashSet<&str> = ["cuda", "cudnn"].into_iter().collect();
    let mut out: Vec<Wheel> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: Vec<(String, String)> = vec![(top.into(), String::new())];
    while let Some((name, spec)) = queue.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let (w, meta) = pypi_latest(&name, &spec)?;
        for req in meta["info"]["requires_dist"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let (body, marker) = req.split_once(';').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((req.trim(), ""));
            let n: String = body.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.').collect();
            // Only NVIDIA's runtime libraries; Python packages (numpy, protobuf…) aren't needed outside Python.
            if !n.starts_with("nvidia-") {
                continue;
            }
            let wanted = marker.is_empty()
                || extras.iter().any(|x| marker.contains(&format!("extra == \"{x}\"")) || marker.contains(&format!("extra == '{x}'")))
                || (cfg!(windows) && (marker.contains("Windows") || marker.contains("win32")) && !marker.contains("extra"));
            let excluded = marker.contains("platform_system == \"Linux\"")
                || marker.contains("sys_platform == \"linux\"")
                || marker.contains("Darwin");
            if wanted && !excluded {
                let spec = body[n.len()..].trim().trim_matches(['(', ')']).to_string();
                queue.push((n, spec));
            }
        }
        out.push(w);
    }
    Ok(out)
}

/// Newest BtbN LGPL ffmpeg release build for Windows: (version "8.1", build date, url, size).
fn ffmpeg_latest() -> Result<(String, String, String, u64, Option<String>)> {
    let j = get_json("https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/latest")?;
    // (version key, version, date, url, size, sha256)
    type Build = (Vec<u64>, String, String, String, u64, Option<String>);
    let mut best: Option<Build> = None;
    for a in j["assets"].as_array().into_iter().flatten() {
        let n = a["name"].as_str().unwrap_or("");
        // ffmpeg-n8.1-latest-win64-lgpl-8.1.zip
        let Some(rest) = n.strip_prefix("ffmpeg-n") else { continue };
        if !n.ends_with(".zip") || !n.contains("-latest-win64-lgpl-") || n.contains("shared") {
            continue;
        }
        let ver = rest.split('-').next().unwrap_or("").to_string();
        let key = vparse(&ver);
        if best.as_ref().is_none_or(|b| key > b.0) {
            let date = a["updated_at"].as_str().unwrap_or("").get(..10).unwrap_or("").to_string();
            let sha = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string);
            best = Some((key, ver, date, a["browser_download_url"].as_str().unwrap_or("").into(), a["size"].as_u64().unwrap_or(0), sha));
        }
    }
    let b = best.ok_or_else(|| anyhow!("no ffmpeg build found"))?;
    Ok((b.1, b.2, b.3, b.4, b.5))
}

// ---------- check ----------

/// What's installed, what's newest, and what to do — one row per component. Needs the internet.
pub fn check() -> Vec<Status> {
    let mut out = Vec::new();
    let nvidia = has_nvidia();

    // ffmpeg
    let mut s = Status {
        id: FFMPEG,
        title: "ffmpeg",
        purpose: "Video previews in the true colours of your footage",
        installed: installed(FFMPEG).map(|i| i.version),
        latest: None,
        size: 0,
        action: "ok",
        note: None,
        plan: None,
    };
    if cfg!(windows) {
        match ffmpeg_latest() {
            Ok((ver, date, url, size, sha256)) => {
                // BtbN rebuilds each release branch nightly: the version is what counts, not the build date.
                let latest = ver.clone();
                let _ = date;
                let sys = which("ffmpeg").and_then(|p| ffmpeg_version(&p).map(|v| (p, v)));
                let want = vparse(&ver);
                s.latest = Some(latest.clone());
                s.size = size;
                if s.installed.is_none() && sys.as_ref().is_some_and(|(_, v)| vec![v.0 as u64, v.1 as u64] >= want) {
                    let (p, v) = sys.unwrap();
                    s.action = "system";
                    s.note = Some(format!("Using ffmpeg {}.{} already on this PC ({})", v.0, v.1, p.display()));
                } else {
                    s.action = match &s.installed {
                        None => "install",
                        Some(i) if *i != latest => "update",
                        _ => "ok",
                    };
                    s.plan = Some(Plan::Zip { url, keep: vec!["ffmpeg.exe", "ffprobe.exe", "LICENSE.txt"], sha256 });
                }
            }
            Err(e) => {
                s.action = if s.installed.is_some() { "ok" } else { "error" };
                s.note = Some(format!("Couldn't check for ffmpeg: {e:#}"));
            }
        }
    } else if cfg!(target_os = "macos") {
        match ffmpeg_latest_mac() {
            Ok((ver, url)) => {
                let want = vparse(&ver);
                let sys = which("ffmpeg").and_then(|p| ffmpeg_version(&p).map(|v| (p, v)));
                s.latest = Some(ver.clone());
                s.size = 30 << 20;
                if s.installed.is_none()
                    && sys.as_ref().is_some_and(|(_, v)| vec![v.0 as u64, v.1 as u64] >= want[..2.min(want.len())].to_vec())
                {
                    let (p, v) = sys.unwrap();
                    s.action = "system";
                    s.note = Some(format!("Using ffmpeg {}.{} already on this Mac ({})", v.0, v.1, p.display()));
                } else {
                    s.action = match &s.installed {
                        None => "install",
                        Some(i) if *i != ver => "update",
                        _ => "ok",
                    };
                    s.plan = Some(Plan::Zip { url, keep: vec!["ffmpeg", "ffprobe"], sha256: None });
                }
            }
            Err(e) => {
                s.action = if s.installed.is_some() { "ok" } else { "error" };
                s.note = Some(format!("Couldn't check for ffmpeg: {e:#}"));
            }
        }
    } else if let Some(p) = which("ffmpeg") {
        s.action = "system";
        s.note = Some(format!("Using {}", p.display()));
    } else {
        s.action = "error";
        s.note = Some(if cfg!(target_os = "macos") {
            "Install ffmpeg with Homebrew: brew install ffmpeg".into()
        } else {
            "Install ffmpeg with your package manager".into()
        });
    }
    out.push(s);

    // AI runtime (on a Mac the model runs on MLX, which is built into Siftshot)
    if cfg!(target_os = "macos") {
        out.push(Status {
            id: RUNTIME,
            title: "AI engine (MLX)",
            purpose: "Apple's MLX, built into Siftshot: runs the AI on the Apple silicon GPU",
            installed: Some("built in".into()),
            latest: None,
            size: 0,
            action: "ok",
            note: None,
            plan: None,
        });
        out.push(mac_model());
        return out;
    }
    let mut s = Status {
        id: RUNTIME,
        title: if nvidia {
            "AI runtime (NVIDIA CUDA)"
        } else if cfg!(windows) {
            "AI runtime (DirectML)"
        } else {
            "AI runtime"
        },
        purpose: if nvidia {
            "ONNX Runtime with NVIDIA CUDA, cuDNN and cuBLAS: runs the AI on your GeForce/RTX card"
        } else {
            "ONNX Runtime: runs the AI on your graphics card"
        },
        installed: installed(RUNTIME).map(|i| i.version),
        latest: None,
        size: 0,
        action: "ok",
        note: None,
        plan: None,
    };
    match resolve_runtime(nvidia) {
        Ok(wheels) => {
            let latest = wheels.iter().map(|w| format!("{} {}", w.name, w.version)).collect::<Vec<_>>().join(", ");
            s.size = wheels.iter().map(|w| w.size).sum();
            s.action = match &s.installed {
                None => "install",
                Some(i) if *i != latest => "update",
                _ => "ok",
            };
            s.latest = Some(latest);
            s.plan = Some(Plan::Wheels(wheels.into_iter().map(|w| (w.url, format!("{}-{}", w.name, w.version), w.sha256)).collect()));
        }
        Err(e) => {
            s.action = if s.installed.is_some() { "ok" } else { "error" };
            s.note = Some(format!("Couldn't check for ONNX Runtime: {e:#}"));
        }
    }
    out.push(s);

    // AI model
    let file = if nvidia || cfg!(windows) || cfg!(target_os = "macos") { "vision_model_fp16.onnx" } else { "vision_model.onnx" };
    let mut s = Status {
        id: MODEL,
        title: "AI model (SigLIP 2)",
        purpose: "Google's SigLIP 2 image model: search, tags and learning your taste",
        installed: installed(MODEL).map(|i| i.version),
        latest: None,
        size: 0,
        action: "ok",
        note: None,
        plan: None,
    };
    // Versioned by the file's own checksum, so repo edits (README, other files) don't re-download it.
    match get_json(&format!("https://huggingface.co/api/models/{HF_REPO}/tree/main/onnx")) {
        Ok(j) => {
            let entry = j.as_array().into_iter().flatten().find(|f| f["path"].as_str() == Some(&format!("onnx/{file}")));
            match entry {
                Some(f) => {
                    let full = f["lfs"]["oid"].as_str().map(str::to_string); // LFS oid = the file's sha256
                    let oid = full.as_deref().or(f["oid"].as_str()).unwrap_or("").get(..12).unwrap_or("").to_string();
                    let latest = format!("{file} @ {oid}");
                    s.size = f["size"].as_u64().unwrap_or(0);
                    s.action = match &s.installed {
                        None => "install",
                        Some(i) if *i != latest => "update",
                        _ => "ok",
                    };
                    s.latest = Some(latest);
                    s.plan = Some(Plan::Files(vec![(
                        format!("https://huggingface.co/{HF_REPO}/resolve/main/onnx/{file}"),
                        file.to_string(),
                        full,
                    )]));
                }
                None => {
                    s.action = if s.installed.is_some() { "ok" } else { "error" };
                    s.note = Some(format!("{file} is no longer in {HF_REPO}"));
                }
            }
        }
        Err(e) => {
            s.action = if s.installed.is_some() { "ok" } else { "error" };
            s.note = Some(format!("Couldn't check Hugging Face: {e:#}"));
        }
    }
    out.push(s);
    out
}

/// Newest native Apple Silicon ffmpeg from osxexperts.net (VideoToolbox enabled): (version, url).
fn ffmpeg_latest_mac() -> Result<(String, String)> {
    let mut r = agent().get("https://www.osxexperts.net/").call()?;
    let page = r.body_mut().with_config().limit(8 << 20).read_to_string()?;
    let mut best: Option<(Vec<u64>, String)> = None;
    for part in page.split("ffmpeg").skip(1) {
        // …/ffmpeg902arm.zip → "902" → 9.0.2
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        if digits.len() < 2 || !part[digits.len()..].starts_with("arm.zip") {
            continue;
        }
        // One digit per part, except a two-digit major from 10 on ("1001" → 10.0.1).
        let d: Vec<u64> = digits.chars().map(|c| c.to_digit(10).unwrap_or(0) as u64).collect();
        let ver: Vec<u64> = if d[0] == 1 && d.len() >= 3 { [vec![10 + d[1]], d[2..].to_vec()].concat() } else { d };
        if best.as_ref().is_none_or(|b| ver > b.0) {
            best = Some((ver, digits));
        }
    }
    let (ver, digits) = best.ok_or_else(|| anyhow!("no Apple Silicon ffmpeg build listed"))?;
    let v = ver.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
    debug_assert!(!v.is_empty());
    Ok((v, format!("https://www.osxexperts.net/ffmpeg{digits}arm.zip")))
}

pub const MAC_MODEL_FILE: &str = "siglip2-vision.safetensors";
const GOOGLE_REPO: &str = "google/siglip2-base-patch16-512";

/// The model for MLX: the vision half of Google's original weights, fetched as one slice.
fn mac_model() -> Status {
    let mut s = Status {
        id: MODEL,
        title: "AI model (SigLIP 2)",
        purpose: "Google's SigLIP 2 image model: search, tags and learning your taste",
        installed: installed(MODEL).map(|i| i.version),
        latest: None,
        size: 0,
        action: "ok",
        note: None,
        plan: None,
    };
    let url = format!("https://huggingface.co/{GOOGLE_REPO}/resolve/main/model.safetensors");
    let r = (|| -> Result<(String, u64)> {
        let j = get_json(&format!("https://huggingface.co/api/models/{GOOGLE_REPO}/tree/main"))?;
        let f = j
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["path"] == "model.safetensors")
            .ok_or_else(|| anyhow!("model.safetensors not found"))?;
        let oid = f["lfs"]["oid"].as_str().unwrap_or("").get(..12).unwrap_or("").to_string();
        let (_, a, b, _) = slice_header(&url, "vision_model.")?;
        Ok((format!("vision @ {oid}"), b - a))
    })();
    match r {
        Ok((latest, size)) => {
            s.action = match &s.installed {
                None => "install",
                Some(i) if *i != latest => "update",
                _ => "ok",
            };
            s.latest = Some(latest);
            s.size = size;
            s.plan = Some(Plan::TensorSlice { url, prefix: "vision_model.".into(), file: MAC_MODEL_FILE.into() });
        }
        Err(e) => {
            s.action = if s.installed.is_some() { "ok" } else { "error" };
            s.note = Some(format!("Couldn't check Hugging Face: {e:#}"));
        }
    }
    s
}

// ---------- install ----------

/// Progress: (component id, bytes done, bytes total, what's happening).
pub type Progress<'a> = &'a mut dyn FnMut(&str, u64, u64, &str);

/// Install or update every component in `rows` whose action is "install" or "update".
pub fn install(rows: &[Status], progress: Progress) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for s in rows.iter().filter(|s| matches!(s.action, "install" | "update")) {
        let Some(plan) = &s.plan else { continue };
        install_one(s, plan, progress).with_context(|| format!("installing {}", s.title))?;
        done.push(s.id.to_string());
    }
    Ok(done)
}

fn install_one(s: &Status, plan: &Plan, progress: Progress) -> Result<()> {
    let id = s.id;
    // One installer at a time across processes (the app and the CLI share this folder).
    std::fs::create_dir_all(root())?;
    let lock = std::fs::File::create(root().join(format!("{id}.lock")))?;
    if lock.try_lock().is_err() {
        bail!("{} is already being installed by another siftshot", s.title);
    }
    let latest = s.latest.clone().unwrap_or_default();
    // Build in a fresh folder, then swap it in, so a failed download never breaks a working install.
    let target = dir(id);
    let stage = root().join(format!("{id}.new"));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    let total = s.size.max(1);
    let mut got = 0u64;
    let mut files: Vec<String> = Vec::new();

    let detail = match plan {
        Plan::Files(list) => {
            for (url, name, sha) in list {
                progress(id, got, total, &format!("Downloading {name}"));
                download(url, &stage.join(name), sha.as_deref(), &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
                files.push(name.clone());
            }
            HF_REPO.to_string()
        }
        Plan::TensorSlice { url, prefix, file } => {
            progress(id, 0, total, "Downloading the model");
            tensor_slice(url, prefix, &stage.join(file), &mut |n| {
                got += n;
                progress(id, got, total, "");
            })?;
            files.push(file.clone());
            url.clone()
        }
        Plan::Zip { url, keep, sha256 } => {
            let zip = root().join(format!("{id}.zip"));
            progress(id, 0, total, "Downloading");
            download(url, &zip, sha256.as_deref(), &mut |n| {
                got += n;
                progress(id, got, total, "");
            })?;
            progress(id, got, total, "Unpacking");
            files = extract(&zip, &stage, |n| keep.iter().any(|k| n.eq_ignore_ascii_case(k)))?;
            let _ = std::fs::remove_file(&zip);
            url.rsplit('/').next().unwrap_or("").to_string()
        }
        Plan::Wheels(list) => {
            let mut names = Vec::new();
            for (url, label, sha) in list {
                let whl = root().join(format!("{label}.whl"));
                progress(id, got, total, &format!("Downloading {label}"));
                download(url, &whl, sha.as_deref(), &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
                progress(id, got, total, &format!("Unpacking {label}"));
                files.extend(extract(&whl, &stage, is_shared_lib)?);
                let _ = std::fs::remove_file(&whl);
                names.push(label.clone());
            }
            names.join(", ")
        }
    };
    let meta = Installed { version: latest, detail, files };
    std::fs::write(stage.join("component.json"), serde_json::to_vec_pretty(&meta)?)?;
    // Swap. A runtime DLL in use (the app has it loaded) can't be replaced; park the old folder.
    let old = root().join(format!("{id}.old"));
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        std::fs::rename(&target, &old).context("the old version is in use — close siftshot's AI work and try again")?;
    }
    if let Err(e) = std::fs::rename(&stage, &target) {
        // Put the working version back rather than leave nothing.
        if old.exists() {
            let _ = std::fs::rename(&old, &target);
        }
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&old);
    progress(id, total, total, "Installed");
    Ok(())
}

/// Read a remote safetensors header; return the (start, end) data span and the header for the
/// tensors named `prefix…`, with offsets rebased to that span.
fn slice_header(url: &str, prefix: &str) -> Result<(u64, u64, u64, serde_json::Map<String, Value>)> {
    let mut r = agent().get(url).header("Range", "bytes=0-7").call()?;
    let mut n = [0u8; 8];
    r.body_mut().as_reader().read_exact(&mut n)?;
    let hlen = u64::from_le_bytes(n);
    let mut r = agent().get(url).header("Range", &format!("bytes=8-{}", 7 + hlen)).call()?;
    let h: Value = serde_json::from_str(&r.body_mut().with_config().limit(hlen + 1).read_to_string()?)?;
    let mut picked: Vec<(String, Value)> = h
        .as_object()
        .ok_or_else(|| anyhow!("bad safetensors header"))?
        .iter()
        .filter(|(k, _)| k.starts_with(prefix))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if picked.is_empty() {
        bail!("no {prefix}* tensors in {url}");
    }
    let off = |v: &Value, i: usize| v["data_offsets"][i].as_u64().unwrap_or(0);
    picked.sort_by_key(|(_, v)| off(v, 0));
    let (start, end) = (off(&picked[0].1, 0), off(&picked[picked.len() - 1].1, 1));
    let mut out = serde_json::Map::new();
    for (k, mut v) in picked {
        let (a, b) = (off(&v, 0) - start, off(&v, 1) - start);
        v["data_offsets"] = serde_json::json!([a, b]);
        out.insert(k, v);
    }
    Ok((8 + hlen, start, end, out))
}

fn tensor_slice(url: &str, prefix: &str, dest: &Path, progress: &mut dyn FnMut(u64)) -> Result<()> {
    let (base, start, end, header) = slice_header(url, prefix)?;
    let span = end - start;
    if header.values().map(|v| v["data_offsets"][1].as_u64().unwrap_or(0) - v["data_offsets"][0].as_u64().unwrap_or(0)).sum::<u64>() != span
    {
        bail!("{prefix}* tensors aren't stored together; can't take them in one piece");
    }
    let mut hjson = serde_json::to_vec(&Value::Object(header))?;
    while hjson.len() % 8 != 0 {
        hjson.push(b' ');
    }
    let tmp = dest.with_extension("part");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    f.write_all(&(hjson.len() as u64).to_le_bytes())?;
    f.write_all(&hjson)?;
    let mut r = agent().get(url).header("Range", &format!("bytes={}-{}", base + start, base + end - 1)).call()?;
    let mut body = r.body_mut().with_config().limit(u64::MAX).reader();
    let mut buf = vec![0u8; 1 << 20];
    let mut got = 0u64;
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        got += n as u64;
        progress(n as u64);
    }
    f.flush()?;
    drop(f);
    if got != span {
        bail!("download cut short ({got} of {span} bytes)");
    }
    std::fs::rename(tmp, dest)?;
    Ok(())
}

fn is_shared_lib(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".dll") || n.ends_with(".dylib") || n.contains(".so")
}

/// Unzip the entries whose file name passes `want` into `dest`, flattened. Returns the names written.
fn extract(zip: &Path, dest: &Path, want: impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let mut a = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut out = Vec::new();
    for i in 0..a.len() {
        let mut e = a.by_index(i)?;
        if e.is_dir() {
            continue;
        }
        let Some(name) = e.enclosed_name().and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned())) else { continue };
        if !want(&name) {
            continue;
        }
        let mut f = std::fs::File::create(dest.join(&name))?;
        std::io::copy(&mut e, &mut f)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o755));
        }
        out.push(name);
    }
    Ok(out)
}

/// One-line summary for logs / the CLI.
pub fn describe(rows: &[Status]) -> String {
    let mut m = BTreeMap::new();
    for s in rows {
        m.insert(s.id, format!("{:<26} {:<8} {}", s.title, s.action, s.latest.clone().or(s.note.clone()).unwrap_or_default()));
    }
    m.into_values().collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_specs() {
        assert!(satisfies("13.0.88", "~=13.0"));
        assert!(!satisfies("14.0", "~=13.0"));
        assert!(satisfies("9.28.1.4", "~=9.0"));
        assert!(!satisfies("8.9", "~=9.0"));
        assert!(satisfies("12.9.1.4", ">=12.0,<13"));
        assert!(satisfies("1.32.0", ""));
    }
}

#[cfg(test)]
mod spec_tests {
    use super::satisfies;

    #[test]
    fn pypi_version_specifiers() {
        // Compatible release: ~=13.0 means >=13.0, <14.
        assert!(satisfies("13.0.88", "~=13.0"));
        assert!(!satisfies("14.0.1", "~=13.0"));
        assert!(!satisfies("12.9", "~=13.0"));
        // ~=9.10.2 means >=9.10.2, <9.11.
        assert!(satisfies("9.10.7", "~=9.10.2"));
        assert!(!satisfies("9.11.0", "~=9.10.2"));
        // Ranges and pins.
        assert!(satisfies("1.22.1", ">=1.20, <2"));
        assert!(!satisfies("2.0.0", ">=1.20, <2"));
        assert!(satisfies("12.8.1", "==12.8.*"));
        assert!(!satisfies("12.9.0", "==12.8.*"));
        assert!(satisfies("3.0", ""));
        assert!(satisfies("2.0", "<=2.0") && !satisfies("2.0", "<2.0") && !satisfies("2.0", ">2.0"));
    }
}
