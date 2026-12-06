//! Runs a tool's `describe`, `run` and `prepare` (contract §1–3): spawns it, reads its JSON lines
//! as they come, passes each event on, cancels it by signal (SIGTERM; Ctrl-Break on Windows) and
//! kills it only if it ignores that, gives up on a tool that goes silent, and reports how it ended.

use super::Tool;
use super::contract::{Describe, Event, Exit};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Asks a running tool to stop. Clones share the flag.
#[derive(Clone, Default, Debug)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Timing limits for one run.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Give up when the tool prints nothing for this long (a hung tool). A model compile can be
    /// quiet for minutes, so the default is generous.
    pub idle: Duration,
    /// After asking it to stop, how long it may take to finish the current file before it's killed.
    pub grace: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { idle: Duration::from_secs(20 * 60), grace: Duration::from_secs(15) }
    }
}

/// How a run went.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The exit code (None: killed by a signal).
    pub code: Option<i32>,
    pub events: Vec<Event>,
    /// stdout lines that weren't JSON events (a contract breach: stdout is for JSON lines only).
    pub stray: Vec<String>,
    /// The end of stderr (what the tool told humans), for error messages.
    pub stderr: String,
    /// Shotseer asked it to stop (Cancel).
    pub cancelled: bool,
    /// It printed nothing for `Limits::idle` and was stopped.
    pub timed_out: bool,
    /// It ignored the stop request and was killed.
    pub killed: bool,
}

impl Report {
    pub fn exit(&self) -> Exit {
        match self.code {
            Some(c) => Exit::from_code(c),
            None if self.cancelled => Exit::Cancelled,
            None => Exit::Other(-1),
        }
    }

    /// (input, output) for each `result` event.
    pub fn results(&self) -> Vec<(String, String)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                Event::Result { input, output, .. } => Some((input.clone(), output.clone())),
                _ => None,
            })
            .collect()
    }

    /// Each `result` with every input it covers and every file it made (contract §2 `inputs`/`outputs`).
    pub fn made(&self) -> Vec<super::contract::Made> {
        self.events.iter().filter_map(Event::made).collect()
    }

    /// Every input some `result` covers.
    pub fn covered(&self) -> std::collections::BTreeSet<String> {
        self.made().into_iter().flat_map(|m| m.inputs).collect()
    }

    /// (input, message, code) for each `error` event.
    pub fn errors(&self) -> Vec<(Option<String>, String, Option<String>)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                Event::Error { input, message, code } => Some((input.clone(), message.clone(), code.clone())),
                _ => None,
            })
            .collect()
    }

    /// One sentence for a failed run.
    pub fn problem(&self) -> Option<String> {
        if self.timed_out {
            return Some("The tool stopped responding and was stopped.".into());
        }
        let errs = self.errors();
        match self.exit() {
            Exit::Ok => None,
            Exit::Cancelled => Some("Cancelled.".into()),
            Exit::SomeFailed => {
                Some(format!("{} of the photos failed: {}", errs.len(), errs.first().map(|e| e.1.as_str()).unwrap_or("see the log")))
            }
            Exit::BadArgs => {
                Some(format!("The tool refused the settings: {}", errs.last().map(|e| e.1.as_str()).unwrap_or(self.stderr.trim())))
            }
            Exit::CantRun => Some(errs.last().map(|e| e.1.clone()).unwrap_or_else(|| "The tool can't run on this computer.".into())),
            Exit::Other(c) => Some(format!("The tool failed (exit {c}): {}", last_line(&self.stderr))),
        }
    }
}

fn last_line(s: &str) -> &str {
    s.trim().lines().last().unwrap_or("no message")
}

fn command(tool: &Tool, args: &[String]) -> Result<Command> {
    let (exe, pre) = tool.command.split_first().ok_or_else(|| anyhow!("{} has no command", tool.id))?;
    let mut c = Command::new(exe);
    c.args(pre).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // The ffmpeg Shotseer uses (its component, or the one it found) first on PATH: video tools
    // (focalcut) call ffmpeg/ffprobe by name, and an app opened from Finder has a minimal PATH.
    if let Some(dir) = crate::video::ffmpeg().and_then(Path::parent) {
        let mut dirs = vec![dir.to_path_buf()];
        dirs.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
        if let Ok(p) = std::env::join_paths(dirs) {
            c.env("PATH", p);
        }
    }
    for (k, v) in &tool.env {
        c.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Its own process group, so Ctrl-Break reaches the tool and not us. With a console of our own
        // (the CLI, even one with no window, as under CI, a scheduler or an agent) the tool shares it,
        // so Ctrl-Break sent to its group reaches it; with none (the app) it gets its own, windowless.
        // A console's window is no test: a windowless console has none, and the tool then got a console
        // of its own that our Ctrl-Break never reached.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // SAFETY: GetConsoleCP takes no arguments and only reads process state (0: no console).
        let has_console = unsafe { windows_sys::Win32::System::Console::GetConsoleCP() } != 0;
        c.creation_flags(CREATE_NEW_PROCESS_GROUP | if has_console { 0 } else { CREATE_NO_WINDOW });
    }
    Ok(c)
}

