//! shotseer's project tasks, the same on Windows, macOS, Linux and WSL: `cargo xtask <task>`.
//!
//! ```text
//! check            fmt, clippy (library, CLI, app), svelte-check, tests: what CI runs
//! ui               build the frontend (app/dist)
//! app              build the desktop app for this OS (from WSL: for Windows)
//! package [ver]    installers + update feed: Velopack on Windows (also from WSL), Velopack + DMG on macOS
//! e2e [card]       the UI test, real input: Windows (from WSL) or macOS app; --linux: in a container
//! art              render the installer splash and DMG background (headless Edge/Chrome)
//! icons            every app, tray, phone and site icon from the SVGs in app/icons/src (resvg)
//! site-shots       the website's screenshots (site/img/*.webp, og.png): the Linux UI test on real photographs
//!                  from Wikimedia Commons (e2e/site-photos.json); --no-run: only convert the last run's shots
//! gen              regenerate every generated file: bindings, CLI docs, shortcuts page, notices (run after a merge)
//! shortcuts        write site/shortcuts.html from the app's shortcut table (app/frontend/src/lib/keys.ts)
//! notices          write THIRD_PARTY_NOTICES.md and site/licenses.html (licences of everything shipped)
//! mac <task…>      run a task on the Mac build host over SSH (address: $SHOTSEER_MAC or ~/mac)
//! mac-install      build Shotseer from source on this Mac and install it (what ./build-mac.sh runs)
//! cli              the release CLI as target/shotseer-cli, signed like the app (one keychain "Always Allow" lasts)
//! clean [--dry-run] remove stale build outputs from target/ (also done after every build task)
//! fuzz <target> [secs]  fuzz one parser (xmp, onnx, media, sync_request) for secs (60); needs cargo-fuzz
//! perf [--check] [--size 2k|10k|50k]  performance harness: benches + the self-driving app vs docs/research/perf/budgets.toml
//! ```
//! Read CLAUDE.md for the machines and tools these expect.

mod perf;

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

mod icons; // `cargo xtask icons`: app, tray, phone and site icons from app/icons/src
mod macinstall; // stream MACBUILD: `cargo xtask mac-install` (./build-mac.sh)
mod old_name; // the product was called Siftshot until 2026-12-05: the signing record moves once
mod oss; // licences: cargo-deny, THIRD_PARTY_NOTICES.md (stream OSS)
mod site; // the website's screenshots on real photographs (`cargo xtask site-shots`)

const WIN: &str = "x86_64-pc-windows-gnu";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    merge_driver();
    let r = match args.first().map(String::as_str) {
        Some("check") => check(),
        Some("ui") => ui(),
        Some("app") => app(),
        Some("package") => package(args.get(1).cloned()),
        Some("e2e") => {
            let card = args.iter().skip(1).find(|a| !a.starts_with("--")).map(PathBuf::from);
            if args.iter().any(|a| a == "--linux") { e2e_linux(card, &[]) } else { e2e(card) }
        }
        Some("art") => art(),
        Some("icons") => icons::icons(),
        Some("site-shots") => site::shots(args.iter().any(|a| a == "--no-run")),
        Some("gen" | "bindings" | "cli-docs") => generate(),
        Some("shortcuts") => shortcuts(false),
        Some("notices") => oss::notices(args.iter().any(|a| a == "--check")),
        Some("mac") => mac(&args[1..]),
        Some("mac-install") => macinstall::run_task(&args[1..]), // stream MACBUILD
        Some("cli") => macinstall::cli_task(&args[1..]),
        Some("perf") => perf::perf(&args[1..]),
        Some("fuzz") => fuzz(args.get(1).map(String::as_str), args.get(2).map(String::as_str)),
        Some("clean") => sweep(args.iter().any(|a| a == "--dry-run" || a == "-n"), true),
        _ => {
            println!(
                "{}",
                include_str!("main.rs")
                    .lines()
                    .skip(3)
                    .take_while(|l| !l.starts_with("//! ```"))
                    .map(|l| l.trim_start_matches("//! "))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            Ok(())
        }
    };
    if let Err(e) = r {
        eprintln!("xtask: {e:#}");
        std::process::exit(1);
    }
    // Builds leave a new copy of every changed unit behind and cargo never removes the old ones (tens of
    // GB within days): sweep after anything that builds. SHOTSEER_KEEP_BUILDS=1 turns it off.
    let built = matches!(
        args.first().map(String::as_str),
        Some("check" | "app" | "package" | "e2e" | "gen" | "bindings" | "cli-docs" | "mac-install" | "cli")
    );
    // A target folder outside this checkout (CARGO_TARGET_DIR) is shared with other checkouts: their
    // fresh units aren't ours to prune, so only an explicit `cargo xtask clean` sweeps it.
    let shared = std::env::var_os("CARGO_TARGET_DIR").is_some_and(|t| Path::new(&t).is_absolute() && !Path::new(&t).starts_with(root()));
    if built && !shared && std::env::var_os("SHOTSEER_KEEP_BUILDS").is_none() {
        let _ = sweep(false, false);
    }
}

// ---------- stale build outputs ----------

/// The workspace's own packages: rebuilt on every change, so their old units pile up fastest.
const OURS: &[&str] = &["shotseer", "shotseer-app", "shotseer-e2e", "xtask"];
/// Our packages: keep units built in the last day, and always the newest 24 (one per test, binary, example…).
const OURS_DAYS: u64 = 1;
const OURS_KEEP: usize = 24;
/// Dependencies: an old variant goes only after a month, and the newest always stays.
const DEPS_DAYS: u64 = 30;
/// Incremental compilation caches are only a speed-up: older ones go.
const INCREMENTAL_DAYS: u64 = 3;

/// Remove stale build outputs under target/ (cargo's `build/<package>/<hash>` unit folders and `incremental/`),
/// for every profile and target triple. Cargo doesn't record when an output was last *used*, so this goes by age
/// and keeps the newest of each package; anything removed that was still needed is simply rebuilt.
fn sweep(dry_run: bool, verbose: bool) -> Result<()> {
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"));
    let now = std::time::SystemTime::now();
    let age_days = |p: &Path| -> u64 {
        std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).map_or(0, |d| d.as_secs() / 86_400)
    };
    let dirs = |p: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> =
            std::fs::read_dir(p).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
        // Newest first: a unit folder's own time changes when cargo rebuilds into it.
        v.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
        v
    };
    // Profile folders: target/<profile> and target/<triple>/<profile> (the ones with a build/ or incremental/).
    let mut profiles = vec![];
    for d in dirs(&target) {
        if d.join("build").is_dir() || d.join("incremental").is_dir() {
            profiles.push(d);
        } else {
            profiles.extend(dirs(&d).into_iter().filter(|p| p.join("build").is_dir() || p.join("incremental").is_dir()));
        }
    }
    let mut doomed: Vec<PathBuf> = vec![];
    for prof in &profiles {
        for pkg in dirs(&prof.join("build")) {
            let name = pkg.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let units = dirs(&pkg);
            let ours = OURS.contains(&name.as_str());
            let (keep, days) = if ours { (OURS_KEEP, OURS_DAYS) } else { (1, DEPS_DAYS) };
            doomed.extend(units.into_iter().skip(keep).filter(|u| age_days(u) > days));
        }
        doomed.extend(dirs(&prof.join("incremental")).into_iter().filter(|d| age_days(d) > INCREMENTAL_DAYS));
    }
    let size = |p: &Path| -> u64 {
        fn walk(p: &Path) -> u64 {
            std::fs::read_dir(p)
                .map(|r| {
                    r.flatten()
                        .map(|e| match e.file_type() {
                            Ok(t) if t.is_dir() => walk(&e.path()),
                            _ => e.metadata().map(|m| m.len()).unwrap_or(0),
                        })
                        .sum()
                })
                .unwrap_or(0)
        }
        walk(p)
    };
    let bytes: u64 = doomed.iter().map(|d| size(d)).sum();
    if !dry_run {
        for d in &doomed {
            let _ = std::fs::remove_dir_all(d);
        }
    }
    let gb = bytes as f64 / 1e9;
    if verbose || gb >= 0.5 {
        let verb = if dry_run { "would remove" } else { "removed" };
        eprintln!("xtask clean: {verb} {} stale build folders ({gb:.1} GB) from {}", doomed.len(), target.display());
    }
    if verbose && dry_run {
        for d in doomed.iter().take(20) {
            eprintln!("  {}", d.strip_prefix(&target).unwrap_or(d).display());
        }
        if doomed.len() > 20 {
            eprintln!("  … and {} more", doomed.len() - 20);
        }
    }
    Ok(())
}

// ---------- helpers ----------

fn root() -> PathBuf {
    // xtask/ is always one level down: the workspace root is its parent.
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
}

fn run(cmd: &mut Command) -> Result<()> {
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    eprintln!("» {} {}", Path::new(cmd.get_program()).file_name().unwrap_or_default().to_string_lossy(), args.join(" "));
    let s = cmd.status().with_context(|| format!("starting {:?}", cmd.get_program()))?;
    if !s.success() {
        bail!("{:?} failed ({s})", cmd.get_program());
    }
    Ok(())
}

