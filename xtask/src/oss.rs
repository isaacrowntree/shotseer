//! Third-party notices: `THIRD_PARTY_NOTICES.md` (every licence text the shipped binaries owe) and
//! `site/licenses.html` (the same inventory for people), generated from `cargo metadata` and the frontend's
//! `node_modules`, plus the components Shotseer downloads (listed by hand in [`COMPONENTS`]).
//! `cargo xtask notices` writes them; `cargo xtask check` fails when they're stale, and runs cargo-deny
//! (deny.toml) when it's installed. No tools beyond cargo and an installed frontend are needed.

use super::{cargo, root, run, which};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const NOTICES: &str = "THIRD_PARTY_NOTICES.md";
const PAGE: &str = "site/licenses.html";
/// The platforms whose binaries we ship (the Windows app may be built with either toolchain).
const TARGETS: &[&str] = &["aarch64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu"];
/// The workspace crates that end up in the binaries (the CLI is the `shotseer` package's bin).
const SHIPPED: &[&str] = &["shotseer", "shotseer-app"];
/// Frontend packages bundled into the app besides `dependencies`: Svelte's runtime is compiled in.
const BUNDLED_DEV: &[&str] = &["svelte"];
const REPO: &str = "https://github.com/isaacrowntree/shotseer";

/// What Shotseer downloads on request, or builds in from outside Cargo and npm: (name, where from, licence, note).
const COMPONENTS: &[(&str, &str, &str, &str)] = &[
    (
        "ffmpeg, ffprobe (Windows)",
        "BtbN/FFmpeg-Builds, LGPL variant (GitHub)",
        "LGPL-2.1-or-later",
        "Downloaded on request and run as separate programs; never linked or redistributed by Shotseer. Source: ffmpeg.org and the build scripts at github.com/BtbN/FFmpeg-Builds.",
    ),
    (
        "ffmpeg, ffprobe (macOS)",
        "osxexperts.net (Apple Silicon build)",
        "GPL-3.0-or-later (built with --enable-gpl, libx264, libx265)",
        "Downloaded on request and run as separate programs; never linked or redistributed by Shotseer.",
    ),
    ("ONNX Runtime (Windows)", "PyPI onnxruntime-gpu / onnxruntime-directml", "MIT", "Downloaded on request; loaded at run time."),
    (
        "NVIDIA CUDA, cuDNN, cuBLAS … (Windows, NVIDIA GPUs only)",
        "PyPI nvidia-* packages",
        "NVIDIA proprietary licence (NVIDIA Software License Agreement and the CUDA EULA)",
        "Downloaded on request from NVIDIA's PyPI packages under NVIDIA's terms; not redistributed by Shotseer.",
    ),
    (
        "SigLIP 2 image and text encoders, Gemma tokenizer",
        "google/siglip2-base-patch16-512 model.safetensors + tokenizer.json (macOS; tokenizer everywhere); onnx-community/siglip2-base-patch16-512-ONNX (Windows, Linux)",
        "Apache-2.0",
        "Model weights by Google; downloaded on request.",
    ),
    (
        "cloudflared (phone library tunnel connector)",
        "cloudflare/cloudflared GitHub releases",
        "Apache-2.0",
        "Downloaded on request, only once a tunnel mode is chosen for the phone library, checked against GitHub's published SHA-256, and run as a separate program; never linked or redistributed by Shotseer. Source: github.com/cloudflare/cloudflared.",
    ),
    (
        "BiRefNet-portrait (better person cut-outs, macOS)",
        "ZhengPeng7/BiRefNet-portrait on Hugging Face (weights), github.com/ZhengPeng7/BiRefNet (model code, vendored in assets/masks)",
        "MIT",
        "The model code is a trimmed copy of BiRefNet's (MIT, Copyright (c) 2024 ZhengPeng), shipped in the app as assets/masks/birefnet_torch.py; the weights are downloaded on request at a pinned revision and checked against their SHA-256. It runs with PyTorch, torchvision, NumPy and Pillow (BSD-3-Clause, BSD-3-Clause, BSD-3-Clause, MIT-CMU) and their own dependencies (SymPy, mpmath, NetworkX, Jinja2, MarkupSafe, fsspec: BSD-3-Clause; filelock: Unlicense; typing-extensions: PSF-2.0; setuptools: MIT; on Linux also Triton: MIT, and NVIDIA's CUDA libraries (nvidia-*, cuda-*) under NVIDIA's own licence terms), installed from PyPI by uv with hash-checked pins into the component's folder; those packages are never linked or redistributed by Shotseer.",
    ),
    ("YuNet face detector", "opencv/opencv_zoo face_detection_yunet", "MIT", "Downloaded on request (Windows)."),
    (
        "SFace face recognition (People)",
        "opencv/opencv_zoo face_recognition_sface (Hugging Face opencv/face_recognition_sface)",
        "Apache-2.0",
        "Downloaded on request when People is switched on; the model for anyone who uses Shotseer commercially, and the fallback.",
    ),
    (
        "ArcFace face recognition (People; buffalo_l w600k_r50)",
        "deepinsight/insightface GitHub release v0.7 buffalo_l.zip",
        "InsightFace model licence: non-commercial research use only",
        "Not shipped, bundled, hosted or mirrored by Shotseer. Downloaded by the user from InsightFace's own release, checksum-verified, only after they answer that they don't use Shotseer commercially and accept those terms (People settings; ADR 0018).",
    ),
    (
        "MediaPipe Face Mesh V2 and Blendshape V2",
        "fernandotonon/QtMeshEditor-models (ONNX conversions of Google's MediaPipe models)",
        "Apache-2.0 (Google's model cards)",
        "Downloaded on request (Windows).",
    ),
    (
        "SigLIP 2 tag vectors (built in)",
        "models/tags.f32, made from google/siglip2-base-patch16-512's text encoder by models/vocab.py",
        "Apache-2.0",
        "Derived from Google's SigLIP 2; compiled into the library.",
    ),
    ("MLX (macOS, built in)", "ml-explore/mlx, compiled by the mlx-sys crate", "MIT", "Copyright © 2023 Apple Inc."),
    (
        "Velopack updater (Update.exe / UpdateMac, built in)",
        "velopack/velopack, added to the installers by vpk",
        "MIT",
        "Copyright (c) Velopack Ltd.",
    ),
    (
        "LightCraft XMP handoff (tests only)",
        "storytold/lightcraft 4d83814 (sidecar rules, copied into tests/lightcraft/) and storytold/craft-libs b2d2a1e9 (craft-metadata, a dev-dependency)",
        "MIT OR Apache-2.0",
        "Copyright (c) 2026 ArtCraft Team and the LightCraft / craft-libs contributors. Used only by Shotseer's round-trip test (ADR 0019); not part of the binaries.",
    ),
    (
        "Place names (GeoNames cities1000, admin1 codes, country info)",
        "download.geonames.org/export/dump",
        "CC BY 4.0",
        "Place names from GeoNames (https://www.geonames.org), licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/). Downloaded on request and built into an offline index on the user's computer (ADR 0022); credited on the map.",
    ),
    (
        "Map tiles (OpenStreetMap standard layer)",
        "tile.openstreetmap.org, fetched for what is on screen and cached locally",
        "Data: ODbL 1.0, © OpenStreetMap contributors; tiles: CC BY-SA 2.0",
        "Fetched under the OSMF tile usage policy (ADR 0022) while Settings › Map tiles is on; the map shows \"© OpenStreetMap contributors\", linked to openstreetmap.org/copyright. Not redistributed by Shotseer.",
    ),
    (
        "Land outlines (built in)",
        "Natural Earth 1:110m land, simplified (app/frontend/src/lib/land.ts)",
        "Public domain",
        "Made with Natural Earth. Free vector and raster map data @ naturalearthdata.com.",
    ),
    (
        "WebView2Loader.dll (Windows, when present)",
        "Microsoft Edge WebView2 SDK",
        "Microsoft WebView2 SDK licence (redistributable)",
        "Distributed unmodified as a redistributable file.",
    ),
    (
        "Inter 4.1 SemiBold (built in)",
        "rsms/inter release v4.1, extras/ttf/Inter-SemiBold.ttf (assets/fonts/)",
        "SIL Open Font License 1.1",
        "Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter). The font of text watermarks on exports, compiled into the library unmodified; its licence text is below.",
    ),
    (
        "Compact ICC Profiles: sRGB and Display P3, v2 micro (built in)",
        "saucecontrol/Compact-ICC-Profiles (assets/icc/)",
        "CC0 1.0 (public domain)",
        "By Clinton Ingram. The colour profile embedded in exported JPEGs; no notice required, credited with thanks.",
    ),
];

