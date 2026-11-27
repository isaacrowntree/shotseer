//! siftshot's project tasks, the same on Windows, macOS, Linux and WSL: `cargo xtask <task>`.
//!
//! ```text
//! check            fmt, clippy (library, CLI, app), svelte-check, tests: what CI runs
//! ui               build the frontend (app/dist)
//! app              build the desktop app for this OS (from WSL: for Windows)
//! package [ver]    installers + update feed: Velopack on Windows (also from WSL), Velopack + DMG on macOS
//! e2e [card]       drive the real Windows app (synthetic card, or a real card's folder) (Windows/WSL)
//! art              render the installer splash and DMG background (headless Edge/Chrome)
//! gen              regenerate the frontend bindings and the CLI docs (also done by `check`)
//! shortcuts        write site/shortcuts.html from the app's shortcut table (app/frontend/src/lib/keys.ts)
//! notices          write THIRD_PARTY_NOTICES.md and site/licenses.html (licences of everything shipped)
//! mac <task…>      run a task on the Mac build host over SSH (address: $SIFTSHOT_MAC or ~/mac)
//! clean [--dry-run] remove stale build outputs from target/ (also done after every build task)
//! ```
//! Read CLAUDE.md for the machines and tools these expect.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

mod macinstall; // stream MACBUILD: `cargo xtask mac-install` (./build-mac.sh)
mod oss; // licences: cargo-deny, THIRD_PARTY_NOTICES.md (stream OSS)

const WIN: &str = "x86_64-pc-windows-gnu";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("check") => check(),
        Some("ui") => ui(),
        Some("app") => app(),
        Some("package") => package(args.get(1).cloned()),
        Some("e2e") => e2e(args.get(1).map(PathBuf::from)),
        Some("art") => art(),
        Some("gen" | "bindings" | "cli-docs") => generate(),
        Some("shortcuts") => shortcuts(false),
        Some("notices") => oss::notices(args.iter().any(|a| a == "--check")),
        Some("mac") => mac(&args[1..]),
        Some("mac-install") => macinstall::run_task(&args[1..]), // stream MACBUILD
        Some("clean") => sweep(args.iter().any(|a| a == "--dry-run" || a == "-n"), true),
        _ => {
            println!(
                "{}",
                include_str!("main.rs").lines().skip(3).take(10).map(|l| l.trim_start_matches("//! ")).collect::<Vec<_>>().join("\n")
            );
            Ok(())
        }
    };
    if let Err(e) = r {
        eprintln!("xtask: {e:#}");
        std::process::exit(1);
    }
    // Builds leave a new copy of every changed unit behind and cargo never removes the old ones (tens of
    // GB within days): sweep after anything that builds. SIFTSHOT_KEEP_BUILDS=1 turns it off.
    let built = matches!(
        args.first().map(String::as_str),
        Some("check" | "app" | "package" | "e2e" | "gen" | "bindings" | "cli-docs" | "mac-install")
    );
    if built && std::env::var_os("SIFTSHOT_KEEP_BUILDS").is_none() {
        let _ = sweep(false, false);
    }
}

// ---------- stale build outputs ----------

/// The workspace's own packages: rebuilt on every change, so their old units pile up fastest.
const OURS: &[&str] = &["siftshot", "siftshot-app", "siftshot-e2e", "xtask"];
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
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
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
    if let Some(pnpm) = which("pnpm") {
        if !fe.join("node_modules").is_dir() {
            run(Command::new(&pnpm).current_dir(&fe).args(["install", "--frozen-lockfile"]))?;
        }
        return run(Command::new(pnpm).current_dir(&fe).arg("build"));
    }
    match which("node") {
        Some(node) if fe.join("node_modules").is_dir() => {
            run(Command::new(node).current_dir(&fe).args(["node_modules/vite/bin/vite.js", "build"]))
        }
        _ if root().join("app/dist/index.html").is_file() => {
            eprintln!("xtask: no node/pnpm here; using the existing app/dist (built elsewhere)");
            Ok(())
        }
        _ => bail!("no node/pnpm to build the frontend, and no app/dist"),
    }
}