fn output(cmd: &mut Command) -> Result<String> {
    let o = cmd.output().with_context(|| format!("starting {:?}", cmd.get_program()))?;
    if !o.status.success() {
        bail!("{:?} failed: {}", cmd.get_program(), String::from_utf8_lossy(&o.stderr));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    // One deployment target for every build on a Mac (the app needs 14.0): crates with C in them (ring,
    // libsqlite3-sys) rebuild when it changes, and everything above them, so a CLI build without it and an
    // app build with it undid each other's work every `e2e` run (about 2½ minutes each time).
    if cfg!(target_os = "macos") {
        c.env("MACOSX_DEPLOYMENT_TARGET", "14.0");
    }
    c
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default())
}

fn version() -> Result<String> {
    let toml = std::fs::read_to_string(root().join("Cargo.toml"))?;
    let ws = toml.split("[workspace.package]").nth(1).context("no [workspace.package] in Cargo.toml")?;
    let v = ws.lines().find_map(|l| l.strip_prefix("version = ")).context("no workspace version")?;
    Ok(v.trim_matches('"').to_string())
}

fn wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
}

/// A Linux path as Windows sees it (WSL), or unchanged.
fn win_path(p: &Path) -> Result<String> {
    if wsl() { output(Command::new("wslpath").arg("-w").arg(p)) } else { Ok(p.display().to_string()) }
}

/// %TEMP% of the Windows side, as a path this process can use.
fn windows_temp() -> Result<PathBuf> {
    if !wsl() {
        return Ok(std::env::temp_dir());
    }
    let t = output(Command::new("cmd.exe").args(["/c", "echo %TEMP%"]))?;
    Ok(PathBuf::from(output(Command::new("wslpath").arg("-u").arg(t.trim()))?))
}

fn which(exe: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ""] } else { &[""] };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|d| exts.iter().map(move |e| d.join(format!("{exe}{e}"))))
        .find(|p| p.is_file())
}

fn vpk() -> Result<Command> {
    let dotnet = std::env::var_os("DOTNET_ROOT").map(PathBuf::from).unwrap_or_else(|| home().join(".dotnet"));
    let exe = which("vpk").unwrap_or_else(|| dotnet.join("tools").join(if cfg!(windows) { "vpk.exe" } else { "vpk" }));
    if !exe.exists() {
        bail!("vpk not found: install the .NET SDK, then `dotnet tool install -g vpk`");
    }
    let mut c = Command::new(exe);
    if dotnet.is_dir() {
        c.env("DOTNET_ROOT", dotnet); // a global .NET install needs nothing
    }
    c.current_dir(root());
    Ok(c)
}

// ---------- tasks ----------

/// The frontend → app/dist. pnpm when installed, else node + the local Vite (this WSL has no pnpm).
fn ui() -> Result<()> {
    let fe = root().join("app/frontend");
    // Built already from these sources? A rebuild rewrites app/dist and app/dist-phone, which the app
    // embeds: the app crate then compiles again (a minute and more) for nothing.
    let stamp = root().join("app/dist/.built");
    let newest_source = newest_mtime(&fe);
    let built = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok();
    if built.is_some_and(|b| newest_source.is_some_and(|s| s <= b)) && root().join("app/dist-phone/index.html").is_file() {
        eprintln!("xtask: app/dist is up to date with app/frontend (no frontend build)");
        return Ok(());
    }
    if let Some(pnpm) = which("pnpm") {
        if !fe.join("node_modules").is_dir() {
            run(Command::new(&pnpm).current_dir(&fe).args(["install", "--frozen-lockfile"]))?;
        }
        run(Command::new(pnpm).current_dir(&fe).arg("build"))?;
        let _ = std::fs::write(&stamp, "");
        return Ok(());
    }
    match which("node") {
        Some(node) if fe.join("node_modules").is_dir() => {
            run(Command::new(&node).current_dir(&fe).args(["node_modules/vite/bin/vite.js", "build"]))?;
            // The phone library's web app (ADR 0024) → app/dist-phone.
            run(Command::new(node).current_dir(&fe).args(["node_modules/vite/bin/vite.js", "build", "--config", "vite.phone.config.ts"]))?;
            let _ = std::fs::write(&stamp, "");
            Ok(())
        }
        _ if root().join("app/dist/index.html").is_file() => {
            eprintln!("xtask: no node/pnpm here; using the existing app/dist (built elsewhere)");
            Ok(())
        }
        _ => bail!("no node/pnpm to build the frontend, and no app/dist"),
    }
}

/// The newest modification time of any file under `dir` (node_modules left out: its own lockfile is
/// in `dir`), or None when there's none.
fn newest_mtime(dir: &Path) -> Option<std::time::SystemTime> {
    let mut newest = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == "node_modules") {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                newest = newest.max(Some(m));
            }
        }
    }
    newest
}

/// Generated from the Rust source by tests, committed, and checked for drift by `check` and CI:
/// the frontend's commands, events and types (tauri-specta, a test in app/src/main.rs) and the
/// CLI's man pages, completions and reference page (clap, src/cli/docs.rs).
const GENERATED: &[&str] = &[
    "app/frontend/src/lib/bindings.ts",
    "app/frontend/src/lib/gpu/shaders.gen.ts",
    "app/frontend/src/lib/gpu/vectors.gen.json",
    "docs/cli",
    "site/cli.html",
];

/// The app's tests, which write `bindings.ts`. The app builds only for Windows from WSL, so there the
/// tests are a Windows program (WSL runs it; it needs WebView2Loader.dll beside it).
fn app_tests() -> Result<()> {
    let mut c = cargo();
    c.args(["test", "-q", "-p", "shotseer-app"]).env("MACOSX_DEPLOYMENT_TARGET", "14.0");
    if !wsl() {
        return run(&mut c);
    }
    c.args(["--target", WIN]);
    let built = output(Command::new(c.get_program()).current_dir(root()).args(c.get_args()).args(["--no-run", "--message-format=json"]))?;
    let dll = root().join("target").join(WIN).join("debug/WebView2Loader.dll");
    for exe in built.lines().filter(|l| l.contains("\"test\":true")).filter_map(|l| l.split("\"executable\":\"").nth(1)?.split('"').next())
    {
        if let Some(dir) = Path::new(exe).parent().filter(|_| dll.is_file()) {
            std::fs::copy(&dll, dir.join("WebView2Loader.dll"))?;
        }
    }
    run(&mut c)
}

/// site/shortcuts.html from the shortcut table; `check`: fail if the committed page is stale.
fn shortcuts(check: bool) -> Result<()> {
    let fe = root().join("app/frontend");
    let node = which("node").filter(|_| fe.join("node_modules").is_dir()).context("needs node and app/frontend/node_modules")?;
    let mut c = Command::new(&node);
    c.current_dir(&fe).arg("scripts/shortcuts-page.mjs");
    if check {
        c.arg("--check");
    }
    run(&mut c)?;
    // The home page's CSS/JS stamps (site/home.css, home.js: cached for a year behind Cloudflare).
    let mut st = Command::new(&node);
    st.current_dir(&fe).arg("scripts/site-stamp.mjs");
    if check {
        st.arg("--check");
    }
    run(&mut st)?;
    // Stream A2 (named hunk): the key table's matching (layouts, the Mac's ⌘, single-key switch).
    if check {
        run(Command::new(&node).current_dir(&fe).arg("scripts/keys-test.mjs"))?;
        // Stream E2 (named hunk): the loupe filmstrip's window.
        run(Command::new(&node).current_dir(&fe).arg("scripts/cull-test.mjs"))?;
        run(Command::new(&node).current_dir(&fe).arg("scripts/messages-test.mjs"))?;
        run(Command::new(&node).current_dir(&fe).arg("scripts/histogram-test.mjs"))?;
        // Grid tiles' lane, rung and retries (the owner's blank tiles).
        run(Command::new(&node).current_dir(&fe).arg("scripts/thumbs-test.mjs"))?;
        // Stream PHONE (named hunk): the phone library page's logic.
        run(Command::new(&node).current_dir(&fe).arg("scripts/phone-test.mjs"))?;
    }
    Ok(())
}

/// Stream F: the colour and size tokens at the top of global.css, from app/frontend/scripts/tokens.mjs.
fn tokens() -> Result<()> {
    let fe = root().join("app/frontend");
    let node = which("node").filter(|_| fe.join("node_modules").is_dir()).context("needs node and app/frontend/node_modules")?;
    run(Command::new(node).current_dir(&fe).arg("scripts/tokens.mjs"))
}

/// Regenerate everything in [`GENERATED`], and the shortcuts page and notices when the frontend's
/// packages are installed: after a merge (generated files merge as "ours", see [`merge_driver`]) this is
/// the one command to run.
fn generate() -> Result<()> {
    ui()?; // the app embeds app/dist
    app_tests()?;
    run(cargo().args(["test", "-q", "--bin", "shotseer", "cli_docs"]))?;
    // The Edit view's shaders (WGSL → GLSL by naga) and the uniform vectors the frontend is checked with.
    run(cargo().args(["test", "-q", "--lib", "develop::gpu::tests"]))?;
    if root().join("app/frontend/node_modules").is_dir() {
        shortcuts(false)?;
        tokens()?;
        oss::notices(false)?;
    }
    Ok(())
}

/// The fuzz targets in fuzz/ (each calls one entry point in src/fuzz.rs).
const FUZZ_TARGETS: &[&str] = &["xmp", "onnx", "media", "sync_request"];