/// Licence texts of files compiled in from outside Cargo and npm (name, file under the repository root).
const BUNDLED_TEXTS: &[(&str, &str)] = &[("Inter 4.1 SemiBold (assets/fonts)", "assets/fonts/OFL.txt")];

/// A package whose licence texts the binaries carry.
struct Pkg {
    eco: &'static str,
    name: String,
    version: String,
    license: String,
    link: String,
    dir: PathBuf,
    authors: Vec<String>,
}

/// `cargo xtask notices`: write both files; `--check`: fail if either is stale.
pub fn notices(check: bool) -> Result<()> {
    let Some((md, html)) = render()? else {
        if check {
            eprintln!("xtask: notices not checked (needs app/frontend/node_modules: run `cargo xtask ui` once)");
            return Ok(());
        }
        bail!("needs app/frontend/node_modules: run `cargo xtask ui` first");
    };
    for (path, text) in [(NOTICES, md), (PAGE, html)] {
        let p = root().join(path);
        if check {
            if std::fs::read_to_string(&p).unwrap_or_default().replace("\r\n", "\n") != text {
                bail!("{path} is stale (dependencies changed): run `cargo xtask notices` and commit it");
            }
        } else {
            std::fs::write(&p, text)?;
            println!("→ {path}");
        }
    }
    Ok(())
}