/// Ask the process to stop the way the contract says: SIGTERM, or Ctrl-Break on Windows.
fn ask_to_stop(child: &Child) {
    #[cfg(unix)]
    // SAFETY: kill() with our own child's pid (it hasn't been waited on, so the pid isn't reused).
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    #[cfg(windows)]
    // SAFETY: console calls with our own child's pid; FreeConsole/AttachConsole change only which console we're attached to.
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent};
        let pid = child.id();
        // Sharing our console (the CLI): send it straight to the tool's process group.
        if GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) == 0 {
            // No console of our own (the app): borrow the tool's for a moment.
            FreeConsole();
            if AttachConsole(pid) != 0 {
                GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid);
                FreeConsole();
            }
        }
    }
}

/// Run `tool args…`, calling `on_event` for each JSON line as it arrives.
pub fn run_raw(tool: &Tool, args: &[String], on_event: &mut dyn FnMut(&Event), cancel: &Cancel, limits: Limits) -> Result<Report> {
    let mut child = command(tool, args)?.spawn().with_context(|| format!("starting {}", tool.display()))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;
    let (tx, rx) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let tail = Arc::new(Mutex::new(String::new()));
    let t2 = tail.clone();
    let err_reader = std::thread::spawn(move || {
        let mut r = BufReader::new(stderr);
        let mut buf = [0u8; 4096];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Ok(mut t) = t2.lock() {
                t.push_str(&String::from_utf8_lossy(&buf[..n]));
                if t.len() > 16 << 10 {
                    let cut = t.len() - (8 << 10);
                    let cut = (cut..t.len()).find(|i| t.is_char_boundary(*i)).unwrap_or(t.len());
                    t.drain(..cut);
                }
            }
        }
    });

    let mut rep = Report::default();
    let mut last = Instant::now();
    let mut stop_asked: Option<Instant> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                last = Instant::now();
                let l = line.trim();
                if l.is_empty() {
                    continue;
                }
                match serde_json::from_str::<Event>(l) {
                    Ok(Event::Other) => {}
                    Ok(e) => {
                        on_event(&e);
                        rep.events.push(e);
                    }
                    Err(_) => {
                        tracing::warn!("{}: not a JSON event on stdout: {l}", tool.id);
                        rep.stray.push(l.to_string());
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if stop_asked.is_none() {
            if cancel.is_cancelled() {
                rep.cancelled = true;
                stop_asked = Some(Instant::now());
                ask_to_stop(&child);
            } else if last.elapsed() > limits.idle {
                rep.timed_out = true;
                stop_asked = Some(Instant::now());
                ask_to_stop(&child);
            }
        } else if stop_asked.is_some_and(|t| t.elapsed() > limits.grace) && !rep.killed {
            rep.killed = true;
            let _ = child.kill();
        }
    }
    let status = child.wait()?;
    let _ = reader.join();
    let _ = err_reader.join();
    rep.code = status.code();
    rep.stderr = tail.lock().map(|t| t.clone()).unwrap_or_default();
    Ok(rep)
}

/// `<tool> describe --json`: the parsed description and the raw JSON (for the schema check).
pub fn describe(tool: &Tool) -> Result<(Describe, Value)> {
    let mut c = command(tool, &["describe".into(), "--json".into()])?;
    let mut child = c.spawn().with_context(|| format!("starting {}", tool.display()))?;
    // Read both pipes while waiting, so a large answer can't block the tool.
    let mut so = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut se = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;
    let out_t = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = so.read_to_end(&mut b);
        b
    });
    let err_t = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{} describe didn't answer within 30 s", tool.id);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    if !status.success() {
        bail!("{} describe failed ({status}): {}", tool.id, last_line(&String::from_utf8_lossy(&stderr)));
    }
    let raw: Value = serde_json::from_slice(&stdout).with_context(|| format!("{} describe didn't print JSON", tool.id))?;
    let d: Describe = serde_json::from_value(raw.clone()).with_context(|| format!("{} describe isn't a contract description", tool.id))?;
    Ok((d, raw))
}

/// Where a run writes and what it does.
#[derive(Debug, Clone, Default)]
pub struct RunArgs {
    pub inputs: Vec<PathBuf>,
    pub params: serde_json::Map<String, Value>,
    pub preview: bool,
    pub out: Option<PathBuf>,
}

/// `<tool> run --json --params <file> [--preview] [--out DIR] INPUT…`.
pub fn run(tool: &Tool, a: &RunArgs, on_event: &mut dyn FnMut(&Event), cancel: &Cancel, limits: Limits) -> Result<Report> {
    let params = ParamsFile::new(&a.params)?;
    let mut args: Vec<String> = vec!["run".into(), "--json".into(), "--params".into(), params.path.display().to_string()];
    if a.preview {
        args.push("--preview".into());
    }
    if let Some(o) = &a.out {
        args.push("--out".into());
        args.push(o.display().to_string());
    }
    args.extend(a.inputs.iter().map(|p| p.display().to_string()));
    run_raw(tool, &args, on_event, cancel, limits)
}

/// `<tool> prepare --json` (downloads models ahead of the first run).
pub fn prepare(tool: &Tool, on_event: &mut dyn FnMut(&Event), cancel: &Cancel) -> Result<Report> {
    run_raw(tool, &["prepare".into(), "--json".into()], on_event, cancel, Limits::default())
}

/// The params as a temporary JSON file, removed when dropped.
struct ParamsFile {
    path: PathBuf,
}

impl ParamsFile {
    fn new(params: &serde_json::Map<String, Value>) -> Result<ParamsFile> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join("shotseer-tools");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("params-{}-{}.json", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&path, serde_json::to_vec(params)?)?;
        Ok(ParamsFile { path })
    }
}

impl Drop for ParamsFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Is `p` one of `inputs` (same file)? Outputs must never be.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