/// Fuzz one target for `secs` seconds (60): its seeds (fuzz/seeds/<target>) are copied into its corpus
/// first. Stable Rust, no sanitizer: panics and hangs are what it finds; a crash stops it with the input
/// saved in fuzz/artifacts/<target>/.
fn fuzz(target: Option<&str>, secs: Option<&str>) -> Result<()> {
    let Some(target) = target.filter(|t| FUZZ_TARGETS.contains(t)) else {
        bail!("cargo xtask fuzz <target> [secs]: targets are {}", FUZZ_TARGETS.join(", "));
    };
    let secs: u64 = secs.map(str::parse).transpose().context("seconds")?.unwrap_or(60);
    if which("cargo-fuzz").is_none() {
        bail!("needs cargo-fuzz: `cargo install cargo-fuzz`");
    }
    let fz = root().join("fuzz");
    let corpus = fz.join("corpus").join(target);
    std::fs::create_dir_all(&corpus)?;
    for e in std::fs::read_dir(fz.join("seeds").join(target))?.flatten() {
        std::fs::copy(e.path(), corpus.join(e.file_name()))?;
    }
    // Instrumented builds get their own folder (other flags: they'd evict the normal builds' units).
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target")).join("fuzz");
    run(cargo()
        .current_dir(&fz)
        .args(["fuzz", "run", "--sanitizer", "none", "--target-dir"])
        .arg(&target_dir)
        .arg(target)
        .arg(&corpus)
        .args(["--", &format!("-max_total_time={secs}"), "-rss_limit_mb=4096"]))
}