/// The licence policy (deny.toml) and fresh notices: part of `cargo xtask check`.
pub fn check() -> Result<()> {
    if which("cargo-deny").is_some() {
        run(cargo().args(["deny", "--log-level", "error", "check"]))?;
    } else {
        eprintln!("xtask: cargo-deny not installed (`cargo install --locked cargo-deny`); CI runs it");
    }
    notices(true)
}

/// Copy the licence and the notices into a folder that ships (an installer's pack folder, a bundle's Resources).
pub fn ship(dir: &Path) -> Result<()> {
    for f in ["LICENSE-MIT", "LICENSE-APACHE", NOTICES] {
        std::fs::copy(root().join(f), dir.join(f)).with_context(|| format!("copying {f}"))?;
    }
    Ok(())
}

fn render() -> Result<Option<(String, String)>> {
    let fe = root().join("app/frontend");
    if !fe.join("node_modules").is_dir() {
        return Ok(None);
    }
    let mut pkgs = crates()?;
    pkgs.extend(npm(&fe)?);
    Ok(Some((markdown(&pkgs)?, page(&pkgs)?)))
}

// ---------- inventory ----------

/// Every registry crate reachable from [`SHIPPED`] through normal (not dev or build) dependencies, on any of [`TARGETS`].
fn crates() -> Result<Vec<Pkg>> {
    let mut out: BTreeMap<(String, String), Pkg> = BTreeMap::new();
    for t in TARGETS {
        let o = cargo().args(["metadata", "-q", "--format-version", "1", "--locked", "--filter-platform", t]).output()?;
        if !o.status.success() {
            bail!("cargo metadata: {}", String::from_utf8_lossy(&o.stderr));
        }
        let m: Value = serde_json::from_slice(&o.stdout)?;
        let packages: BTreeMap<&str, &Value> = m["packages"].as_array().context("packages")?.iter().map(|p| (s(&p["id"]), p)).collect();
        let nodes: BTreeMap<&str, &Value> = m["resolve"]["nodes"].as_array().context("resolve")?.iter().map(|n| (s(&n["id"]), n)).collect();
        let mut todo: Vec<&str> =
            packages.values().filter(|p| p["source"].is_null() && SHIPPED.contains(&s(&p["name"]))).map(|p| s(&p["id"])).collect();
        let mut seen: BTreeSet<&str> = todo.iter().copied().collect();
        while let Some(id) = todo.pop() {
            for d in nodes[id]["deps"].as_array().into_iter().flatten() {
                let normal = d["dep_kinds"].as_array().into_iter().flatten().any(|k| k["kind"].is_null());
                if normal && seen.insert(s(&d["pkg"])) {
                    todo.push(s(&d["pkg"]));
                }
            }
        }
        for id in seen {
            let p = packages[id];
            if p["source"].is_null() {
                continue; // our own crates
            }
            let (name, version) = (s(&p["name"]).to_string(), s(&p["version"]).to_string());
            let dir = Path::new(s(&p["manifest_path"])).parent().context("manifest")?.to_path_buf();
            let link = format!("https://crates.io/crates/{name}/{version}");
            let license = p["license"].as_str().unwrap_or("see its licence file").to_string();
            let authors = p["authors"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
            out.entry((name.clone(), version.clone())).or_insert(Pkg { eco: "Rust", name, version, license, link, dir, authors });
        }
    }
    Ok(out.into_values().collect())
}

/// The frontend's runtime packages and everything they depend on, resolved the way Node does.
fn npm(fe: &Path) -> Result<Vec<Pkg>> {
    let root_pkg: Value = serde_json::from_str(&std::fs::read_to_string(fe.join("package.json"))?)?;
    let mut todo: Vec<(PathBuf, String)> = root_pkg["dependencies"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys().cloned())
        .chain(BUNDLED_DEV.iter().map(|s| s.to_string()))
        .map(|n| (fe.to_path_buf(), n))
        .collect();
    let mut out: BTreeMap<(String, String), Pkg> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    while let Some((from, name)) = todo.pop() {
        let dir = node_resolve(&from, &name).with_context(|| format!("npm package {name} (from {})", from.display()))?;
        if !seen.insert(dir.clone()) {
            continue;
        }
        let p: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("package.json"))?)?;
        for dep in p["dependencies"].as_object().into_iter().flat_map(|o| o.keys()) {
            todo.push((dir.clone(), dep.clone()));
        }
        let version = s(&p["version"]).to_string();
        let license = match &p["license"] {
            Value::String(l) => l.clone(),
            Value::Object(o) => o.get("type").and_then(Value::as_str).unwrap_or("see its licence file").to_string(),
            _ => "see its licence file".to_string(),
        };
        let authors = match &p["author"] {
            Value::String(a) => vec![a.clone()],
            Value::Object(o) => o.get("name").and_then(Value::as_str).map(String::from).into_iter().collect(),
            _ => vec![],
        };
        let link = format!("https://www.npmjs.com/package/{name}/v/{version}");
        out.entry((name.clone(), version.clone())).or_insert(Pkg { eco: "npm", name, version, license, link, dir, authors });
    }
    Ok(out.into_values().collect())
}