/// Generated from the Rust source by tests, committed, and checked for drift by `check` and CI:
/// the frontend's commands, events and types (tauri-specta, a test in app/src/main.rs) and the
/// CLI's man pages, completions and reference page (clap, src/cli/docs.rs).
const GENERATED: &[&str] = &["app/frontend/src/lib/bindings.ts", "docs/cli", "site/cli.html"];

/// The app's tests, which write `bindings.ts`. The app builds only for Windows from WSL, so there the
/// tests are a Windows program (WSL runs it; it needs WebView2Loader.dll beside it).
fn app_tests() -> Result<()> {
    let mut c = cargo();
    c.args(["test", "-q", "-p", "siftshot-app"]).env("MACOSX_DEPLOYMENT_TARGET", "14.0");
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
    let mut c = Command::new(node);
    c.current_dir(&fe).arg("scripts/shortcuts-page.mjs");
    if check {
        c.arg("--check");
    }
    run(&mut c)
}

/// Regenerate everything in [`GENERATED`].
fn generate() -> Result<()> {
    ui()?; // the app embeds app/dist
    app_tests()?;
    run(cargo().args(["test", "-q", "--bin", "siftshot", "cli_docs"]))
}

fn check() -> Result<()> {
    run(cargo().args(["fmt", "--all", "--check"]))?;
    // Everything but the app (checked below, per platform) and the UI test (Windows-only driver).
    let all = ["--workspace", "--exclude", "siftshot-app"];
    run(cargo().args(["clippy", "-q", "--all-targets"]).args(all).args(["--", "-D", "warnings"]))?;
    ui()?;
    // The app needs a webview: check it for Windows from WSL, natively elsewhere.
    let mut c = cargo();
    c.args(["clippy", "-q", "-p", "siftshot-app", "--all-targets"]);
    if wsl() {
        c.args(["--target", WIN]);
    }
    run(c.args(["--", "-D", "warnings"]).env("MACOSX_DEPLOYMENT_TARGET", "14.0"))?;
    // The tests regenerate the frontend's bindings (app) and the CLI docs (library): they must match
    // what's committed exactly. (Copies without git history, like the Mac's synced source, just regenerate.)
    app_tests()?;
    let fe = root().join("app/frontend");
    if let Some(node) = which("node").filter(|_| fe.join("node_modules").is_dir()) {
        run(Command::new(node).current_dir(&fe).args(["node_modules/svelte-check/bin/svelte-check", "--fail-on-warnings"]))?;
        shortcuts(true)?;
    }
    run(cargo().args(["test", "-q", "--workspace", "--exclude", "siftshot-app", "--exclude", "siftshot-e2e"]))?;
    oss::check()?; // licence policy (cargo-deny) and fresh third-party notices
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
    c.args(["build", "-q", "--release", "-p", "siftshot-app"]);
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

/// Windows (natively or from WSL): Velopack Setup.exe + update feed in target/velopack/Releases.
/// Install id SiftshotApp: "Siftshot" is the data folder's name on case-insensitive Windows (ADR 0002).
fn package_windows(v: &str) -> Result<()> {
    let cross = !cfg!(windows);
    let rel = if cross { root().join("target").join(WIN).join("release") } else { root().join("target/release") };
    ui()?;
    let tgt: &[&str] = if cross { &["--target", WIN] } else { &[] };
    run(cargo().args(["build", "-q", "--release", "--bin", "siftshot"]).args(tgt))?;
    // Never leave siftshot.exe beside Siftshot.exe: Windows paths ignore case.
    let pack = root().join("target/velopack/pack");
    let _ = std::fs::remove_dir_all(&pack);
    std::fs::create_dir_all(&pack)?;
    std::fs::rename(rel.join("siftshot.exe"), pack.join("siftshot-cli.exe"))?;
    run(cargo().args(["build", "-q", "--release", "-p", "siftshot-app"]).args(tgt))?;
    std::fs::copy(rel.join("Siftshot.exe"), pack.join("Siftshot.exe")).context("Siftshot.exe")?;
    oss::ship(&pack)?; // LICENSE + THIRD_PARTY_NOTICES.md beside the app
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
        .args(["pack", "--packId", "SiftshotApp", "--packVersion", v, "--packTitle", "Siftshot", "--packAuthors", "siftshot contributors"])
        .arg("--packDir")
        .arg(&pack)
        .args(["--mainExe", "Siftshot.exe", "--icon", "app/icons/icon.ico", "--splashImage", "app/installer/splash.png"])
        .args([
            "--splashProgressColor",
            "#F0B23E",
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

/// macOS: Siftshot.app (+ siftshot-cli inside) → Velopack feed → drag-to-Applications DMG.
///
/// Signing (stream MAC, M1/M27): every executable inside-out with the hardened runtime and a secure
/// timestamp, the app with `app/Siftshot.entitlements`, the DMG too. With a *Developer ID
/// Application* identity and a notarytool keychain profile it also notarises and staples the app
/// and the DMG; without them it signs with what there is and says what's missing.
fn package_mac(v: &str) -> Result<()> {
    let tools = format!("{0}/.local/bin:{0}/.cargo/bin:{0}/.dotnet/tools:{1}", home().display(), std::env::var("PATH").unwrap_or_default());
    // SAFETY: single-threaded task runner, before spawning anything.
    unsafe { std::env::set_var("PATH", &tools) };
    unsafe { std::env::set_var("MACOSX_DEPLOYMENT_TARGET", "14.0") };
    let sign = MacSigning::find();
    sign.report();
    ui()?;
    run(cargo().args(["build", "-q", "--release", "--bin", "siftshot"]))?;
    let target = mac_target_dir();
    // macOS disks ignore case: target/release/siftshot (CLI) and Siftshot (app) are one file, so
    // the app build would overwrite the CLI. Set the CLI aside first.
    let cli = target.join("siftshot-cli");
    std::fs::copy(target.join("release/siftshot"), &cli)?;
    run(cargo().current_dir(root().join("app")).args([
        "tauri",
        "build",
        "--bundles",
        "app",
        "-c",
        r#"{"build":{"beforeBuildCommand":""},"bundle":{"active":true}}"#,
    ]))?;
    let app = target.join("release/bundle/macos/Siftshot.app");
    std::fs::copy(&cli, app.join("Contents/MacOS/siftshot-cli"))?;
    oss::ship(&app.join("Contents/Resources"))?; // LICENSE + THIRD_PARTY_NOTICES.md (sealed with the bundle)
    // Guard: it must really be the CLI (not a second copy of the app).
    let out = Command::new(app.join("Contents/MacOS/siftshot-cli")).arg("--version").output()?;
    if !out.status.success() || !String::from_utf8_lossy(&out.stdout).to_lowercase().contains("siftshot") {
        bail!("Contents/MacOS/siftshot-cli isn't the CLI");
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
    for exe in ["Siftshot", "siftshot-cli"] {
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
    c.args(["pack", "--packId", "SiftshotApp", "--packVersion", v, "--packTitle", "Siftshot", "--packAuthors", "siftshot contributors"])
        .arg("--packDir")
        .arg(&app)
        .args(["--mainExe", "Siftshot", "--bundleId", "io.github.siftshot", "--noInst"])
        // Sign after Velopack adds its updater, so the update packages carry a sealed app too
        // (hardened runtime, the same entitlements; notarised when the profile exists).
        .args(["--signAppIdentity", &sign.identity])
        .arg("--signEntitlements")
        .arg(mac_entitlements())
        .arg("--icon")
        .arg(app.join("Contents/Resources/Siftshot.icns"))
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
    run(Command::new("ditto").args(["-x", "-k"]).arg(out.join("SiftshotApp-osx-Portable.zip")).arg(&stage))?;
    let staged = stage.join("Siftshot.app");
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
const MAC_DMG_VOLUME: &str = "Siftshot (Apple silicon, macOS 14+)";

fn mac_dmg_name(v: &str) -> String {
    format!("Siftshot-{v}-arm64.dmg")
}

/// Where cargo builds (`CARGO_TARGET_DIR` when set, as for a shared build folder).
fn mac_target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"))
}

/// The app's hardened-runtime entitlements (app/Siftshot.entitlements).
fn mac_entitlements() -> PathBuf {
    root().join("app/Siftshot.entitlements")
}

/// How this Mac can sign: the identity, what kind it is, and the notary profile if any.
struct MacSigning {
    /// A certificate fingerprint or name, or "-" (ad-hoc).
    identity: String,
    /// "Developer ID Application: …", "Apple Development: …", or "" for ad-hoc.
    name: String,
    /// `xcrun notarytool store-credentials <profile>` name: `SIFTSHOT_NOTARY_PROFILE` or `~/.siftshot-notary`.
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
        let profile = std::env::var("SIFTSHOT_NOTARY_PROFILE")
            .ok()
            .or_else(|| std::fs::read_to_string(home().join(".siftshot-notary")).ok())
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
                "xtask: no notary profile: run `xcrun notarytool store-credentials siftshot-notary --apple-id … --team-id …` \
                 and put the name in ~/.siftshot-notary (or SIFTSHOT_NOTARY_PROFILE)."
            );
        }
    }

    /// Sign a bundle inside-out: nested executables first, then the app with its entitlements.
    fn app(&self, app: &Path) -> Result<()> {
        let main = app.join("Contents/MacOS/Siftshot");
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

/// The Windows UI test: fixture card, matching WebDriver, fresh app build, then the test.
fn e2e(card: Option<PathBuf>) -> Result<()> {
    if !(cfg!(windows) || wsl()) {
        bail!("the UI test drives the Windows app: run it on Windows or WSL");
    }
    let w = windows_temp()?.join("siftshot-e2e");
    std::fs::create_dir_all(w.join("drivers"))?;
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
    edge_driver(&w.join("drivers"))?;
    if !w.join("drivers/tauri-driver.exe").is_file() {
        run(cargo().args(["install", "-q", "tauri-driver", "--locked", "--target", WIN, "--root"]).arg(w.join("drivers/td")))?;
        std::fs::copy(w.join("drivers/td/bin/tauri-driver.exe"), w.join("drivers/tauri-driver.exe"))?;
    }
    app()?;
    let rel = if wsl() { root().join("target").join(WIN).join("release") } else { root().join("target/release") };
    std::fs::copy(rel.join("Siftshot.exe"), w.join("Siftshot.exe"))?;
    // The CLI for this host (the test reads exported files' metadata with it), named so it can never
    // be confused with Siftshot.exe on a case-insensitive disk.
    run(cargo().args(["build", "-q", "--release", "--bin", "siftshot"]))?;
    let exe = if cfg!(windows) { "siftshot.exe" } else { "siftshot" };
    std::fs::copy(root().join("target/release").join(exe), w.join(if cfg!(windows) { "siftshot-cli.exe" } else { "siftshot-cli" }))?;
    run(cargo().args(["test", "-q", "-p", "siftshot-e2e", "--release", "--", "--nocapture"]).env("SIFTSHOT_E2E", "1"))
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
                std::fs::copy(&f, dcim.join(f.file_name().unwrap()))?;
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
        let stem = c.file_stem().unwrap().to_string_lossy().to_string();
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

/// Render app/installer/*.html with a headless Chromium (Edge on Windows/WSL, Chrome or Edge on macOS).
fn art() -> Result<()> {
    let browser = [
        "/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .or_else(|| which("chromium").or_else(|| which("google-chrome")))
    .context("no Edge/Chrome/Chromium for rendering")?;
    // A Windows browser can only read Windows paths: work in the Windows temp folder.
    let tmp = if browser.to_string_lossy().ends_with(".exe") { windows_temp()? } else { std::env::temp_dir() }.join("siftshot-art");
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

/// The code-signing identity for the Mac app: `SIFTSHOT_MAC_IDENTITY`, or the certificate
/// fingerprint in `~/.siftshot-signing` on the build Mac (kept out of the repo), else ad-hoc ("-").
/// A real identity keeps the app's signature stable across builds, so macOS remembers the
/// permissions given to it (ad-hoc builds look like a new app every time).
fn mac_identity() -> String {
    std::env::var("SIFTSHOT_MAC_IDENTITY")
        .ok()
        .or_else(|| std::fs::read_to_string(home().join(".siftshot-signing")).ok())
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
    let dir = std::env::temp_dir().join(format!("siftshot-sign-{}", std::process::id()));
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
    let label = format!("io.github.siftshot.sign.{}", std::process::id());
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
    let host = std::env::var("SIFTSHOT_MAC")
        .ok()
        .or_else(|| std::fs::read_to_string(home().join("mac")).ok().map(|s| s.trim().to_string()))
        .context("set SIFTSHOT_MAC=user@host (or put it in ~/mac)")?;
    // It goes on an ssh command line: a plain user@host only.
    if host.starts_with('-') || !host.chars().all(|c| c.is_ascii_alphanumeric() || "@.-_:".contains(c)) {
        bail!("SIFTSHOT_MAC must look like user@host, not {host:?}");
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
        .arg(format!("{host}:src/siftshot/")))?;
    let cmd = format!(
        "export PATH=$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.dotnet/tools:$PATH; cd ~/src/siftshot && cargo xtask {}",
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
        let listed = r#"  1) CEFADCC5F9DBDC193628A605E7B19356A2DB077F "Apple Development: someone@example.com (8JFXXRD9V7)"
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
        assert_eq!(mac_dmg_name("0.2.0"), "Siftshot-0.2.0-arm64.dmg");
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
        let app = dir.join("Siftshot.app");
        let bin = app.join("Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleExecutable</key><string>Siftshot</string><key>CFBundleIdentifier</key><string>io.github.siftshot.test</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#,
        )
        .unwrap();
        let src = dir.join("main.c");
        std::fs::write(&src, "int main(void){return 0;}").unwrap();
        for name in ["Siftshot", "siftshot-cli"] {
            assert!(Command::new("cc").arg(&src).arg("-o").arg(bin.join(name)).status().unwrap().success());
        }
        std::fs::write(app.join("Contents/Resources/mlx.metallib"), b"data").unwrap();
        std::os::unix::fs::symlink("../Resources/mlx.metallib", bin.join("mlx.metallib")).unwrap();
        assert_eq!(mac_nested_code(&app).unwrap(), vec![bin.join("Siftshot"), bin.join("siftshot-cli")], "symlinks and data skipped");
        let s = MacSigning { identity: "-".into(), name: String::new(), profile: None };
        s.app(&app).unwrap();
        for f in [app.clone(), bin.join("siftshot-cli")] {
            let o = Command::new("codesign").args(["-d", "--verbose=2"]).arg(&f).output().unwrap();
            let text = String::from_utf8_lossy(&o.stderr);
            assert!(text.lines().any(|l| l.contains("flags=") && l.contains("runtime")), "{f:?}: {text}");
        }
        let o = Command::new("codesign").args(["-d", "--entitlements", "-", "--xml"]).arg(&app).output().unwrap();
        assert!(String::from_utf8_lossy(&o.stdout).contains("disable-library-validation"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