/// Every `unsafe` block and `unsafe impl` has a `// SAFETY:` comment on the lines just above it (or on
/// its line). Clippy's `undocumented_unsafe_blocks` checks the same, but only in code built for this OS:
/// this covers the Windows, Linux and macOS files wherever `check` runs.
fn safety_comments() -> Result<()> {
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                if !matches!(p.file_name().and_then(|n| n.to_str()), Some("target" | "node_modules" | "corpus" | "artifacts")) {
                    rust_files(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    for d in ["src", "app/src", "xtask/src", "e2e", "examples", "tests", "fuzz"] {
        rust_files(&root().join(d), &mut files);
    }
    let mut missing = vec![];
    for f in files {
        let text = std::fs::read_to_string(&f)?;
        missing.extend(unsafe_without_safety(&text).into_iter().map(|n| format!("{}:{n}", f.strip_prefix(root()).unwrap_or(&f).display())));
    }
    if !missing.is_empty() {
        bail!("`unsafe` without a `// SAFETY:` comment saying why it's sound:\n  {}", missing.join("\n  "));
    }
    Ok(())
}

/// The 1-based lines of `text` with an `unsafe { … }` or `unsafe impl` and no `SAFETY:` comment on that line
/// or in the comments and attributes right above it.
fn unsafe_without_safety(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let is_unsafe = |l: &str| {
        let code = l.split("//").next().unwrap_or("");
        code.match_indices("unsafe").any(|(i, _)| {
            let before = code[..i].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            let after = code[i + 6..].trim_start();
            before && (after.starts_with('{') || after.starts_with("impl ") || after.starts_with("impl<"))
        })
    };
    let mut out = vec![];
    for (i, l) in lines.iter().enumerate() {
        if !is_unsafe(l) || l.contains("SAFETY:") {
            continue;
        }
        let above = lines[..i].iter().rev().take_while(|l| {
            let t = l.trim_start();
            t.starts_with("//") || t.starts_with("#[")
        });
        if !above.into_iter().any(|l| l.contains("SAFETY:")) {
            out.push(i + 1);
        }
    }
    out
}

/// Generated files never conflict in a merge: `.gitattributes` gives them `merge=shotseer-generated`, a
/// driver that keeps this branch's copy (`true` leaves the file as it is). `cargo xtask gen` then writes
/// them from the merged source and `check` fails until they're fresh. The driver lives in git's config,
/// which isn't versioned, so every xtask run sets it (once per clone; worktrees share it).
fn merge_driver() {
    if !root().join(".git").exists() {
        return;
    }
    let git = |args: &[&str]| Command::new("git").current_dir(root()).args(args).output();
    if git(&["config", "--get", "merge.shotseer-generated.driver"]).is_ok_and(|o| o.status.success()) {
        return;
    }
    let _ = git(&["config", "merge.shotseer-generated.name", "shotseer generated file: keep ours, then `cargo xtask gen`"]);
    let _ = git(&["config", "merge.shotseer-generated.driver", "true"]);
}

fn check() -> Result<()> {
    run(cargo().args(["fmt", "--all", "--check"]))?;
    safety_comments()?;
    // Everything but the app (checked below, per platform).
    let all = ["--workspace", "--exclude", "shotseer-app"];
    run(cargo().args(["clippy", "-q", "--all-targets"]).args(all).args(["--", "-D", "warnings"]))?;
    ui()?;
    // The app needs a webview: check it for Windows from WSL, natively elsewhere.
    let mut c = cargo();
    c.args(["clippy", "-q", "-p", "shotseer-app", "--all-targets"]);
    if wsl() {
        c.args(["--target", WIN]);
    }
    run(c.args(["--", "-D", "warnings"]).env("MACOSX_DEPLOYMENT_TARGET", "14.0"))?;
    // The tests regenerate the frontend's bindings (app) and the CLI docs (library): they must match
    // what's committed exactly. (Copies without git history, like the Mac's synced source, just regenerate.)
    app_tests()?;
    let fe = root().join("app/frontend");
    if let Some(node) = which("node").filter(|_| fe.join("node_modules").is_dir()) {
        run(Command::new(&node).current_dir(&fe).args(["node_modules/svelte-check/bin/svelte-check", "--fail-on-warnings"]))?;
        // Stream F: colour tokens meet WCAG 2.2 AA in both themes (and global.css's block is fresh);
        // styles use the type scale, radii and visible focus.
        run(Command::new(&node).current_dir(&fe).args(["scripts/tokens.mjs", "--check"]))?;
        run(Command::new(&node).current_dir(&fe).arg("scripts/a11y-check.mjs"))?;
        shortcuts(true)?;
    }
    // Stream PHONE (named hunk): the DNS broker Worker's tests, where its packages are installed
    // (`npm install` in services/dns-broker).
    let broker = root().join("services/dns-broker");
    if let Some(node) = which("node").filter(|_| broker.join("node_modules/vitest").is_dir()) {
        run(Command::new(&node).current_dir(&broker).args(["node_modules/vitest/vitest.mjs", "run"]))?;
    }
    run(cargo().args(["test", "-q", "--workspace", "--exclude", "shotseer-app", "--exclude", "shotseer-e2e"]))?;
    // The GPU preview's uniforms (lib/gpu/uniforms.ts) against Rust's (develop::gpu::uniforms), on the
    // vectors the tests above just wrote.
    if let Some(node) = which("node") {
        run(Command::new(&node).current_dir(&fe).arg("scripts/gpu-vectors-check.mjs"))?;
    }
    oss::check()?; // licence policy (cargo-deny) and fresh third-party notices
    // The UI test's own unit tests (key specs, macOS key codes); the UI test itself is `cargo xtask e2e`.
    run(cargo().args(["test", "-q", "-p", "shotseer-e2e", "--lib"]))?;
    if !root().join(".git").exists() {
        return Ok(());
    }
    let out = Command::new("git").current_dir(root()).args(["status", "--porcelain", "--"]).args(GENERATED).output()?;
    let drift = String::from_utf8_lossy(&out.stdout);
    if !drift.trim().is_empty() {
        bail!("generated files changed (frontend bindings or CLI docs); commit them:\n{drift}");
    }
    Ok(())
}

fn app() -> Result<()> {
    ui()?;
    let mut c = cargo();
    c.args(["build", "-q", "--release", "-p", "shotseer-app"]);
    if wsl() {
        c.args(["--target", WIN]);
    }
    run(c.env("MACOSX_DEPLOYMENT_TARGET", "14.0"))
}

fn package(ver: Option<String>) -> Result<()> {
    let v = match ver {
        Some(v) => v,
        None => version()?,
    };
    if cfg!(target_os = "macos") { package_mac(&v) } else { package_windows(&v) }
}

/// The CLI's own folder in the Windows install, the one put on PATH (`app/src/platform`'s `CLI_DIR`).
const WIN_CLI_DIR: &str = "bin";

/// What goes where in the Windows install folder: (built file, path in the pack). The CLI is
/// `shotseer.exe`, the same name as on every other OS, in its own folder: beside `Shotseer.exe` it
/// would be the same file name (Windows paths ignore case), and with the app folder on PATH typing
/// `shotseer` started the GUI (J14-01). Only `bin\` goes on PATH.
const WIN_PACK: [(&str, &str); 2] = [("shotseer.exe", "bin/shotseer.exe"), ("Shotseer.exe", "Shotseer.exe")];

/// Windows (natively or from WSL): Velopack Setup.exe + update feed in target/velopack/Releases.
/// Install id ShotseerApp: "Shotseer" is the data folder's name on case-insensitive Windows (ADR 0002).
fn package_windows(v: &str) -> Result<()> {
    let cross = !cfg!(windows);
    let rel = if cross { root().join("target").join(WIN).join("release") } else { root().join("target/release") };
    ui()?;
    let tgt: &[&str] = if cross { &["--target", WIN] } else { &[] };
    run(cargo().args(["build", "-q", "--release", "--bin", "shotseer"]).args(tgt))?;
    let pack = root().join("target/velopack/pack");
    let _ = std::fs::remove_dir_all(&pack);
    std::fs::create_dir_all(pack.join(WIN_CLI_DIR))?;
    // Out of target\release before the app is built: there shotseer.exe and Shotseer.exe are one file.
    let [(cli, cli_to), (app, app_to)] = WIN_PACK;
    std::fs::rename(rel.join(cli), pack.join(cli_to))?;
    run(cargo().args(["build", "-q", "--release", "-p", "shotseer-app"]).args(tgt))?;
    std::fs::copy(rel.join(app), pack.join(app_to)).context("Shotseer.exe")?;
    oss::ship(&pack)?; // LICENSE + THIRD_PARTY_NOTICES.md beside the app
    refuse_test_bridge(&pack.join("Shotseer.exe"))?;
    // Only some toolchains emit the loader (others link it in).
    if rel.join("WebView2Loader.dll").is_file() {
        std::fs::copy(rel.join("WebView2Loader.dll"), pack.join("WebView2Loader.dll"))?;
    }
    let out = root().join("target/velopack/Releases");
    if std::fs::read_to_string(out.join("releases.win.json")).is_ok_and(|j| j.contains(&format!("\"Version\":\"{v}\""))) {
        eprintln!("xtask: {v} already packed; clearing {}", out.display());
        std::fs::remove_dir_all(&out)?;
    }
    let mut c = vpk()?;
    if cross {
        c.arg("[win]");
    }
    run(c
        .args(["pack", "--packId", "ShotseerApp", "--packVersion", v, "--packTitle", "Shotseer", "--packAuthors", "shotseer contributors"])
        .arg("--packDir")
        .arg(&pack)
        .args(["--mainExe", "Shotseer.exe", "--icon", "app/icons/icon.ico", "--splashImage", "app/installer/splash.png"])
        .args([
            "--splashProgressColor",
            "#B3A2FA",
            "--runtime",
            "win-x64",
            "--framework",
            "webview2",
            "--outputDir",
            "target/velopack/Releases",
        ]))?;
    println!("→ {}", root().join("target/velopack/Releases").display());
    Ok(())
}

/// macOS: Shotseer.app (+ shotseer-cli inside) → Velopack feed → drag-to-Applications DMG.
///
/// Signing (stream MAC, M1/M27): every executable inside-out with the hardened runtime and a secure
/// timestamp, the app with `app/Shotseer.entitlements`, the DMG too. With a *Developer ID
/// Application* identity and a notarytool keychain profile it also notarises and staples the app
/// and the DMG; without them it signs with what there is and says what's missing.
fn package_mac(v: &str) -> Result<()> {
    let tools = format!("{0}/.local/bin:{0}/.cargo/bin:{0}/.dotnet/tools:{1}", home().display(), std::env::var("PATH").unwrap_or_default());
    // SAFETY: single-threaded task runner, before spawning anything.
    unsafe { std::env::set_var("PATH", &tools) };
    // SAFETY: single-threaded task runner, before spawning anything.
    unsafe { std::env::set_var("MACOSX_DEPLOYMENT_TARGET", "14.0") };
    let sign = MacSigning::find();
    sign.report();
    ui()?;
    run(cargo().args(["build", "-q", "--release", "--bin", "shotseer"]))?;
    let target = mac_target_dir();
    // macOS disks ignore case: target/release/shotseer (CLI) and Shotseer (app) are one file, so
    // the app build would overwrite the CLI. Set the CLI aside first.
    let cli = target.join("shotseer-cli");
    std::fs::copy(target.join("release/shotseer"), &cli)?;
    run(cargo().current_dir(root().join("app")).args([
        "tauri",
        "build",
        "--bundles",
        "app",
        "-c",
        r#"{"build":{"beforeBuildCommand":""},"bundle":{"active":true}}"#,
    ]))?;
    let app = target.join("release/bundle/macos/Shotseer.app");
    refuse_test_bridge(&app.join("Contents/MacOS/Shotseer"))?;
    std::fs::copy(&cli, app.join("Contents/MacOS/shotseer-cli"))?;
    oss::ship(&app.join("Contents/Resources"))?; // LICENSE + THIRD_PARTY_NOTICES.md (sealed with the bundle)
    // Guard: it must really be the CLI (not a second copy of the app).
    let out = Command::new(app.join("Contents/MacOS/shotseer-cli")).arg("--version").output()?;
    if !out.status.success() || !String::from_utf8_lossy(&out.stdout).to_lowercase().contains("shotseer") {
        bail!("Contents/MacOS/shotseer-cli isn't the CLI");
    }
    // MLX's GPU kernels: MLX looks beside the executable first. Without this the AI only works on
    // the build Mac (whose build folder path is baked in).
    // It lives in Resources (sealed by the bundle's resource seal) with a link beside the executable:
    // a data file inside Contents/MacOS gets an extended-attribute signature that the update
    // package's zip loses, which would break the signature of every updated copy.
    let metallib = newest_metallib().context("no mlx.metallib in the build folder (is MLX built?)")?;
    std::fs::copy(&metallib, app.join("Contents/Resources/mlx.metallib"))?;
    let link = app.join("Contents/MacOS/mlx.metallib");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink("../Resources/mlx.metallib", &link)?;
    // Local symbols out (0.1.5: app 40 → 31 MB, CLI 26 → 21 MB); exported ones stay for crash reports.
    // Here rather than in the shared release profile, so Windows builds are untouched.
    for exe in ["Shotseer", "shotseer-cli"] {
        run(Command::new("strip").arg("-x").arg(app.join("Contents/MacOS").join(exe)))?;
    }
    sign.app(&app)?;
    let out = target.join("velopack-mac");
    // Velopack refuses a version already in the feed: rebuilding one starts the feed over.
    if std::fs::read_to_string(out.join("releases.osx.json")).is_ok_and(|j| j.contains(&format!("\"Version\":\"{v}\""))) {
        eprintln!("xtask: {v} already packed; clearing {}", out.display());
        std::fs::remove_dir_all(&out)?;
    }
    std::fs::create_dir_all(&out)?;
    let mut c = vpk()?;
    c.args(["pack", "--packId", "ShotseerApp", "--packVersion", v, "--packTitle", "Shotseer", "--packAuthors", "shotseer contributors"])
        .arg("--packDir")
        .arg(&app)
        .args(["--mainExe", "Shotseer", "--bundleId", "io.github.shotseer", "--noInst"])
        // Sign after Velopack adds its updater, so the update packages carry a sealed app too
        // (hardened runtime, the same entitlements; notarised when the profile exists).
        .args(["--signAppIdentity", &sign.identity])
        .arg("--signEntitlements")
        .arg(mac_entitlements())
        .arg("--icon")
        .arg(app.join("Contents/Resources/Shotseer.icns"))
        .arg("--outputDir")
        .arg(&out);
    if let Some(profile) = sign.notary_profile() {
        c.args(["--notaryProfile", profile]);
    }
    if which("zstd").is_none() {
        c.args(["--delta", "None"]); // delta packages need zstd
    }
    signing(&mut c, &sign.identity)?;
    // The DMG holds the Velopack-prepared app, re-sealed (Velopack adds its updater after signing).
    let stage = out.join("stage");
    let _ = std::fs::remove_dir_all(&stage);
    run(Command::new("ditto").args(["-x", "-k"]).arg(out.join("ShotseerApp-osx-Portable.zip")).arg(&stage))?;
    let staged = stage.join("Shotseer.app");
    run(Command::new("xattr").arg("-cr").arg(&staged))?;
    sign.app(&staged)?;
    sign.notarize(&staged)?;
    // "Apple silicon, macOS 14 or later" on the file and the mounted disk's name.
    let dmg = out.join(mac_dmg_name(v));
    let _ = std::fs::remove_file(&dmg);
    run(Command::new("uvx")
        .current_dir(root())
        .args(["--quiet", "dmgbuild", "-s", "app/installer/dmg_settings.py", "-D"])
        .arg(format!("app={}", staged.display()))
        .args(["-D", "background=app/installer/dmg-background.png", MAC_DMG_VOLUME])
        .arg(&dmg))?;
    sign.dmg(&dmg)?;
    sign.notarize(&dmg)?;
    std::fs::remove_dir_all(&stage)?;
    sign.gatekeeper(&dmg);
    println!("→ {}", dmg.display());
    Ok(())
}

// ---------- macOS signing (stream MAC) ----------

/// The DMG's mounted name: what the Mac needs, where the user sees it.
const MAC_DMG_VOLUME: &str = "Shotseer (Apple silicon, macOS 14+)";

fn mac_dmg_name(v: &str) -> String {
    format!("Shotseer-{v}-arm64.dmg")
}

/// Where cargo builds (`CARGO_TARGET_DIR` when set, as for a shared build folder).
fn mac_target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"))
}

/// The app's hardened-runtime entitlements (app/Shotseer.entitlements).
fn mac_entitlements() -> PathBuf {
    root().join("app/Shotseer.entitlements")
}

/// How this Mac can sign: the identity, what kind it is, and the notary profile if any.
struct MacSigning {
    /// A certificate fingerprint or name, or "-" (ad-hoc).
    identity: String,
    /// "Developer ID Application: …", "Apple Development: …", or "" for ad-hoc.
    name: String,
    /// `xcrun notarytool store-credentials <profile>` name: `SHOTSEER_NOTARY_PROFILE` or `~/.shotseer-notary`.
    profile: Option<String>,
}

impl MacSigning {
    fn find() -> MacSigning {
        let listed = output(Command::new("security").args(["find-identity", "-v", "-p", "codesigning"])).unwrap_or_default();
        let ids = mac_identities(&listed);
        let mut identity = mac_identity();
        // A Developer ID in the keychain beats a development certificate named in the settings.
        let name_of = |id: &str| ids.iter().find(|(h, n)| h == id || n == id).map(|(_, n)| n.clone()).unwrap_or_default();
        if !name_of(&identity).starts_with("Developer ID Application")
            && let Some((h, _)) = ids.iter().find(|(_, n)| n.starts_with("Developer ID Application"))
        {
            identity = h.clone();
        }
        let name = if identity == "-" { String::new() } else { name_of(&identity) };
        let profile = std::env::var("SHOTSEER_NOTARY_PROFILE")
            .ok()
            .or_else(|| std::fs::read_to_string(home().join(".shotseer-notary")).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        MacSigning { identity, name, profile }
    }

    fn developer_id(&self) -> bool {
        self.name.starts_with("Developer ID Application")
    }

    fn notary_profile(&self) -> Option<&str> {
        self.profile.as_deref().filter(|_| self.developer_id())
    }

    /// Say what this build will be, and what's missing for a build every Mac opens.
    fn report(&self) {
        let what = if self.identity == "-" { "ad-hoc (no certificate)".to_string() } else { self.name.clone() };
        eprintln!("xtask: signing as {what}, hardened runtime");
        if !self.developer_id() {
            eprintln!(
                "xtask: not notarised: needs a \"Developer ID Application\" certificate (Apple Developer Program) in the \
                 login keychain. Until then Gatekeeper rejects the app on other Macs (System Settings › Privacy & Security \
                 › Open Anyway)."
            );
        }
        if self.profile.is_none() {
            eprintln!(
                "xtask: no notary profile: run `xcrun notarytool store-credentials shotseer-notary --apple-id … --team-id …` \
                 and put the name in ~/.shotseer-notary (or SHOTSEER_NOTARY_PROFILE)."
            );
        }
    }

    /// Sign a bundle inside-out: nested executables first, then the app with its entitlements.
    fn app(&self, app: &Path) -> Result<()> {
        let main = app.join("Contents/MacOS/Shotseer");
        for f in mac_nested_code(app)? {
            if f != main {
                signing(&mut self.codesign(&f, false), &self.identity)?;
            }
        }
        signing(&mut self.codesign(app, true), &self.identity)?;
        run(Command::new("codesign").args(["--verify", "--deep", "--strict", "-vv"]).arg(app))
    }

    fn dmg(&self, dmg: &Path) -> Result<()> {
        if self.identity == "-" {
            return Ok(()); // an ad-hoc signature on a disk image means nothing
        }
        let mut c = Command::new("codesign");
        c.args(["--force", "--timestamp", "--sign", &self.identity]).arg(dmg);
        signing(&mut c, &self.identity)
    }

    fn codesign(&self, path: &Path, entitlements: bool) -> Command {
        let mut c = Command::new("codesign");
        c.args(["--force", "--options", "runtime"]);
        // A secure timestamp comes from Apple's server and needs a real certificate.
        c.arg(if self.identity == "-" { "--timestamp=none" } else { "--timestamp" });
        if entitlements {
            c.arg("--entitlements").arg(mac_entitlements());
        }
        c.args(["--sign", &self.identity]).arg(path);
        c
    }

    /// notarytool submit --wait, then staple (only with a Developer ID and a profile).
    fn notarize(&self, path: &Path) -> Result<()> {
        let Some(profile) = self.notary_profile() else { return Ok(()) };
        // notarytool takes a zip, DMG or pkg: an app goes up zipped.
        let upload = if path.extension().is_some_and(|e| e == "app") {
            let zip = path.with_extension("notarize.zip");
            run(Command::new("ditto").args(["-c", "-k", "--keepParent"]).arg(path).arg(&zip))?;
            zip
        } else {
            path.to_path_buf()
        };
        let r = run(Command::new("xcrun").args(["notarytool", "submit", "--keychain-profile", profile, "--wait"]).arg(&upload));
        if upload != path {
            let _ = std::fs::remove_file(&upload);
        }
        r?;
        run(Command::new("xcrun").args(["stapler", "staple"]).arg(path))
    }

    /// What Gatekeeper says about the result (informational: only a notarised Developer ID build passes).
    fn gatekeeper(&self, dmg: &Path) {
        let out = Command::new("spctl").args(["-a", "-vv", "-t", "open", "--context", "context:primary-signature"]).arg(dmg).output();
        if let Ok(o) = out {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            eprintln!("xtask: Gatekeeper on the DMG: {}", text.trim());
            if !o.status.success() {
                eprintln!("xtask: expected without a notarised Developer ID build (see above).");
            }
        }
    }
}

/// (SHA-1, name) of each valid code-signing identity in `security find-identity` output.
fn mac_identities(listed: &str) -> Vec<(String, String)> {
    listed
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let (_, rest) = l.split_once(") ")?;
            let (hash, name) = rest.split_once(' ')?;
            (hash.len() == 40).then(|| (hash.to_string(), name.trim().trim_matches('"').to_string()))
        })
        .collect()
}