/// Node's lookup: `<dir>/node_modules/<name>` for the package's real folder and each folder above it.
fn node_resolve(from: &Path, name: &str) -> Option<PathBuf> {
    let real = std::fs::canonicalize(from).ok()?;
    real.ancestors()
        .filter(|d| d.file_name().is_none_or(|n| n != "node_modules"))
        .map(|d| d.join("node_modules").join(name))
        .find(|d| d.join("package.json").is_file())
        .and_then(|d| std::fs::canonicalize(d).ok())
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

// ---------- licence texts ----------

const LICENSE_FILES: &[&str] = &["license", "licence", "copying", "notice", "copyright", "unlicense"];

/// The licence texts a package carries, narrowed to the one we choose when it offers a choice (MIT, then
/// Apache-2.0), plus any NOTICE. Packages that ship no text get the standard one ([`standard`]).
fn texts(p: &Pkg) -> Result<Vec<(String, String)>> {
    // `-sys` crates vendor C/C++ sources (mlx-c, aws-lc, SQLite …) whose own licences sit in sub-folders.
    let depth = if p.name.ends_with("-sys") { 3 } else { 0 };
    let mut files = Vec::new();
    license_files(&p.dir, depth, &mut files)?;
    files.sort();
    let expr = p.license.replace('/', " OR ");
    let choice = !expr.contains("AND") && !expr.contains('(') && expr.contains(" OR ");
    if choice {
        let named = |key: &str| -> Vec<PathBuf> {
            files.iter().filter(|f| f.file_name().unwrap_or_default().to_string_lossy().to_lowercase().contains(key)).cloned().collect()
        };
        let notice: Vec<PathBuf> = named("notice");
        for (spdx, key) in [("MIT", "mit"), ("Apache-2.0", "apache")] {
            if expr.split(" OR ").any(|l| l.trim() == spdx) && !named(key).is_empty() {
                files = named(key).into_iter().chain(notice).collect();
                break;
            }
        }
    }
    let mut out = Vec::new();
    for f in &files {
        let label = f.strip_prefix(&p.dir).unwrap_or(f).to_string_lossy().replace('\\', "/");
        let raw = std::fs::read(f)?;
        let text = String::from_utf8_lossy(&raw).replace("\r\n", "\n");
        let text = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string();
        if !text.is_empty() {
            out.push((label, text));
        }
    }
    if out.is_empty() {
        out.push(standard(p));
    }
    Ok(out)
}

fn license_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in std::fs::read_dir(dir)?.flatten() {
        let f = e.path();
        let n = e.file_name().to_string_lossy().to_lowercase();
        if f.is_file() && LICENSE_FILES.iter().any(|l| n.starts_with(l)) {
            out.push(f);
        } else if depth > 0 && f.is_dir() && !n.starts_with('.') && !["test", "tests", "examples", "docs"].contains(&n.as_str()) {
            license_files(&f, depth - 1, out)?;
        }
    }
    Ok(())
}

