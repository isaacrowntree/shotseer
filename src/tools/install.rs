//! Installing a known tool through uv (contract §4): `uv tool install --python 3.12
//! git+<repo>@<rev>` into `<components>/tool-<id>/<rev>/`, with uv's managed Python in
//! `<components>/uv-python` and nothing from the user's own Python or uv settings.
//!
//! A uv tool's virtual environment has absolute paths in it, so it can't be built in a staging
//! folder and renamed like other components. Each revision gets its own folder instead, and
//! `component.json` (written atomically, last) switches to it: the tool in use is replaced in one
//! step, and an interrupted install leaves the previous one working. Older revision folders are
//! removed afterwards (one still in use on Windows is removed by the next install).

use super::runner::{self, Cancel};
use super::{Known, Tool};
use crate::components;
use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The component id of a tool: `tool-<id>`.
pub fn component_id(k: &Known) -> String {
    format!("tool-{}", k.id)
}

pub fn tool_dir(k: &Known) -> PathBuf {
    components::dir(&component_id(k))
}

fn exe_name(k: &Known) -> String {
    if cfg!(windows) { format!("{}.exe", k.exe) } else { k.exe.to_string() }
}

/// The installed program, if Shotseer installed this tool and it's whole.
pub fn installed_exe(k: &Known) -> Option<PathBuf> {
    let i = components::installed(&component_id(k))?;
    i.files.first().map(|f| tool_dir(k).join(f))
}

/// The installed version label (`<tool version> (<rev>)`).
pub fn installed_version(k: &Known) -> Option<String> {
    components::installed(&component_id(k)).map(|i| i.version)
}

/// What uv installs: the pinned revision from the tool's repository, or `from` (a local checkout or
/// another git URL, for testing a tool before it's published). With an NVIDIA GPU the tool's CUDA
/// extra comes along, so no system CUDA/cuDNN setup is needed.
pub fn spec(k: &Known, from: Option<&str>, nvidia: bool) -> String {
    let extra = k.nvidia_extra.filter(|_| nvidia).map(|e| format!("[{e}]")).unwrap_or_default();
    match from {
        Some(f) if Path::new(f).exists() => {
            let abs = std::path::absolute(f).unwrap_or_else(|_| PathBuf::from(f));
            if extra.is_empty() { abs.display().to_string() } else { format!("{}{extra} @ {}", k.id, file_url(&abs)) }
        }
        Some(f) => format!("{}{extra} @ {}", k.id, if f.starts_with("git+") { f.to_string() } else { format!("git+{f}") }),
        None => format!("{}{extra} @ git+{}@{}", k.id, k.repo, k.rev),
    }
}

fn file_url(p: &Path) -> String {
    let s = p.display().to_string().replace('\\', "/");
    if s.starts_with('/') { format!("file://{s}") } else { format!("file:///{s}") }
}

/// The environment uv runs with: its Python, cache and tool folders inside Shotseer's, and no user
/// configuration.
fn uv_env(c: &mut Command, tools: &Path, bin: &Path) {
    let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("uv");
    c.env("UV_TOOL_DIR", tools)
        .env("UV_TOOL_BIN_DIR", bin)
        .env("UV_PYTHON_INSTALL_DIR", components::root().join("uv-python"))
        .env("UV_PYTHON_PREFERENCE", "only-managed")
        .env("UV_CACHE_DIR", cache)
        .env("UV_NO_CONFIG", "1")
        .env("UV_NO_PROGRESS", "1")
        .env_remove("VIRTUAL_ENV")
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME");
}