/// Every Mach-O file in a bundle's Contents/MacOS and Frameworks (not symlinks), deepest first.
fn mac_nested_code(app: &Path) -> Result<Vec<PathBuf>> {
    let mut v = vec![];
    for dir in ["Contents/Frameworks", "Contents/MacOS"] {
        let Ok(rd) = std::fs::read_dir(app.join(dir)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let ft = std::fs::symlink_metadata(&p)?.file_type();
            if ft.is_file() && is_macho(&p) {
                v.push(p);
            }
        }
    }
    v.sort();
    Ok(v)
}

fn is_macho(p: &Path) -> bool {
    use std::io::Read;
    let mut m = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut m)).is_ok()
        && matches!(u32::from_be_bytes(m), 0xFEEDFACF | 0xCFFAEDFE | 0xCAFEBABE | 0xBEBAFECA | 0xFEEDFACE | 0xCEFAEDFE)
}

/// cargo's target folder (honours `CARGO_TARGET_DIR`, as cargo does).
fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"))
}

/// What a release build must never contain: the UI test's bridge into the app (feature `e2e`, see
/// app/src/e2e_bridge.rs). Its marker string is in every binary built with it.
const TEST_BRIDGE_MARKER: &[u8] = b"shotseer-e2e-bridge/1";

/// Refuse to ship `exe` if it was built with the test bridge.
fn refuse_test_bridge(exe: &Path) -> Result<()> {
    let bytes = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    if bytes.windows(TEST_BRIDGE_MARKER.len()).any(|w| w == TEST_BRIDGE_MARKER) {
        bail!("{} contains the UI test's bridge (built with `--features e2e`): rebuild it without", exe.display());
    }
    Ok(())
}

/// One UI test at a time per fixture folder: the folder, the card mount (S:, /Volumes/SONY_E2E), the
/// WebDriver port and the window can't be shared. Held until the returned file is dropped (or the
/// process ends, however it ends).
fn e2e_lock(dir: &Path) -> Result<std::fs::File> {
    use std::io::{Read, Seek, Write};
    std::fs::create_dir_all(dir)?;
    let path = dir.join(".lock");
    let mut f = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path)?;
    match f.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            let mut who = String::new();
            let _ = f.read_to_string(&mut who);
            eprintln!("xtask: another UI test is running ({}; {}): waiting for it to finish…", who.trim(), path.display());
            f.lock()?;
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(e).with_context(|| format!("locking {}", path.display())),
    }
    f.set_len(0)?;
    f.rewind()?;
    write!(f, "pid {} from {}", std::process::id(), root().display())?;
    Ok(f)
}

/// The fixture card in `<w>/card`: synthetic (examples/fixture_card.rs), or a sample of a real card's folder.
fn e2e_card(w: &Path, card: Option<PathBuf>) -> Result<()> {
    let real_marker = w.join("real-card");
    match card {
        None => {
            run(cargo().args(["run", "-q", "--release", "--example", "fixture_card", "--"]).arg(w.join("card")))?;
            let _ = std::fs::remove_file(&real_marker);
        }
        Some(src) => {
            real_card_fixture(&src, &w.join("card"))?;
            std::fs::write(&real_marker, b"")?;
        }
    }
    Ok(())
}

/// The UI test for this machine: the Windows app (from Windows or WSL), the macOS app, or (inside the
/// e2e/linux container, see [`e2e_linux`]) the Linux app. Fixture card, fresh builds, then the test.
fn e2e(card: Option<PathBuf>) -> Result<()> {
    if cfg!(windows) || wsl() {
        e2e_windows(card)
    } else if cfg!(target_os = "macos") {
        e2e_mac(card)
    } else if std::env::var_os("SHOTSEER_E2E_IN_CONTAINER").is_some() {
        e2e_linux_inside(card)
    } else {
        bail!("on Linux the UI test runs in its container: `cargo xtask e2e --linux` (needs Docker or OrbStack)")
    }
}