/// The standard text for a package that ships none: MIT with its authors, else Apache-2.0, else a pointer.
fn standard(p: &Pkg) -> (String, String) {
    let expr = p.license.replace('/', " OR ");
    let offers = |id: &str| expr.split([' ', '(', ')']).any(|w| w == id);
    if offers("MIT") {
        let who = if p.authors.is_empty() { format!("the {} authors", p.name) } else { p.authors.join(", ") };
        (
            "standard MIT text (the package ships none)".into(),
            include_str!("../licenses/MIT.txt").replace("{copyright}", &who).trim().to_string(),
        )
    } else if offers("Apache-2.0") {
        ("standard Apache-2.0 text (the package ships none)".into(), include_str!("../licenses/Apache-2.0.txt").trim().to_string())
    } else {
        ("no licence text in the package".into(), format!("Licensed under {}; see {}.", p.license, p.link))
    }
}

// ---------- output ----------

fn markdown(pkgs: &[Pkg]) -> Result<String> {
    let mut md = String::new();
    md += "# Third-party notices\n\n";
    md += "<!-- Generated by `cargo xtask notices` from Cargo.lock and app/frontend's installed packages\n";
    md += "     (xtask/src/oss.rs). Don't edit: `cargo xtask check` fails when it's stale. -->\n\n";
    md += "Shotseer is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). Its app and command line tool are built from the open-source\n";
    md += "Rust crates and JavaScript packages listed below, whose licences ask that these notices travel with the\n";
    md += "binaries. The components Shotseer downloads when you ask for them are not part of Shotseer; they keep their\n";
    md += "own licences, listed first. A readable list is on the website: <https://isaacrowntree.com/shotseer/licenses.html>.\n\n";
    md += "## Components\n\n| Component | From | Licence | Notes |\n|---|---|---|---|\n";
    for (name, from, lic, note) in COMPONENTS {
        md += &format!("| {name} | {from} | {lic} | {note} |\n");
    }
    for eco in ["Rust", "npm"] {
        let these: Vec<&Pkg> = pkgs.iter().filter(|p| p.eco == eco).collect();
        let title = if eco == "Rust" { "Rust crates" } else { "JavaScript packages (bundled into the app's interface)" };
        md += &format!("\n## {title} ({})\n\n| Package | Version | Licence |\n|---|---|---|\n", these.len());
        for p in these {
            md += &format!("| [{}]({}) | {} | {} |\n", p.name, p.link, p.version, p.license);
        }
    }
    md += "\nMPL-2.0 packages (cssparser, selectors, dtoa-short, option-ext and others above) are used unmodified; their\n";
    md += "source code is available from the linked crates.io pages.\n";
    // One section per distinct text, naming every package that carries it.
    let mut by_text: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for (who, file) in BUNDLED_TEXTS {
        let raw = std::fs::read(root().join(file)).with_context(|| format!("reading {file}"))?;
        let text = String::from_utf8_lossy(&raw).replace("\r\n", "\n");
        let text = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string();
        let e = by_text.entry(text).or_default();
        e.0.insert(who.to_string());
        e.1.insert(file.to_string());
    }
    for p in pkgs {
        for (file, text) in texts(p)? {
            let e = by_text.entry(text).or_default();
            e.0.insert(format!("{} {}", p.name, p.version));
            e.1.insert(file);
        }
    }
    let mut sections: Vec<(String, String, String)> = by_text
        .into_iter()
        .map(|(text, (who, files))| {
            (who.into_iter().collect::<Vec<_>>().join(", "), files.into_iter().collect::<Vec<_>>().join(", "), text)
        })
        .collect();
    sections.sort();
    md += "\n## Licence texts\n";
    for (who, files, text) in sections {
        let fence = if text.contains("````") { "``````" } else { "````" };
        md += &format!("\n### {who}\n\n{files}:\n\n{fence}text\n{text}\n{fence}\n");
    }
    Ok(md)
}