/// Install (or update) `k`; `progress` gets a line at a time. Returns the installed tool.
pub fn install(k: &Known, from: Option<&str>, cancel: &Cancel, progress: &mut dyn FnMut(&str)) -> Result<Tool> {
    let ctl = components::Ctl { cancel: cancel_flag(cancel), ..Default::default() };
    progress("Checking for uv…");
    let uv = components::ensure_uv(&ctl, &mut |_, got, total, what| {
        if !what.is_empty() {
            progress(&format!("uv: {what} ({} of {} MB)", got / 1_000_000, total / 1_000_000));
        }
    })?;
    let label = match from {
        None => k.rev.chars().take(12).collect::<String>(),
        Some(_) => format!("local-{}", chrono::Local::now().format("%Y%m%d%H%M%S")),
    };
    let base = tool_dir(k);
    let here = base.join(&label);
    let _ = std::fs::remove_dir_all(&here); // a previous attempt at the same revision
    std::fs::create_dir_all(&here)?;
    let (tools, bin) = (here.join("tools"), here.join("bin"));
    let spec = spec(k, from, components::has_nvidia());
    progress(&format!("Installing {spec}"));
    let mut c = Command::new(&uv);
    c.args(["tool", "install", "--force", "--python", k.python])
        .arg(&spec)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    uv_env(&mut c, &tools, &bin);
    let res = run_logged(c, cancel, progress);
    if let Err(e) = res {
        let _ = std::fs::remove_dir_all(&here);
        return Err(e);
    }
    let exe = bin.join(exe_name(k));
    if !exe.is_file() {
        let _ = std::fs::remove_dir_all(&here);
        bail!("uv finished but {} isn't there", exe.display());
    }
    let tool = Tool { id: k.id.to_string(), command: vec![exe.clone()], env: vec![], source: super::Source::Installed };
    let (d, _) = runner::describe(&tool).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&here);
    })?;
    if d.id != k.id {
        let _ = std::fs::remove_dir_all(&here);
        bail!("the installed tool says it is {:?}, not {}", d.id, k.id);
    }
    let rel = exe.strip_prefix(&base).context("tool outside its folder")?.to_string_lossy().replace('\\', "/");
    let meta = components::Installed { version: format!("{} ({label})", d.version), detail: spec, files: vec![rel] };
    crate::records::write_atomic(&base.join("component.json"), &serde_json::to_vec_pretty(&meta)?)?;
    // The switch is done; the old revisions can go (one in use stays until next time).
    for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        if e.path().is_dir() && e.file_name().to_string_lossy() != label {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    progress(&format!("Installed {} {}", d.name, d.version));
    Ok(tool)
}

/// Remove an installed tool (and every revision folder).
pub fn remove(k: &Known) -> Result<()> {
    let base = tool_dir(k);
    if base.exists() {
        std::fs::remove_dir_all(&base).with_context(|| format!("removing {} (in use? close it and try again)", base.display()))?;
    }
    Ok(())
}

fn cancel_flag(c: &Cancel) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    // Bridge: a watcher thread mirrors the tool Cancel onto the components' flag.
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (c, f) = (c.clone(), flag.clone());
    std::thread::spawn(move || {
        while std::sync::Arc::strong_count(&f) > 1 {
            if c.is_cancelled() {
                f.store(true, std::sync::atomic::Ordering::SeqCst);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    flag
}

/// Run `c`, passing its output on line by line; killed on Cancel.
fn run_logged(mut c: Command, cancel: &Cancel, progress: &mut dyn FnMut(&str)) -> Result<()> {
    let mut child = c.spawn().context("starting uv")?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let mut readers = vec![];
    if let Some(o) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || BufReader::new(o).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l)))));
    }
    if let Some(e) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || BufReader::new(e).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l)))));
    }
    drop(tx);
    let mut tail: Vec<String> = vec![];
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(l) => {
                progress(&l);
                tail.push(l);
                if tail.len() > 20 {
                    tail.remove(0);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
        }
    }
    let st = child.wait()?;
    for r in readers {
        let _ = r.join();
    }
    if cancel.is_cancelled() {
        bail!("cancelled");
    }
    if !st.success() {
        bail!("uv couldn't install the tool ({st}): {}", tail.join("\n"));
    }
    Ok(())
}