/// Windows: msedgedriver matching WebView2, tauri-driver, the app, then the test (tauri-driver on :4444).
fn e2e_windows(card: Option<PathBuf>) -> Result<()> {
    let w = windows_temp()?.join("shotseer-e2e");
    let _lock = e2e_lock(&w)?;
    std::fs::create_dir_all(w.join("drivers"))?;
    e2e_card(&w, card)?;
    edge_driver(&w.join("drivers"))?;
    if !w.join("drivers/tauri-driver.exe").is_file() {
        run(cargo().args(["install", "-q", "tauri-driver", "--locked", "--target", WIN, "--root"]).arg(w.join("drivers/td")))?;
        std::fs::copy(w.join("drivers/td/bin/tauri-driver.exe"), w.join("drivers/tauri-driver.exe"))?;
    }
    app()?;
    let rel = if wsl() { target_dir().join(WIN).join("release") } else { target_dir().join("release") };
    std::fs::copy(rel.join("Shotseer.exe"), w.join("Shotseer.exe"))?;
    // The CLI for this host (the test reads exported files' metadata with it), named so it can never
    // be confused with Shotseer.exe on a case-insensitive disk.
    run(cargo().args(["build", "-q", "--release", "--bin", "shotseer"]))?;
    let exe = if cfg!(windows) { "shotseer.exe" } else { "shotseer" };
    std::fs::copy(target_dir().join("release").join(exe), w.join(if cfg!(windows) { "shotseer-cli.exe" } else { "shotseer-cli" }))?;
    run(cargo().args(["test", "-q", "-p", "shotseer-e2e", "--release", "--", "--nocapture"]).env("SHOTSEER_E2E", "1"))
}

/// macOS: the app built with the test bridge (`--features e2e`), driven with CGEvent input (needs the
/// Accessibility permission for the terminal app; the test says which). Fixture folder `$TMPDIR/shotseer-e2e`.
fn e2e_mac(card: Option<PathBuf>) -> Result<()> {
    let w = std::env::temp_dir().join("shotseer-e2e");
    let _lock = e2e_lock(&w)?;
    e2e_card(&w, card)?;
    ui()?;
    // The CLI first: target/release/shotseer and the app's target/release/Shotseer are one file on a
    // case-insensitive disk, so each is copied out right after its own build (from cargo's own record
    // of what it built, never the shared name).
    let cli = built_bin(cargo().args(["build", "--release", "--bin", "shotseer"]), "shotseer")?;
    replace_exe(&cli, &w.join("shotseer-cli"))?;
    let app = built_bin(
        cargo().args(["build", "--release", "-p", "shotseer-app", "--features", "e2e"]).env("MACOSX_DEPLOYMENT_TARGET", "14.0"),
        "Shotseer",
    )?;
    replace_exe(&app, &w.join("Shotseer"))?;
    // The app runs as a small bundle of its own (id io.github.shotseer.e2e, never the real app's), opened
    // through LaunchServices: macOS lets only such an app become the active one, and keys go to that.
    let bundle = w.join("Shotseer-e2e.app");
    let _ = std::fs::remove_dir_all(&bundle);
    std::fs::create_dir_all(bundle.join("Contents/MacOS"))?;
    replace_exe(&w.join("Shotseer"), &bundle.join("Contents/MacOS/Shotseer"))?;
    std::fs::write(
        bundle.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Shotseer</string>
<key>CFBundleIdentifier</key><string>io.github.shotseer.e2e</string>
<key>CFBundleName</key><string>Shotseer (UI test)</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
"#,
    )?;
    // Signed with the same identity as the real app when there is one (~/.shotseer-signing): macOS keys
    // its privacy grants to the signature, so anything granted once stays granted across test builds.
    let id = mac_identity();
    signing(Command::new("codesign").args(["--force", "--sign", &id]).arg(&bundle), &id)?;
    // Each copy is whole (another build may replace target/release/* mid-copy when the target folder is
    // shared) and is what it should be: the app has the bridge, the CLI (no bridge) isn't a second app.
    for f in ["Shotseer", "shotseer-cli"] {
        if !Command::new("codesign").args(["--verify"]).arg(w.join(f)).status().is_ok_and(|s| s.success()) {
            bail!("{} was changed while it was copied (a shared target folder?): run again", w.join(f).display());
        }
    }
    if refuse_test_bridge(&w.join("Shotseer")).is_ok() || refuse_test_bridge(&w.join("shotseer-cli")).is_err() {
        bail!("the app and CLI copies got mixed up (shared target folder?): run again");
    }
    run(cargo()
        .args(["test", "-q", "-p", "shotseer-e2e", "--release", "--", "--nocapture"])
        .env("SHOTSEER_E2E", "1")
        .env("SHOTSEER_E2E_DIR", &w))
}

/// Copy an executable to a new file (never over the old one in place: macOS kills a process whose
/// executable's pages changed under the signature it cached for that file).
fn replace_exe(from: &Path, to: &Path) -> Result<()> {
    let _ = std::fs::remove_file(to);
    std::fs::copy(from, to).with_context(|| format!("{} → {}", from.display(), to.display()))?;
    Ok(())
}