fn page(pkgs: &[Pkg]) -> Result<String> {
    let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut h = String::from(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<!-- Generated by `cargo xtask notices` (xtask/src/oss.rs) with THIRD_PARTY_NOTICES.md. Don't edit. -->
<title>Shotseer — open-source licences</title>
<meta name="description" content="The open-source software inside Shotseer and the components it downloads, with their licences.">
<meta name="theme-color" content="#0b0b0d">
<link rel="icon" href="img/favicon.png">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Inter+Tight:wght@500;600;700;800&family=Inter:wght@400;500;600&family=JetBrains+Mono:wght@400;500&display=swap" rel="stylesheet">
<link rel="stylesheet" href="style.css">
</head>
<body>

<header class="nav">
  <a class="brand" href="index.html"><img src="img/icon.png" alt="" width="28" height="28">Shotseer</a>
  <nav>
    <a href="index.html#import">Import</a>
    <a href="index.html#cull">Cull</a>
    <a href="index.html#develop">Develop</a>
    <a href="index.html#workflow">Workflow</a>
    <a href="index.html#platforms">Platforms</a>
    <a href="cli.html">CLI</a>
  </nav>
</header>

<main class="cli">
  <section class="cli-head">
    <p class="kicker">Acknowledgements</p>
    <h1>Open-source <span class="grad">licences</span></h1>
"##,
    );
    h += &format!(
        "    <p class=\"lede\">Shotseer is licensed under MIT or Apache-2.0 and built on the work of the projects below. The full licence texts are in \
<a href=\"{REPO}/blob/main/{NOTICES}\"><code>{NOTICES}</code></a>, which also ships with the app.</p>\n  </section>\n"
    );
    h += "  <section>\n";
    // The website's screenshots show real photographs (`cargo xtask site-shots`): credited from the same list.
    let list: Value = serde_json::from_slice(&std::fs::read(root().join(super::site::LIST))?)
        .with_context(|| format!("reading {}", super::site::LIST))?;
    h += "  <article class=\"cmd\" id=\"photographs\">\n    <h2>Photographs on this website</h2>\n";
    h += "    <p>The screenshots on the home page show these photographs from Wikimedia Commons, used under their licences; the screenshots that show them are shared under the same licence. They aren't part of Shotseer.</p>\n    <dl>\n";
    for p in list["photos"].as_array().context("no photos in the list")? {
        let f = |k: &str| esc(p[k].as_str().unwrap_or_default());
        h += &format!(
            "      <dt><a href=\"{}\">{}</a></dt>\n      <dd>by <a href=\"{}\">{}</a> · <a href=\"{}\"><b>{}</b></a></dd>\n",
            f("page"),
            f("file"),
            f("author_url"),
            f("author"),
            f("licence_url"),
            f("licence")
        );
    }
    h += "    </dl>\n  </article>\n";
    h += "  <article class=\"cmd\" id=\"films\">\n    <h2>Films on this website</h2>\n";
    h += "    <p>The clips in the screenshots are a few seconds from each of these films, in the public domain, from Wikimedia Commons. They aren't part of Shotseer.</p>\n    <dl>\n";
    for c in list["clips"].as_array().context("no clips in the list")? {
        let f = |k: &str| esc(c[k].as_str().unwrap_or_default());
        h += &format!(
            "      <dt><a href=\"{}\"><i>{}</i> ({})</a></dt>\n      <dd>{} · <a href=\"{}\"><b>{}</b></a> ({})</dd>\n",
            f("page"),
            f("film"),
            c["year"].as_u64().unwrap_or_default(),
            f("makers"),
            f("licence_url"),
            f("licence"),
            f("licence_tag")
        );
    }
    h += "    </dl>\n  </article>\n";
    h += "  <article class=\"cmd\">\n    <h2>Components</h2>\n    <p>Downloaded when you ask for them (Settings › Updates &amp; components), or built in from outside the package managers.</p>\n    <dl>\n";
    for (name, from, lic, note) in COMPONENTS {
        h += &format!("      <dt>{}</dt>\n      <dd>{} · <b>{}</b>. {}</dd>\n", esc(name), esc(from), esc(lic), esc(note));
    }
    h += "    </dl>\n  </article>\n";
    for eco in ["Rust", "npm"] {
        let these: Vec<&Pkg> = pkgs.iter().filter(|p| p.eco == eco).collect();
        let title = if eco == "Rust" { "Rust crates" } else { "JavaScript packages" };
        h += &format!("  <article class=\"cmd\">\n    <h2>{title} ({})</h2>\n    <dl>\n", these.len());
        for p in these {
            h += &format!(
                "      <dt><a href=\"{}\"><code>{} {}</code></a></dt>\n      <dd>{}</dd>\n",
                esc(&p.link),
                esc(&p.name),
                esc(&p.version),
                esc(&p.license)
            );
        }
        h += "    </dl>\n  </article>\n";
    }
    h += r##"  </section>
</main>

<footer class="foot">
  <div><img src="img/icon.png" alt="" width="20" height="20"> Shotseer · MIT or Apache-2.0 · by <a href="https://isaacrowntree.com">Isaac Rowntree</a></div>
  <div class="muted"><a href="index.html">Home</a> · <a href="cli.html">Command line reference</a> · <a href="licenses.html">Licences</a></div>
</footer>

</body>
</html>
"##;
    Ok(h)
}