/// Build with `cmd` and return where cargo put the binary target `name` (copy it out straight away: on a
/// case-insensitive disk `target/release/shotseer` and `Shotseer` are one file).
fn built_bin(cmd: &mut Command, name: &str) -> Result<PathBuf> {
    cmd.arg("--message-format=json-render-diagnostics");
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    eprintln!("» cargo {}", args.join(" "));
    let out = cmd.stderr(std::process::Stdio::inherit()).output()?;
    if !out.status.success() {
        bail!("cargo {} failed", args.join(" "));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout
        .lines()
        .rfind(|l| {
            l.contains("\"reason\":\"compiler-artifact\"") && l.contains(&format!("\"name\":\"{name}\"")) && l.contains("\"executable\":\"")
        })
        .with_context(|| format!("cargo built no binary {name}"))?;
    let exe = line.split("\"executable\":\"").nth(1).and_then(|s| s.split('"').next()).context("no executable in cargo's output")?;
    Ok(PathBuf::from(exe))
}

/// Linux, from macOS (or any Docker host): build the e2e/linux image (Debian, WebKitGTK, Xvfb,
/// WebKitWebDriver, tauri-driver), then run `cargo xtask e2e` inside it with the repository mounted at
/// /src, a container-local target folder (a Docker volume: the host's target/ is never touched) and the
/// fixture folder `$TMPDIR/shotseer-e2e-linux` mounted at /e2e (screenshots land there).
/// `env` is set in the container too, over anything passed through (the website's run: `site::shots`).
fn e2e_linux(card: Option<PathBuf>, env: &[(&str, String)]) -> Result<()> {
    let docker = which("docker").context("needs docker (OrbStack or Docker Desktop)")?;
    let w = std::env::temp_dir().join("shotseer-e2e-linux");
    let _lock = e2e_lock(&w)?;
    ui()?; // the container has no node: it uses this app/dist
    // Offline (or the registry unreachable), an image built before is good enough.
    if let Err(e) = run(Command::new(&docker).args(["build", "-q", "-t", "shotseer-e2e-linux"]).arg(root().join("e2e/linux"))) {
        if !Command::new(&docker).args(["image", "inspect", "shotseer-e2e-linux"]).output().is_ok_and(|o| o.status.success()) {
            return Err(e);
        }
        eprintln!("xtask: couldn't rebuild the e2e image ({e:#}); using the one built before");
    }
    let real = card.is_some();
    if let Some(src) = card {
        real_card_fixture(&src, &w.join("card"))?;
        std::fs::write(w.join("real-card"), b"")?;
    }
    let mut c = Command::new(&docker);
    c.args(["run", "--rm", "--init", "--shm-size=1g"])
        .arg("-v")
        .arg(format!("{}:/src", root().display()))
        .arg("-v")
        .arg(format!("{}:/e2e", w.display()))
        // One target volume per checkout: every checkout is /src inside the container, so a shared
        // volume let cargo reuse another worktree's build as "fresh" (same paths, newer mtimes).
        .arg("-v")
        .arg(format!("{}:/target", e2e_target_volume(&root())))
        .args(["-v", "shotseer-e2e-cargo:/opt/cargo/registry"])
        .args(["-e", "SHOTSEER_E2E_DIR=/e2e"]);
    if real {
        c.args(["-e", "SHOTSEER_E2E_REAL_CARD=1"]);
    }
    // Passed through: the sweep switch, the steps to run and repeat (e2e/README.md), GStreamer's log level.
    for k in ["SHOTSEER_KEEP_BUILDS", "SHOTSEER_E2E_STEPS", "SHOTSEER_E2E_REPEAT", "SHOTSEER_E2E_SITE", "GST_DEBUG"] {
        if let (Ok(v), false) = (std::env::var(k), env.iter().any(|(e, _)| *e == k)) {
            c.arg("-e").arg(format!("{k}={v}"));
        }
    }
    for (k, v) in env {
        c.arg("-e").arg(format!("{k}={v}"));
    }
    run(c.args(["shotseer-e2e-linux", "cargo", "xtask", "e2e"]))?;
    println!("screenshots: {}", w.join("run/shots").display());
    Ok(())
}

/// The Docker volume holding this checkout's Linux build: `shotseer-e2e-target-<FNV-1a of its path>`
/// (stable across Rust versions, unlike DefaultHasher). Remove a deleted worktree's volume with
/// `docker volume rm`.
fn e2e_target_volume(root: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in root.to_string_lossy().as_bytes() {
        h = (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("shotseer-e2e-target-{h:016x}")
}

/// Inside the e2e/linux container: fixture card, CLI and app, then the test under Xvfb + a D-Bus session.
fn e2e_linux_inside(card: Option<PathBuf>) -> Result<()> {
    let w = std::env::var_os("SHOTSEER_E2E_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("shotseer-e2e"));
    if std::env::var_os("SHOTSEER_E2E_REAL_CARD").is_none() {
        e2e_card(&w, card)?;
    }
    ui()?;
    let cli = built_bin(cargo().args(["build", "--release", "--bin", "shotseer"]), "shotseer")?;
    replace_exe(&cli, &w.join("shotseer-cli"))?;
    let app = built_bin(cargo().args(["build", "--release", "-p", "shotseer-app"]), "Shotseer")?;
    replace_exe(&app, &w.join("Shotseer"))?;
    run(Command::new("xvfb-run")
        .current_dir(root())
        .args(["-a", "-s", "-screen 0 1600x1000x24", "dbus-run-session", "--"])
        .arg(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["test", "-q", "-p", "shotseer-e2e", "--release", "--", "--nocapture"])
        .env("SHOTSEER_E2E", "1")
        .env("SHOTSEER_E2E_DIR", &w)
        // No GL video sink: on Mesa's software GL (Xvfb has no GPU), GStreamer 1.26's decoder now and then
        // fails to map a frame from the GL buffer pool and the clip errors on its first frame (WebKit bug
        // 309438; gone with GStreamer 1.28's DMABuf upload). The app copes (it switches to the preview
        // stream, a step checks that), but the test must see each clip play the way it was meant to.
        .env("WEBKIT_GST_DISABLE_GL_SINK", "1"))
}

/// 16 RAW+JPEG pairs spread across a real Sony card, plus three clip stubs (XML, thumbnail, first 2 MB).
fn real_card_fixture(src: &Path, dst: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(dst);
    let dcim = dst.join("DCIM/100MSDCF");
    std::fs::create_dir_all(&dcim)?;
    std::fs::create_dir_all(dst.join("M4ROOT/CLIP"))?;
    std::fs::create_dir_all(dst.join("M4ROOT/THMBNL"))?;
    let mut raws: Vec<PathBuf> = std::fs::read_dir(src.join("DCIM"))?
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("arw")))
        .collect();
    raws.sort();
    let step = (raws.len() / 16).max(1);
    for raw in raws.iter().step_by(step).take(16) {
        for ext in ["ARW", "JPG"] {
            let f = raw.with_extension(ext);
            if f.is_file() {
                std::fs::copy(&f, dcim.join(f.file_name().unwrap_or_default()))?;
            }
        }
    }
    let mut clips: Vec<PathBuf> = std::fs::read_dir(src.join("M4ROOT/CLIP"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")))
        .collect();
    clips.sort();
    for c in clips.iter().take(3) {
        let stem = c.file_stem().unwrap_or_default().to_string_lossy().to_string();
        std::fs::copy(src.join(format!("M4ROOT/CLIP/{stem}M01.XML")), dst.join(format!("M4ROOT/CLIP/{stem}M01.XML")))?;
        std::fs::copy(src.join(format!("M4ROOT/THMBNL/{stem}T01.JPG")), dst.join(format!("M4ROOT/THMBNL/{stem}T01.JPG")))?;
        let mut head = vec![0u8; 2_000_000];
        let n = std::io::Read::read(&mut std::fs::File::open(c)?, &mut head)?;
        std::fs::write(dst.join(format!("M4ROOT/CLIP/{stem}.MP4")), &head[..n])?;
    }
    Ok(())
}

/// msedgedriver must match the installed WebView2 runtime exactly.
fn edge_driver(dir: &Path) -> Result<()> {
    let key = r"HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let want = output(Command::new("powershell.exe").args(["-NoProfile", "-Command", &format!("(Get-ItemProperty '{key}').pv")]))?;
    let exe = dir.join("msedgedriver.exe");
    if output(Command::new(&exe).arg("--version")).is_ok_and(|v| v.contains(&want)) {
        return Ok(());
    }
    let zip = dir.join("edgedriver.zip");
    run(Command::new("curl")
        .args(["-fsSL", "-o"])
        .arg(&zip)
        .arg(format!("https://msedgedriver.microsoft.com/{want}/edgedriver_win64.zip")))?;
    let mut a = zip::ZipArchive::new(std::fs::File::open(&zip)?)?;
    std::io::copy(&mut a.by_name("msedgedriver.exe")?, &mut std::fs::File::create(&exe)?)?;
    Ok(())
}

/// A headless Chromium for rendering pages: Edge on Windows/WSL, Chrome or Edge on macOS, else Chromium.
fn browser() -> Result<PathBuf> {
    [
        "/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .or_else(|| which("chromium").or_else(|| which("google-chrome")))
    .context("no Edge/Chrome/Chromium for rendering")
}

/// Render app/installer/*.html with a headless Chromium (Edge on Windows/WSL, Chrome or Edge on macOS).
fn art() -> Result<()> {
    let browser = browser()?;
    // A Windows browser can only read Windows paths: work in the Windows temp folder.
    let tmp = if browser.to_string_lossy().ends_with(".exe") { windows_temp()? } else { std::env::temp_dir() }.join("shotseer-art");
    std::fs::create_dir_all(&tmp)?;
    let inst = root().join("app/installer");
    for (html, w, h, outs) in [
        ("splash.html", 560, 340, vec![(1, "splash.png")]),
        ("dmg-background.html", 640, 400, vec![(1, "dmg-background.png"), (2, "dmg-background@2x.png")]),
    ] {
        std::fs::copy(inst.join(html), tmp.join(html))?;
        for (scale, out) in outs {
            let shot = tmp.join(out);
            let _ = std::fs::remove_file(&shot); // never ship a stale render
            let url = format!("file:///{}", win_path(&tmp.join(html))?.replace('\\', "/"));
            let st = Command::new(&browser)
                .args(["--headless=new", "--disable-gpu", "--hide-scrollbars"])
                .arg(format!("--force-device-scale-factor={scale}"))
                .arg(format!("--window-size={w},{h}"))
                .arg(format!("--screenshot={}", win_path(&shot)?))
                .arg(url)
                .output()?;
            if !st.status.success() || !shot.is_file() {
                bail!("{} couldn't render {html}: {}", browser.display(), String::from_utf8_lossy(&st.stderr).trim());
            }
            std::fs::copy(&shot, inst.join(out)).with_context(|| format!("rendering {out}"))?;
            println!("→ app/installer/{out}");
        }
    }
    Ok(())
}

/// The code-signing identity for the Mac app: `SHOTSEER_MAC_IDENTITY`, or the certificate
/// fingerprint in `~/.shotseer-signing` on the build Mac (kept out of the repo), else ad-hoc ("-").
/// A real identity keeps the app's signature stable across builds, so macOS remembers the
/// permissions given to it (ad-hoc builds look like a new app every time).
fn mac_identity() -> String {
    std::env::var("SHOTSEER_MAC_IDENTITY")
        .ok()
        .or_else(|| std::fs::read_to_string(old_name::signing_record(&home())).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-".into())
}

/// Run a command that signs with `identity`. Over SSH the login keychain (the certificate's private
/// key) is locked, so a real identity's commands run in the logged-in session instead, through a
/// short-lived launch agent; their output and exit status are relayed here.
fn signing(cmd: &mut Command, identity: &str) -> Result<()> {
    if identity == "-" || std::env::var_os("SSH_CONNECTION").is_none() {
        return run(cmd);
    }
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut line = vec![q(&cmd.get_program().to_string_lossy())];
    line.extend(cmd.get_args().map(|a| q(&a.to_string_lossy())));
    eprintln!("» (in the logged-in session) {}", line.join(" "));
    let dir = std::env::temp_dir().join(format!("shotseer-sign-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let (log, done) = (dir.join("log"), dir.join("done"));
    let cwd = cmd.get_current_dir().map(Path::to_path_buf).unwrap_or_else(root);
    let mut env = String::new();
    for k in ["PATH", "DOTNET_ROOT", "MACOSX_DEPLOYMENT_TARGET", "HOME"] {
        if let Some(v) =
            cmd.get_envs().find(|(n, _)| *n == k).and_then(|(_, v)| v).map(|v| v.to_os_string()).or_else(|| std::env::var_os(k))
        {
            env.push_str(&format!("export {k}={}\n", q(&v.to_string_lossy())));
        }
    }
    let script = dir.join("run.sh");
    std::fs::write(
        &script,
        format!(
            "{env}cd {} || exit 1\n{} > {} 2>&1\necho $? > {}\n",
            q(&cwd.to_string_lossy()),
            line.join(" "),
            q(&log.to_string_lossy()),
            q(&done.to_string_lossy())
        ),
    )?;
    let label = format!("io.github.shotseer.sign.{}", std::process::id());
    let plist = dir.join("agent.plist");
    std::fs::write(
        &plist,
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>/bin/sh</string><string>{}</string></array></dict></plist>"#,
            script.display()
        ),
    )?;
    let uid = output(Command::new("id").arg("-u"))?.trim().to_string();
    let domain = format!("gui/{uid}");
    run(Command::new("launchctl").args(["bootstrap", &domain]).arg(&plist))?;
    let _ = Command::new("launchctl").args(["kickstart", &format!("{domain}/{label}")]).status();
    let start = std::time::Instant::now();
    while !done.exists() && start.elapsed() < std::time::Duration::from_secs(3600) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let _ = Command::new("launchctl").args(["bootout", &format!("{domain}/{label}")]).status();
    eprint!("{}", std::fs::read_to_string(&log).unwrap_or_default());
    let code = std::fs::read_to_string(&done).unwrap_or_default().trim().to_string();
    let _ = std::fs::remove_dir_all(&dir);
    if code != "0" {
        bail!("{:?} failed in the logged-in session (exit {code:?})", cmd.get_program());
    }
    Ok(())
}

/// The mlx.metallib from the most recent MLX build with JIT kernels (ADR 0015: ~1.5 MB; a
/// full-kernel build's 136 MB one, which a shared build folder may also hold, is never shipped).
fn newest_metallib() -> Option<PathBuf> {
    let build = mac_target_dir().join("release/build");
    std::fs::read_dir(&build)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("mlx-sys"))
        .flat_map(|e| {
            let p = e.path();
            // mlx-sys-<hash>/out/build/lib or mlx-sys/<hash>/out/build/lib
            let mut v = vec![p.join("out/build/lib/mlx.metallib")];
            if let Ok(rd) = std::fs::read_dir(&p) {
                v.extend(rd.flatten().map(|x| x.path().join("out/build/lib/mlx.metallib")));
            }
            v
        })
        .filter(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() < 32 << 20))
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
}

/// Run a task on the Mac build host: push the source (and the built frontend), then `cargo xtask <task>` there.
fn mac(task: &[String]) -> Result<()> {
    let host = std::env::var("SHOTSEER_MAC")
        .ok()
        .or_else(|| std::fs::read_to_string(home().join("mac")).ok().map(|s| s.trim().to_string()))
        .context("set SHOTSEER_MAC=user@host (or put it in ~/mac)")?;
    // It goes on an ssh command line: a plain user@host only.
    if host.starts_with('-') || !host.chars().all(|c| c.is_ascii_alphanumeric() || "@.-_:".contains(c)) {
        bail!("SHOTSEER_MAC must look like user@host, not {host:?}");
    }
    ui()?; // the Mac has no node: send it the built frontend
    run(Command::new("rsync")
        .current_dir(root())
        .args([
            "-az",
            "--delete",
            "--exclude",
            "/target",
            "--exclude",
            "node_modules",
            "--exclude",
            "/.git",
            "--exclude",
            ".DS_Store",
            "--exclude",
            "/.claude",
        ])
        .arg("./")
        .arg(format!("{host}:src/shotseer/")))?;
    let cmd = format!(
        "export PATH=$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.dotnet/tools:$PATH; cd ~/src/shotseer && cargo xtask {}",
        task.iter().map(|a| format!("'{}'", a.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ")
    );
    run(Command::new("ssh").args(["-o", "BatchMode=yes", &host, &cmd]))
}

/// stream MAC: the macOS signing helpers of `package_mac`.
#[cfg(test)]
mod mac_signing_tests {
    use super::*;

    #[test]
    fn identities_from_security_output() {
        let listed = r#"  1) 1122334455667788990011223344556677889900 "Apple Development: someone@example.com (ZYXWV98765)"
  2) 0123456789ABCDEF0123456789ABCDEF01234567 "Developer ID Application: Someone (TEAMID1234)"
     2 valid identities found"#;
        let ids = mac_identities(listed);
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[1].0, "0123456789ABCDEF0123456789ABCDEF01234567");
        assert!(ids[1].1.starts_with("Developer ID Application"));
        let s = MacSigning { identity: ids[0].0.clone(), name: ids[0].1.clone(), profile: Some("p".into()) };
        assert!(!s.developer_id() && s.notary_profile().is_none(), "no notarising with a development certificate");
        let s = MacSigning { identity: ids[1].0.clone(), name: ids[1].1.clone(), profile: Some("p".into()) };
        assert_eq!(s.notary_profile(), Some("p"));
    }

    #[test]
    fn dmg_says_apple_silicon() {
        assert_eq!(mac_dmg_name("0.2.0"), "Shotseer-0.2.0-arm64.dmg");
        assert!(MAC_DMG_VOLUME.contains("Apple silicon") && MAC_DMG_VOLUME.contains("macOS 14"));
    }

    /// A small bundle with a main executable and a nested tool, signed ad-hoc the way `package_mac`
    /// signs (inside-out, hardened runtime, entitlements): `codesign --verify --strict` passes and
    /// both carry the runtime flag.
    #[cfg(target_os = "macos")]
    #[test]
    fn signs_inside_out_with_hardened_runtime() {
        let dir = std::env::temp_dir().join(format!("xtask-sign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = dir.join("Shotseer.app");
        let bin = app.join("Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleExecutable</key><string>Shotseer</string><key>CFBundleIdentifier</key><string>io.github.shotseer.test</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#,
        )
        .unwrap();
        let src = dir.join("main.c");
        std::fs::write(&src, "int main(void){return 0;}").unwrap();
        for name in ["Shotseer", "shotseer-cli"] {
            assert!(Command::new("cc").arg(&src).arg("-o").arg(bin.join(name)).status().unwrap().success());
        }
        std::fs::write(app.join("Contents/Resources/mlx.metallib"), b"data").unwrap();
        std::os::unix::fs::symlink("../Resources/mlx.metallib", bin.join("mlx.metallib")).unwrap();
        assert_eq!(mac_nested_code(&app).unwrap(), vec![bin.join("Shotseer"), bin.join("shotseer-cli")], "symlinks and data skipped");
        let s = MacSigning { identity: "-".into(), name: String::new(), profile: None };
        s.app(&app).unwrap();
        for f in [app.clone(), bin.join("shotseer-cli")] {
            let o = Command::new("codesign").args(["-d", "--verbose=2"]).arg(&f).output().unwrap();
            let text = String::from_utf8_lossy(&o.stderr);
            assert!(text.lines().any(|l| l.contains("flags=") && l.contains("runtime")), "{f:?}: {text}");
        }
        let o = Command::new("codesign").args(["-d", "--entitlements", "-", "--xml"]).arg(&app).output().unwrap();
        assert!(String::from_utf8_lossy(&o.stdout).contains("disable-library-validation"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    /// J14-01: no two files of the Windows install differ only by case in one folder, the CLI is
    /// `shotseer.exe` in the folder that goes on PATH, and that folder holds nothing else.
    #[test]
    fn the_windows_cli_has_its_own_folder_and_name() {
        let mut seen = std::collections::HashSet::new();
        for (_, packed) in super::WIN_PACK {
            assert!(seen.insert(packed.to_lowercase()), "{packed} clashes with another file on Windows");
        }
        let on_path: Vec<&str> =
            super::WIN_PACK.iter().map(|(_, p)| *p).filter(|p| p.rsplit_once('/').map(|(d, _)| d) == Some(super::WIN_CLI_DIR)).collect();
        assert_eq!(on_path, ["bin/shotseer.exe"], "only the CLI is in the PATH folder");
        assert!(super::WIN_PACK.iter().any(|(_, p)| *p == "Shotseer.exe"), "the app stays at the top (Velopack's mainExe)");
    }

    #[test]
    fn unsafe_needs_a_safety_comment() {
        let src = "fn a() {\n    // SAFETY: fine.\n    unsafe { x() };\n    unsafe { y() };\n    // SAFETY: an attribute may sit between.\n    #[allow(deprecated)]\n    let v = unsafe { z() };\n    let w = foo(unsafe { q() }); // SAFETY: same line\n}\nunsafe impl Send for T {}\nunsafe fn f() {}\nlet not_unsafe_block = 1;\n";
        assert_eq!(super::unsafe_without_safety(src), vec![4, 10]);
    }

    #[test]
    fn each_checkout_has_its_own_linux_target_volume() {
        let a = super::e2e_target_volume(std::path::Path::new("/Users/x/src/shotseer"));
        let b = super::e2e_target_volume(std::path::Path::new("/Users/x/src/shotseer-wt/A1"));
        assert_ne!(a, b);
        assert_eq!(a, super::e2e_target_volume(std::path::Path::new("/Users/x/src/shotseer")));
        assert!(a.starts_with("shotseer-e2e-target-") && a.len() == "shotseer-e2e-target-".len() + 16);
    }
    use super::*;

    /// The test bridge is opt-in: never a default feature of the app.
    #[test]
    fn e2e_feature_is_not_default() {
        let toml = std::fs::read_to_string(root().join("app/Cargo.toml")).unwrap();
        let default = toml.lines().find(|l| l.trim_start().starts_with("default =")).expect("default features");
        assert!(!default.contains("e2e"), "{default}");
    }

    /// `package` refuses a binary that carries the bridge's marker, and passes one without.
    #[test]
    fn package_refuses_the_test_bridge() {
        let dir = std::env::temp_dir().join(format!("shotseer-xtask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (with, without) = (dir.join("with"), dir.join("without"));
        std::fs::write(&with, [b"\0\x01junk".as_slice(), TEST_BRIDGE_MARKER, b"more"].concat()).unwrap();
        std::fs::write(&without, b"shotseer-e2e-bridge/ plain binary").unwrap();
        assert!(refuse_test_bridge(&with).is_err());
        assert!(refuse_test_bridge(&without).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The marker the guard looks for is the bridge's own.
    #[test]
    fn marker_matches_the_bridge() {
        let src = std::fs::read_to_string(root().join("app/src/e2e_bridge.rs")).unwrap();
        assert!(src.contains(&format!("MARKER: &str = \"{}\"", std::str::from_utf8(TEST_BRIDGE_MARKER).unwrap())));
    }
}
