//! Downloadable components, installed on the fly at their latest versions (like SVP's installer):
//!
//! * **ffmpeg** — video previews. Skipped when an up-to-date ffmpeg is already on PATH.
//! * **AI runtime** — ONNX Runtime. On a PC with an NVIDIA GPU: the CUDA build plus NVIDIA's
//!   CUDA / cuDNN / cuBLAS runtime (the exact packages ONNX Runtime asks for, from PyPI);
//!   otherwise the DirectML build (any DirectX 12 GPU). Core ML on macOS, CPU elsewhere.
//! * **AI model** — SigLIP 2 (onnx-community export on Hugging Face), fp16 for GPUs.
//! * **Face models** — YuNet (OpenCV Zoo, MIT) and MediaPipe Face Mesh V2 + blendshapes
//!   (Apache-2.0, ONNX conversions) for culling's eye and face checks. macOS uses Apple Vision,
//!   built in (shown as "built in").
//! * **cloudflared** — Cloudflare's tunnel connector (Apache-2.0), for the phone library away from
//!   this network (ADR 0025 addendum); listed only once a tunnel mode is chosen.
//!
//! Everything lands in `<data>/siftshot/components/<id>/` with a `component.json` saying which
//! version is there. [`check`] asks the internet what's newest; [`install`] fetches what's missing
//! or out of date. Nothing here runs unless the user asks (setup screen or Settings → Components).

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const FFMPEG: &str = "ffmpeg";
pub const RUNTIME: &str = "ai-runtime";
pub const MODEL: &str = "ai-model";
/// Face detection and landmark models for culling (Windows, Linux; macOS uses Apple's Vision).
pub const FACES: &str = "face-models";
/// People (ADR 0018): SFace, OpenCV Zoo's face recognition model (Apache-2.0).
pub const PEOPLE_SFACE: &str = "people-sface";
/// People: InsightFace's ArcFace recognition model (non-commercial research licence), downloaded
/// only for people who said they don't use siftshot commercially and accepted its terms.
pub const PEOPLE_ARCFACE: &str = "people-arcface";
/// uv (astral-sh/uv): one static program that brings its own Python, so Python tools such as
/// clean-backdrop install without the user setting up Python (ADR 0021, `crate::tools::install`).
pub const UV: &str = "uv";
/// cloudflared (cloudflare/cloudflared, Apache-2.0): the connector of the phone library's Cloudflare
/// Tunnel (ADR 0025 addendum), run by `mobile::tunnel` while a tunnel mode is on.
pub const CLOUDFLARED: &str = "cloudflared";
/// Every component, in the order the list shows them (recovery, removal and the CLI go through this).
pub const ALL: [&str; 10] = [
    FFMPEG,
    RUNTIME,
    MODEL,
    FACES,
    crate::lens::lensfun::COMPONENT,
    UV,
    PEOPLE_SFACE,
    PEOPLE_ARCFACE,
    crate::places::COMPONENT,
    CLOUDFLARED,
];
const HF_REPO: &str = "onnx-community/siglip2-base-patch16-512-ONNX";
const UA: &str = concat!("siftshot/", env!("CARGO_PKG_VERSION"), " (+https://github.com/siftshot)");

pub fn root() -> PathBuf {
    std::env::var_os("SIFTSHOT_COMPONENTS").map(PathBuf::from).unwrap_or_else(default_root)
}

/// The components folder without the `SIFTSHOT_COMPONENTS` override: what the uninstaller
/// removes (an override could point anywhere).
pub fn default_root() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("siftshot").join("components")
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
/// Read-only: repairs happen in [`recover_all`] and in installs, under the component's lock.
pub fn installed(id: &str) -> Option<Installed> {
    complete(&dir(id))
}

/// The `component.json` in `folder`, if every file it lists is there.
fn complete(folder: &Path) -> Option<Installed> {
    let i: Installed = serde_json::from_slice(&std::fs::read(folder.join("component.json")).ok()?).ok()?;
    i.files.iter().all(|f| folder.join(f).is_file()).then_some(i)
}

/// (installed, parked old copy, staging) folders of a component.
fn folders(id: &str) -> (PathBuf, PathBuf, PathBuf) {
    folders_in(&root(), id)
}
fn folders_in(root: &Path, id: &str) -> (PathBuf, PathBuf, PathBuf) {
    (root.join(id), root.join(format!("{id}.old")), root.join(format!("{id}.new")))
}

/// The version of a finished download of `id` that's waiting for a restart to be swapped in.
fn pending(id: &str) -> Option<String> {
    complete(&folders(id).2).map(|i| i.version)
}

/// `<id>.lock`: one installer at a time, shared by the app and the CLI. None while another
/// holds it (released when the returned file is dropped).
fn lock_in(root: &Path, id: &str) -> Result<Option<crate::util::FileLock>> {
    std::fs::create_dir_all(root)?;
    Ok(crate::util::try_lock_file(&root.join(format!("{id}.lock")))?)
}

/// Call once at startup (app and CLI), before anything loads a component: swaps in installs
/// that were waiting for a restart, undoes swaps cut off midway and clears leftovers.
/// Components being installed right now (their lock is held) are left alone.
pub fn recover_all() {
    recover_all_in(&root(), |id| lock_in(&root(), id).ok().flatten().map(|f| Box::new(f) as Box<dyn std::any::Any>));
}

/// [`recover_all`] over `root`, taking each component's lock through `lock` (None = someone holds
/// it: leave that component alone). Separate so tests use their own folder and a fake lock instead
/// of a process-wide env var and an OS lock (which a child process forked by another test thread
/// can briefly inherit).
fn recover_all_in(root: &Path, lock: impl Fn(&str) -> Option<Box<dyn std::any::Any>>) {
    if !root.is_dir() {
        return;
    }
    for id in ALL {
        if let Some(_held) = lock(id) {
            recover_in(root, id);
        }
    }
    // Stray downloads in the root (older builds downloaded there; downloads now go in `<id>.new`).
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path();
        let stray = p.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x, "part" | "whl" | "zip"));
        if stray && p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Finish or undo an interrupted install. The caller holds `<id>.lock`.
fn recover_in(root: &Path, id: &str) {
    let (target, old, stage) = folders_in(root, id);
    // Cut off mid-swap: the current copy is gone but the parked one is whole.
    if complete(&target).is_none() && complete(&old).is_some() {
        let _ = std::fs::remove_dir_all(&target);
        let _ = std::fs::rename(&old, &target);
    }
    if complete(&stage).is_some() {
        // A finished install that couldn't be swapped in last time (its files were in use).
        if let Err(e) = swap_in(root, id) {
            tracing::info!("siftshot: {id} is downloaded but can't be swapped in yet: {e}");
        }
    } else {
        let _ = std::fs::remove_dir_all(&stage);
    }
    if complete(&target).is_some() {
        let _ = std::fs::remove_dir_all(&old); // was in use when last replaced
    }
}

/// Swap `<id>.new` in for `<id>`. On failure what was installed stays installed, and so does the
/// stage. (On Windows a folder holding a loaded DLL or a running exe can't be renamed.)
fn swap_in(root: &Path, id: &str) -> std::io::Result<()> {
    let (target, old, stage) = folders_in(root, id);
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        std::fs::rename(&target, &old)?;
    }
    if let Err(e) = std::fs::rename(&stage, &target) {
        // Put the working version back rather than leave nothing.
        if old.exists() {
            let _ = std::fs::rename(&old, &target);
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// One row of the components list.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename = "ComponentStatus")]
pub struct Status {
    pub id: &'static str,
    pub title: &'static str,
    pub purpose: &'static str,
    /// What still works without it, in a sentence (the first-run offer and the row say so).
    pub without: &'static str,
    /// Another component this one can't work without (face models need the AI runtime).
    pub needs: Option<&'static str>,
    /// Part of macOS or of Siftshot itself: nothing to download, reinstall or remove.
    pub built_in: bool,
    pub installed: Option<String>,
    pub latest: Option<String>,
    /// Download size of the latest version, bytes.
    pub size: u64,
    /// "ok" (up to date) | "install" | "update" | "system" (a good copy is already on this PC) | "error"
    pub action: &'static str,
    pub note: Option<String>,
    /// Why the check failed, in words, with the raw detail (D10).
    pub problem: Option<Problem>,
    /// The folder it's installed in (Show in Finder / File Explorer), when it is.
    pub folder: Option<String>,
    #[serde(skip)]
    plan: Option<Plan>,
}

impl Status {
    fn row(id: &'static str, title: &'static str, purpose: &'static str, without: &'static str) -> Status {
        Status {
            id,
            title,
            purpose,
            without,
            needs: None,
            built_in: false,
            installed: installed(id).map(|i| i.version),
            latest: None,
            size: 0,
            action: "ok",
            note: None,
            problem: None,
            folder: installed(id).map(|_| dir(id).display().to_string()),
            plan: None,
        }
    }

    /// The newest version is `latest`, fetched by `plan`.
    fn offer(&mut self, latest: String, size: u64, plan: Plan) {
        self.action = match &self.installed {
            None => "install",
            Some(i) if *i != latest => "update",
            _ => "ok",
        };
        self.latest = Some(latest);
        self.size = size;
        self.plan = Some(plan);
    }

    /// Checking failed: an installed copy keeps working ("ok"); otherwise it can't be offered now.
    fn failed(&mut self, e: &anyhow::Error) {
        let p = Problem::of(e, true);
        self.action = if self.installed.is_some() { "ok" } else { "error" };
        self.note = Some(if self.installed.is_some() { format!("{} This version keeps working.", p.sentence) } else { p.sentence.clone() });
        self.problem = Some(p);
    }
}

const WITHOUT_FFMPEG: &str = "Without it: clips your system can play still play; others (10-bit 4:2:2, HEVC on some PCs) and clip thumbnails don't. Import, culling and Lightroom sidecars work.";
const WITHOUT_AI: &str =
    "Without it: no search by words, tags or suggestions from your taste. Import, culling, stars and Lightroom sidecars all work.";
const WITHOUT_PEOPLE: &str = "Without it: the People view can't tell who is who. Culling, search and everything else work.";
const WITHOUT_FACES: &str = "Without it: no closed-eyes or soft-face checks while culling. Everything else works.";
const WITHOUT_LENS: &str = "Without it: lenses whose photos carry their own corrections are still corrected; others aren't.";
const WITHOUT_PLACES: &str = "Without it: photos still show on the map and \"near\" searches by name don't work; no place is named or tagged. Everything else works.";
const WITHOUT_UV: &str = "Without it: tools written in Python (Clean backdrop) can't be installed. Everything else works.";
const WITHOUT_CLOUDFLARED: &str = "Without it: the phone library works only on the same network as this computer. Everything else works.";

/// A single-file download: (url, saved name, sha256).
type FileDl = (String, String, Option<String>);
/// A download checked by size only: (url, saved name, bytes).
type SizedDl = (String, String, u64);

#[derive(Debug, Clone)]
enum Plan {
    /// Download zips and keep the files whose names match, all in one component.
    Zips { zips: Vec<Zip>, keep: Vec<&'static str> },
    /// Download wheels (zips) and keep every shared library in them, flattened.
    Wheels(Vec<(String, String, Option<String>)>),
    /// Download single files: (url, saved name, sha256).
    Files(Vec<FileDl>),
    /// GeoNames' dump (no published checksum): each file checked against the size its server gives,
    /// then built into the place-name index, which checks every row (ADR 0022).
    GeoNames(Vec<SizedDl>),
    /// Stream one remote safetensors file (checked against its sha256 as it arrives) and keep the
    /// tensors of each part in their own file, optionally as f16; then fetch `extra` files.
    Split { url: String, sha256: String, parts: Vec<Part>, extra: Vec<FileDl> },
}

/// Tensors named `prefix…` saved as `file` (in half precision when `f16`).
#[derive(Debug, Clone)]
struct Part {
    prefix: String,
    file: String,
    f16: bool,
}

#[derive(Debug, Clone)]
struct Zip {
    url: String,
    /// The published sha256: of the zip, or of the one program in it (osxexperts doesn't say which).
    sha256: Option<String>,
    /// Expected size in bytes (checked when there's no checksum).
    size: Option<u64>,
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

/// A program on PATH (and, on macOS, in the Homebrew and MacPorts folders).
pub fn which(exe: &str) -> Option<PathBuf> {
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

/// The text encoder's tokenizer (in the AI model component, every platform).
pub const TOKENIZER_FILE: &str = "tokenizer.json";
/// macOS: the text half of Google's weights, for MLX.
pub const MAC_TEXT_FILE: &str = "siglip2-text.safetensors";

fn is_text_part(f: &str) -> bool {
    f == TOKENIZER_FILE || f == MAC_TEXT_FILE || f.starts_with("text_model")
}

/// The image model file from the component, if installed.
pub fn model_file() -> Option<PathBuf> {
    let i = installed(MODEL)?;
    i.files.iter().find(|f| !is_text_part(f)).map(|f| dir(MODEL).join(f)).filter(|p| p.is_file())
}

/// The ONNX text model from the component, if installed.
pub fn text_model_file() -> Option<PathBuf> {
    let i = installed(MODEL)?;
    i.files.iter().find(|f| f.starts_with("text_model") && f.ends_with(".onnx")).map(|f| dir(MODEL).join(f)).filter(|p| p.is_file())
}

/// One named file of the AI model component, if installed.
pub fn model_part(name: &str) -> Option<PathBuf> {
    let i = installed(MODEL)?;
    i.files.iter().any(|f| f == name).then(|| dir(MODEL).join(name)).filter(|p| p.is_file())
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

/// Size of a remote file from a HEAD request's Content-Length.
fn remote_size(url: &str) -> Result<u64> {
    let r = agent().head(url).call().with_context(|| format!("HEAD {url}"))?;
    r.headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| anyhow!("{url}: no Content-Length"))
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(p: &Path) -> Result<String> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(p)?, &mut h)?;
    Ok(hex(&h.finalize()))
}

/// Download to `dest` (via a .part file next to it), reporting bytes as they arrive; with
/// `sha256` the content must match it, with `size` its length. Nothing is left behind on
/// failure. Returns the content's sha256. Stops on Cancel or when no byte arrives for `ctl.stall`.
fn download(url: &str, dest: &Path, sha256: Option<&str>, size: Option<u64>, ctl: &Ctl, progress: &mut dyn FnMut(u64)) -> Result<String> {
    let tmp = dest.with_extension("part");
    let r = (|| -> Result<String> {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        let mut body = ctl.get(url)?;
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        let mut buf = vec![0u8; 1 << 20];
        let mut got = 0u64;
        loop {
            let n = body.read(&mut buf)?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n])?;
            h.update(&buf[..n]);
            got += n as u64;
            progress(n as u64);
        }
        f.flush()?;
        drop(f);
        let digest = hex(&h.finalize());
        if let Some(want) = sha256.filter(|w| !w.is_empty())
            && !digest.eq_ignore_ascii_case(want)
        {
            bail!("{url} didn't match its published checksum (damaged or tampered download)");
        }
        if let Some(want) = size.filter(|&n| n > 0)
            && got != want
        {
            bail!("{url}: got {got} bytes, expected {want} (download cut short?)");
        }
        std::fs::rename(&tmp, dest)?;
        Ok(digest)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

// ---------- stopping a download: Cancel, and a connection that stalls (J12-01) ----------

/// How long a download may go without a single byte before it's given up (the connection dropped
/// midway, a captive portal holding it open). `SIFTSHOT_TEST_STALL_SECS` shortens it for the UI test.
pub fn stall_timeout() -> std::time::Duration {
    let secs = std::env::var("SIFTSHOT_TEST_STALL_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    std::time::Duration::from_secs(secs)
}

/// Why a download stopped before the end, when it wasn't the network or the disk saying so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The user pressed Cancel.
    Cancelled,
    /// No data arrived for the stall timeout.
    Stalled,
}

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Stopped::Cancelled => "cancelled",
            Stopped::Stalled => "no data arrived for a while (the connection stalled)",
        })
    }
}
impl std::error::Error for Stopped {}

/// What an install may be stopped by, and where it goes.
#[derive(Clone)]
pub struct Ctl {
    /// Set by Cancel: the download in progress stops within a fraction of a second.
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// No byte for this long: the download fails as stalled.
    pub stall: std::time::Duration,
    /// The components folder ([`root`] unless a test gives its own).
    pub root: PathBuf,
    /// Free space to assume on `root`'s disk (tests); None: ask the disk.
    pub free: Option<u64>,
}

impl Default for Ctl {
    fn default() -> Self {
        Ctl { cancel: Default::default(), stall: stall_timeout(), root: root(), free: None }
    }
}

impl Ctl {
    fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// GET `url` and read its body through [`Watched`] (Cancel and the stall timeout apply).
    fn get(&self, url: &str) -> Result<Watched> {
        if self.cancelled() {
            return Err(Stopped::Cancelled.into());
        }
        let r = agent().get(url).call().with_context(|| format!("GET {url}"))?;
        Ok(Watched::new(r.into_body().into_with_config().limit(u64::MAX).reader(), self))
    }
}

/// A response body read on its own thread, so a read that never returns (a dead connection with no
/// timeout of its own) can't hold the install: [`Read`] here waits in short steps, checking Cancel and
/// the stall timeout. A stopped download's reader thread is left to end with its connection.
pub struct Watched {
    rx: std::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    at: usize,
    done: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stall: std::time::Duration,
}

impl Watched {
    pub fn new(mut body: impl Read + Send + 'static, ctl: &Ctl) -> Watched {
        let (tx, rx) = std::sync::mpsc::sync_channel::<std::io::Result<Vec<u8>>>(8);
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 256 << 10];
            loop {
                let r = body.read(&mut buf).map(|n| buf[..n].to_vec());
                let end = !matches!(&r, Ok(b) if !b.is_empty());
                if tx.send(r).is_err() || end {
                    return; // stopped by the reader, or the body ended
                }
            }
        });
        Watched { rx, pending: vec![], at: 0, done: false, cancel: ctl.cancel.clone(), stall: ctl.stall }
    }
}

impl Read for Watched {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        use std::sync::mpsc::RecvTimeoutError;
        let since = std::time::Instant::now();
        while self.at >= self.pending.len() && !self.done {
            if self.cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(std::io::Error::other(Stopped::Cancelled));
            }
            match self.rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(Ok(b)) if b.is_empty() => self.done = true,
                Ok(Ok(b)) => (self.pending, self.at) = (b, 0),
                Ok(Err(e)) => return Err(e),
                Err(RecvTimeoutError::Disconnected) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Err(RecvTimeoutError::Timeout) if since.elapsed() >= self.stall => return Err(std::io::Error::other(Stopped::Stalled)),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        if self.cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other(Stopped::Cancelled));
        }
        let n = out.len().min(self.pending.len() - self.at);
        out[..n].copy_from_slice(&self.pending[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

// ---------- what went wrong, in words (D10: a sentence, what to do, then the detail) ----------

/// A failed check or install as the user reads it.
#[derive(Debug, Clone, Serialize, specta::Type, PartialEq, Eq)]
pub struct Problem {
    /// "offline" | "stalled" | "cancelled" | "space" | "denied" | "damaged" | "other"
    pub kind: &'static str,
    /// What happened, in a plain sentence.
    pub sentence: String,
    /// What to do about it.
    pub todo: String,
    /// The raw error chain (behind "Details").
    pub detail: String,
}

impl Problem {
    /// Classify an error from checking (`checking`) or installing a component.
    pub fn of(e: &anyhow::Error, checking: bool) -> Problem {
        let detail = format!("{e:#}");
        let kind = kind_of(e);
        let (sentence, todo) = match kind {
            "offline" if checking => ("Couldn't reach the download site.", "Check your internet connection, then Try again."),
            "offline" => {
                ("The download couldn't reach its site.", "Check your internet connection, then Try again. What was installed still works.")
            }
            "stalled" => (
                "The download stopped: no data arrived for a while.",
                "Check your connection, then Try again. What was installed still works.",
            ),
            "cancelled" => ("Cancelled.", "Nothing was changed. Install it whenever you like."),
            "space" => ("The disk is full.", "Free some space, then Try again. What was installed still works."),
            "denied" => (
                "Siftshot wasn't allowed to write its downloads (security software may have blocked a file).",
                "Allow Siftshot in your security software, or Try again. What was installed still works.",
            ),
            "damaged" => ("The download arrived damaged.", "Try again. What was installed still works."),
            _ if checking => ("Couldn't check for the latest version.", "Try again later."),
            _ => ("The install didn't finish.", "Try again. What was installed still works."),
        };
        Problem { kind, sentence: sentence.into(), todo: todo.into(), detail }
    }
}

fn kind_of(e: &anyhow::Error) -> &'static str {
    use std::io::ErrorKind as K;
    for c in e.chain() {
        if let Some(s) = c.downcast_ref::<Stopped>() {
            return if *s == Stopped::Cancelled { "cancelled" } else { "stalled" };
        }
        if let Some(u) = c.downcast_ref::<ureq::Error>() {
            match u {
                ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) => return "offline",
                ureq::Error::Io(io) => return io_kind(io).unwrap_or("offline"),
                _ => {}
            }
        }
        if let Some(io) = c.downcast_ref::<std::io::Error>() {
            if let Some(s) = io.get_ref().and_then(|i| i.downcast_ref::<Stopped>()) {
                return if *s == Stopped::Cancelled { "cancelled" } else { "stalled" };
            }
            if let Some(k) = io_kind(io) {
                return k;
            }
            if matches!(io.kind(), K::UnexpectedEof) {
                return "offline";
            }
        }
    }
    let s = format!("{e:#}").to_ascii_lowercase();
    MESSAGE_CLASSES.iter().find(|(_, words)| words.iter().any(|w| s.contains(w))).map_or("other", |(class, _)| class)
}

/// A failure's class by the words of its message, when no error kind said: first row that matches.
const MESSAGE_CLASSES: &[(&str, &[&str])] =
    &[("damaged", &["checksum", "cut short"]), ("offline", &["dns", "lookup", "connection", "network", "timed out", "unreachable"])];

fn io_kind(io: &std::io::Error) -> Option<&'static str> {
    use std::io::ErrorKind as K;
    match io.kind() {
        K::StorageFull | K::QuotaExceeded => Some("space"),
        K::PermissionDenied | K::ReadOnlyFilesystem => Some("denied"),
        K::ConnectionRefused
        | K::ConnectionReset
        | K::ConnectionAborted
        | K::NotConnected
        | K::TimedOut
        | K::HostUnreachable
        | K::NetworkUnreachable
        | K::NetworkDown
        | K::AddrNotAvailable => Some("offline"),
        _ => None,
    }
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

/// Compare release numbers with the shorter one padded with zeros (2.0 == 2.0.0).
fn vcmp(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    (0..a.len().max(b.len()))
        .map(|i| a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0)))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// PEP 440 specifiers, release numbers only: `~=13.0` → [13.0, 14); `~=9.10.2` → [9.10.2, 9.11);
/// `==12.8.*` any 12.8.x; `!=`, `<`, `<=`, `>`, `>=`; `===` exact text. Comma = and.
fn satisfies(v: &str, spec: &str) -> bool {
    use std::cmp::Ordering::*;
    let vs = v.trim();
    let v = vparse(vs);
    let prefix = |p: &str| {
        let p = vparse(p);
        (0..p.len()).all(|i| v.get(i).copied().unwrap_or(0) == p[i])
    };
    spec.split(',').map(str::trim).filter(|s| !s.is_empty()).all(|s| {
        let after = |op: &str| s.strip_prefix(op).map(str::trim);
        if let Some(x) = after("===") {
            return vs == x;
        }
        if let Some(x) = after("~=") {
            let x = vparse(x);
            let mut hi = x[..x.len().saturating_sub(1).max(1)].to_vec();
            if let Some(l) = hi.last_mut() {
                *l += 1;
            }
            return vcmp(&v, &x) != Less && vcmp(&v, &hi) == Less;
        }
        // == and != (with `.*`: any release under that prefix, ==12.8.* any 12.8.x).
        for (op, negate) in [("==", false), ("!=", true)] {
            if let Some(x) = after(op) {
                let hit = x.strip_suffix(".*").map_or_else(|| vcmp(&v, &vparse(x)) == Equal, prefix);
                return hit != negate;
            }
        }
        ORDERED.iter().find_map(|(op, ok)| after(op).map(|x| ok.contains(&vcmp(&v, &vparse(x))))).unwrap_or(true)
    })
}

/// The ordered comparisons and the orderings that satisfy each (two-character operators first, so
/// `<=` isn't read as `<`).
const ORDERED: &[(&str, &[std::cmp::Ordering])] = &[
    (">=", &[std::cmp::Ordering::Greater, std::cmp::Ordering::Equal]),
    ("<=", &[std::cmp::Ordering::Less, std::cmp::Ordering::Equal]),
    ("<", &[std::cmp::Ordering::Less]),
    (">", &[std::cmp::Ordering::Greater]),
];

// ---------- requirements and environment markers (PEP 508) ----------

/// One `Requires-Dist` line: `nvidia-cudnn-cu13[x]~=9.0; extra == "cudnn"`.
#[derive(Debug, Clone, PartialEq)]
struct Req {
    /// Normalised: lower case, `_` and `.` as `-`.
    name: String,
    extras: Vec<String>,
    spec: String,
    marker: String,
}

fn normalize(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace(['_', '.'], "-")
}

fn parse_req(line: &str) -> Option<Req> {
    let (body, marker) = line.split_once(';').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((line.trim(), ""));
    let name: String = body.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
    if name.is_empty() {
        return None;
    }
    let mut rest = body[name.len()..].trim();
    let mut extras = Vec::new();
    if let Some(r) = rest.strip_prefix('[') {
        let (inside, after) = r.split_once(']')?;
        extras = inside.split(',').map(normalize).filter(|x| !x.is_empty()).collect();
        rest = after.trim();
    }
    if rest.starts_with('@') {
        return None; // a direct URL reference, not something PyPI resolves
    }
    let spec = rest.trim_start_matches('(').trim_end_matches(')').trim().to_string();
    Some(Req { name: normalize(&name), extras, spec, marker: marker.to_string() })
}

/// The environment markers are evaluated against: the platform siftshot runs on, as a
/// CPython 3.13 there would report it (the wheels' DLLs don't care which Python).
#[derive(Debug, Clone, Copy)]
struct MarkerEnv {
    platform_system: &'static str,
    sys_platform: &'static str,
    platform_machine: &'static str,
    os_name: &'static str,
}

impl MarkerEnv {
    const WINDOWS: Self = Self { platform_system: "Windows", sys_platform: "win32", platform_machine: "AMD64", os_name: "nt" };
    const MAC: Self = Self { platform_system: "Darwin", sys_platform: "darwin", platform_machine: "arm64", os_name: "posix" };
    const LINUX: Self = Self { platform_system: "Linux", sys_platform: "linux", platform_machine: "x86_64", os_name: "posix" };

    fn host() -> Self {
        if cfg!(windows) {
            Self::WINDOWS
        } else if cfg!(target_os = "macos") {
            Self::MAC
        } else {
            Self::LINUX
        }
    }

    fn var(&self, name: &str, extra: &str) -> Option<String> {
        Some(
            match name {
                "extra" => extra,
                "platform_system" => self.platform_system,
                "sys_platform" => self.sys_platform,
                "platform_machine" => self.platform_machine,
                "os_name" => self.os_name,
                "python_version" => "3.13",
                "python_full_version" => "3.13.0",
                "implementation_name" => "cpython",
                "platform_python_implementation" => "CPython",
                "implementation_version" => "3.13.0",
                _ => return None,
            }
            .to_string(),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Open,
    Close,
    Str(String),
    Word(String),
    Op(&'static str),
}

fn marker_tokens(s: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let rest: String = c[i..c.len().min(i + 3)].iter().collect();
        match c[i] {
            w if w.is_whitespace() => i += 1,
            '(' => {
                out.push(Tok::Open);
                i += 1
            }
            ')' => {
                out.push(Tok::Close);
                i += 1
            }
            q @ ('"' | '\'') => {
                let end = c[i + 1..].iter().position(|&x| x == q)? + i + 1;
                out.push(Tok::Str(c[i + 1..end].iter().collect()));
                i = end + 1;
            }
            w if w.is_ascii_alphanumeric() || w == '_' => {
                let n = c[i..].iter().take_while(|x| x.is_ascii_alphanumeric() || matches!(x, '_' | '.')).count();
                out.push(Tok::Word(c[i..i + n].iter().collect()));
                i += n;
            }
            _ => {
                let op = ["===", "==", "!=", "<=", ">=", "~=", "<", ">"].into_iter().find(|o| rest.starts_with(o))?;
                out.push(Tok::Op(op));
                i += op.len();
            }
        }
    }
    Some(out)
}

/// Recursive descent over `or` / `and` / parentheses / comparisons.
struct MarkerParser<'a> {
    t: &'a [Tok],
    i: usize,
    env: &'a MarkerEnv,
    extra: &'a str,
}

impl MarkerParser<'_> {
    fn word(&self, w: &str) -> bool {
        matches!(self.t.get(self.i), Some(Tok::Word(x)) if x == w)
    }
    fn or(&mut self) -> Option<bool> {
        let mut v = self.and()?;
        while self.word("or") {
            self.i += 1;
            v |= self.and()?;
        }
        Some(v)
    }
    fn and(&mut self) -> Option<bool> {
        let mut v = self.atom()?;
        while self.word("and") {
            self.i += 1;
            v &= self.atom()?;
        }
        Some(v)
    }
    fn value(&mut self) -> Option<(String, bool)> {
        let r = match self.t.get(self.i)? {
            Tok::Str(s) => (s.clone(), false),
            Tok::Word(w) => (self.env.var(w, self.extra)?, w.contains("version")),
            _ => return None,
        };
        self.i += 1;
        Some(r)
    }
    fn atom(&mut self) -> Option<bool> {
        if self.t.get(self.i) == Some(&Tok::Open) {
            self.i += 1;
            let v = self.or()?;
            (self.t.get(self.i) == Some(&Tok::Close)).then_some(())?;
            self.i += 1;
            return Some(v);
        }
        let is_extra = self.word("extra");
        let (l, lver) = self.value()?;
        let op: &str = match self.t.get(self.i)? {
            Tok::Op(o) => o,
            Tok::Word(w) if w == "in" => "in",
            Tok::Word(w) if w == "not" && matches!(self.t.get(self.i + 1), Some(Tok::Word(x)) if x == "in") => {
                self.i += 1;
                "not in"
            }
            _ => return None,
        };
        self.i += 1;
        let is_extra = is_extra || self.word("extra");
        let (r, rver) = self.value()?;
        Some(match op {
            "in" => r.contains(&l),
            "not in" => !r.contains(&l),
            _ if is_extra => {
                let eq = normalize(&l) == normalize(&r);
                if op == "!=" { !eq } else { eq }
            }
            // Versions (python_version …) compare as versions; everything else as text.
            _ if (lver || rver) && op != "===" => {
                if lver {
                    satisfies(&l, &format!("{op}{r}"))
                } else {
                    satisfies(&r, &format!("{}{l}", flip(op)))
                }
            }
            "==" | "===" => l == r,
            "!=" => l != r,
            "<" => l < r,
            "<=" => l <= r,
            ">" => l > r,
            ">=" => l >= r,
            _ => return None,
        })
    }
}

/// `a op b` as `b flip(op) a`.
fn flip(op: &str) -> &str {
    match op {
        "<" => ">",
        ">" => "<",
        "<=" => ">=",
        ">=" => "<=",
        o => o,
    }
}

/// Does `marker` hold here, for a package installed with `extras`? An unreadable marker counts
/// as not met. Empty = always.
fn marker_holds(marker: &str, env: &MarkerEnv, extras: &[String]) -> bool {
    if marker.trim().is_empty() {
        return true;
    }
    let Some(t) = marker_tokens(marker) else { return false };
    let eval = |extra: &str| {
        let mut p = MarkerParser { t: &t, i: 0, env, extra };
        p.or().filter(|_| p.i == t.len()).unwrap_or(false)
    };
    eval("") || extras.iter().any(|x| eval(x))
}

/// Fetches a JSON document by URL (the network; canned documents in tests).
type Fetch<'a> = &'a mut dyn FnMut(&str) -> Result<Value>;

/// Newest release of a PyPI package (matching `spec`) that has a wheel for this platform.
fn pypi_latest(name: &str, spec: &str, fetch: Fetch) -> Result<(Wheel, Value)> {
    let j = fetch(&format!("https://pypi.org/pypi/{name}/json"))?;
    let rel = j["releases"].as_object().ok_or_else(|| anyhow!("{name}: no releases"))?;
    let mut versions: Vec<&String> =
        rel.keys().filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.') && satisfies(v, spec)).collect();
    versions.sort_by(|a, b| vcmp(&vparse(a), &vparse(b)));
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
            let meta = fetch(&format!("https://pypi.org/pypi/{name}/{v}/json"))?;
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
    bail!("{name}: no {} wheel for {}", plat_wheel_tag(), if spec.is_empty() { "any version" } else { spec })
}

/// ONNX Runtime and, for the CUDA build, every NVIDIA package it (transitively) asks for.
/// Returns the wheels and notes about constraints that couldn't all be met.
fn resolve_runtime(nvidia: bool) -> Result<(Vec<Wheel>, Vec<String>)> {
    let top = if cfg!(target_os = "macos") || cfg!(not(any(windows, target_os = "linux"))) {
        "onnxruntime"
    } else if nvidia {
        "onnxruntime-gpu"
    } else if cfg!(windows) {
        "onnxruntime-directml"
    } else {
        "onnxruntime"
    };
    resolve(top, &["cuda", "cudnn"], &MarkerEnv::host(), &mut |u| get_json(u))
}

/// Breadth-first: collect every specifier each package is asked for, then resolve each package
/// once against all of them. Repeats until nothing changes (a deeper requirement can tighten a
/// package picked earlier). When no release satisfies every specifier, the nearest parent's
/// (the shallowest, e.g. ONNX Runtime's own `~=13.0`) wins and a note says so.
fn resolve(top: &str, top_extras: &[&str], env: &MarkerEnv, fetch: Fetch) -> Result<(Vec<Wheel>, Vec<String>)> {
    use std::collections::{HashMap, VecDeque};
    let mut cache: HashMap<String, Value> = HashMap::new();
    let mut get = |u: &str| -> Result<Value> {
        if let Some(v) = cache.get(u) {
            return Ok(v.clone());
        }
        let v = fetch(u)?;
        cache.insert(u.to_string(), v.clone());
        Ok(v)
    };
    // name → (wheel, metadata, the combined specifier it was picked for, a note if it couldn't be met)
    type Pick = (Wheel, Value, String, Option<String>);
    let mut picked: HashMap<String, Pick> = HashMap::new();
    let key = |l: &[(String, String)]| l.iter().map(|(s, _)| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    // What the previous pass found each package asked for, in full (a package is visited before
    // deeper requirements on it are seen, so each pass picks with the previous pass's lists).
    let mut last_specs: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut last_extras: HashMap<String, Vec<String>> = HashMap::new();
    for _ in 0..8 {
        let mut changed = false;
        // name → [(specifier, parent)] in breadth-first order; name → extras asked for.
        let mut specs: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut extras: HashMap<String, Vec<String>> = HashMap::new();
        extras.insert(top.into(), top_extras.iter().map(|x| x.to_string()).collect());
        let mut order: Vec<String> = Vec::new();
        let mut queue: VecDeque<String> = VecDeque::from([top.to_string()]);
        while let Some(name) = queue.pop_front() {
            if order.contains(&name) {
                continue;
            }
            order.push(name.clone());
            let asked = last_specs.get(&name).or(specs.get(&name)).cloned().unwrap_or_default();
            let want = key(&asked);
            if picked.get(&name).is_none_or(|p| p.2 != want) {
                changed = true;
                let mut note = None;
                let pick = match pypi_latest(&name, &want, &mut get) {
                    Ok(p) => p,
                    Err(e) => {
                        // Nothing satisfies them all: take the nearest parent's constraint.
                        let Some((s, parent)) = asked.iter().find(|(s, _)| !s.is_empty()).filter(|(s, _)| *s != want) else {
                            return Err(e);
                        };
                        let p = pypi_latest(&name, s, &mut get)?;
                        note = Some(format!("{name}: no release satisfies all of {want}; using {} for {parent}'s {s}", p.0.version));
                        p
                    }
                };
                picked.insert(name.clone(), (pick.0, pick.1, want, note));
            }
            let x = last_extras.get(&name).or(extras.get(&name)).cloned().unwrap_or_default();
            let meta = &picked[&name].1;
            for req in meta["info"]["requires_dist"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(parse_req) {
                // Only NVIDIA's runtime libraries; Python packages (numpy, protobuf…) aren't needed outside Python.
                if !req.name.starts_with("nvidia-") || !marker_holds(&req.marker, env, &x) {
                    continue;
                }
                let list = specs.entry(req.name.clone()).or_default();
                if !list.iter().any(|(s, p)| *s == req.spec && *p == name) {
                    list.push((req.spec.clone(), name.clone()));
                }
                let ex = extras.entry(req.name.clone()).or_default();
                for e in req.extras {
                    if !ex.contains(&e) {
                        ex.push(e);
                    }
                }
                queue.push_back(req.name);
            }
        }
        // Settled when every package was picked for everything asked of it in this pass.
        changed |= order.iter().any(|n| {
            picked[n].2 != key(specs.get(n).map(Vec::as_slice).unwrap_or_default())
                || extras.get(n).is_some_and(|e| last_extras.get(n).is_none_or(|l| e.iter().any(|x| !l.contains(x))))
        });
        last_specs = specs;
        last_extras = extras;
        if !changed {
            let notes = order.iter().filter_map(|n| picked[n].3.clone()).collect();
            return Ok((order.iter().map(|n| picked[n].0.clone()).collect(), notes));
        }
    }
    bail!("{top}: its dependencies' version constraints didn't settle")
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
    let mut rows = check_rows();
    // The test feed is the whole list: a test never asks the real download sites.
    if test_feed().is_none() {
        let settings = crate::config::Settings::load();
        rows.extend(people_rows(&settings.people));
        if settings.mobile.reach.tunnel() || installed(CLOUDFLARED).is_some() {
            rows.push(cloudflared_row());
        }
    }
    for s in &mut rows {
        if pending(s.id).is_some_and(|v| s.latest.as_ref() == Some(&v)) {
            s.note = Some("Downloaded: restart Siftshot to finish installing".into());
        }
    }
    rows
}

fn check_rows() -> Vec<Status> {
    if let Some(feed) = test_feed() {
        return feed_rows(&feed);
    }
    // Each source is asked at once (a captive portal or a slow site holds only its own row).
    std::thread::scope(|sc| {
        let rows: Vec<std::thread::ScopedJoinHandle<Vec<Status>>> = if cfg!(target_os = "macos") {
            vec![sc.spawn(|| vec![ffmpeg_row()]), sc.spawn(|| vec![mlx_row(), mac_model()]), sc.spawn(|| vec![mac_faces()])]
        } else {
            let nvidia = has_nvidia();
            vec![
                sc.spawn(|| vec![ffmpeg_row()]),
                sc.spawn(move || vec![runtime_row(nvidia)]),
                sc.spawn(move || vec![model_row(nvidia)]),
                sc.spawn(|| vec![face_models()]),
            ]
        };
        let uv = sc.spawn(uv_row);
        let places = sc.spawn(place_names);
        let mut out: Vec<Status> = rows.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect();
        out.push(lens_profiles());
        if let Ok(u) = uv.join() {
            out.push(u);
        }
        if let Ok(p) = places.join() {
            out.push(p);
        }
        out
    })
}

fn ffmpeg_row() -> Status {
    let mut s = Status::row(FFMPEG, "ffmpeg", "Video previews in the true colours of your footage", WITHOUT_FFMPEG);
    let here = if cfg!(target_os = "macos") { "this Mac" } else { "this PC" };
    let latest = if cfg!(windows) {
        ffmpeg_latest().map(|(ver, _date, url, size, sha256)| {
            // BtbN rebuilds each release branch nightly: the version is what counts, not the build date.
            let plan =
                Plan::Zips { zips: vec![Zip { url, sha256, size: Some(size) }], keep: vec!["ffmpeg.exe", "ffprobe.exe", "LICENSE.txt"] };
            (ver, size, plan)
        })
    } else if cfg!(target_os = "macos") {
        ffmpeg_latest_mac().map(|(ver, zips)| {
            let size = zips.iter().filter_map(|z| z.size).sum();
            (ver, size, Plan::Zips { zips, keep: vec!["ffmpeg", "ffprobe"] })
        })
    } else {
        if let Some(p) = which("ffmpeg") {
            s.action = "system";
            s.note = Some(format!("Using {}", p.display()));
        } else {
            s.action = "error";
            s.note = Some("Install ffmpeg with your package manager.".into());
        }
        return s;
    };
    match latest {
        Ok((ver, size, plan)) => {
            let want = vparse(&ver);
            let sys = which("ffmpeg").and_then(|p| ffmpeg_version(&p).map(|v| (p, v)));
            if s.installed.is_none()
                && let Some((p, v)) = sys.filter(|(_, v)| vcmp(&[v.0 as u64, v.1 as u64], &want[..2.min(want.len())]).is_ge())
            {
                s.action = "system";
                s.latest = Some(ver);
                s.note = Some(format!("Using ffmpeg {}.{} already on {here} ({})", v.0, v.1, p.display()));
            } else {
                s.offer(ver, size, plan);
            }
        }
        Err(e) => s.failed(&e),
    }
    s
}

/// On a Mac the model runs on MLX, which is built into Siftshot: nothing to download or remove.
fn mlx_row() -> Status {
    let mut s =
        Status::row(RUNTIME, "AI engine (MLX)", "Apple's MLX, built into Siftshot: runs the AI on the Apple silicon GPU", WITHOUT_AI);
    s.installed = Some("built in".into());
    s.built_in = true;
    s.folder = None;
    s
}

fn runtime_row(nvidia: bool) -> Status {
    let title = if nvidia {
        "AI runtime (NVIDIA CUDA)"
    } else if cfg!(windows) {
        "AI runtime (DirectML)"
    } else {
        "AI runtime"
    };
    let purpose = if nvidia {
        "ONNX Runtime with NVIDIA CUDA, cuDNN and cuBLAS: runs the AI on your GeForce/RTX card"
    } else {
        "ONNX Runtime: runs the AI on your graphics card"
    };
    let mut s = Status::row(RUNTIME, title, purpose, WITHOUT_AI);
    match resolve_runtime(nvidia) {
        Ok((wheels, notes)) => {
            if !notes.is_empty() {
                s.note = Some(notes.join("; "));
            }
            let latest = wheels.iter().map(|w| format!("{} {}", w.name, w.version)).collect::<Vec<_>>().join(", ");
            let size = wheels.iter().map(|w| w.size).sum();
            s.offer(
                latest,
                size,
                Plan::Wheels(wheels.into_iter().map(|w| (w.url, format!("{}-{}", w.name, w.version), w.sha256)).collect()),
            );
        }
        Err(e) => s.failed(&e),
    }
    s
}

/// The AI model: the image and text encoders and the tokenizer, each checked against its sha256.
fn model_row(nvidia: bool) -> Status {
    let gpu = nvidia || cfg!(windows) || cfg!(target_os = "macos");
    let file = if gpu { "vision_model_fp16.onnx" } else { "vision_model.onnx" };
    let text = if gpu { "text_model_fp16.onnx" } else { "text_model.onnx" };
    let mut s = Status::row(
        MODEL,
        "AI model (SigLIP 2)",
        "Google's SigLIP 2 image and text models: search by any phrase, tags and learning your taste",
        WITHOUT_AI,
    );
    s.needs = Some(RUNTIME);
    // Versioned by the files' own checksums, so repo edits (README, other files) don't re-download them.
    let r = (|| -> Result<(String, u64, Vec<FileDl>)> {
        let j = get_json(&format!("https://huggingface.co/api/models/{HF_REPO}/tree/main/onnx"))?;
        let mut files = Vec::new();
        let mut version = Vec::new();
        let mut size = 0;
        for name in [file, text] {
            let (sha, n) = lfs_entry(&j, &format!("onnx/{name}")).ok_or_else(|| anyhow!("{name} is no longer in {HF_REPO}"))?;
            version.push(format!("{name} @ {}", &sha[..12.min(sha.len())]));
            files.push((format!("https://huggingface.co/{HF_REPO}/resolve/main/onnx/{name}"), name.to_string(), Some(sha)));
            size += n;
        }
        let (tv, tn, tdl) = tokenizer_download()?;
        version.push(tv);
        files.push(tdl);
        size += tn;
        Ok((version.join(", "), size, files))
    })();
    match r {
        Ok((latest, size, files)) => s.offer(latest, size, Plan::Files(files)),
        Err(e) => s.failed(&e),
    }
    s
}

// ---------- a local download site for tests (`SIFTSHOT_TEST_COMPONENTS`) ----------

/// The UI test's components list: `SIFTSHOT_TEST_COMPONENTS` names a JSON file listing rows, each
/// asking a local fake server for its latest version (`testkit::downloads`). Never the internet.
fn test_feed() -> Option<PathBuf> {
    std::env::var_os("SIFTSHOT_TEST_COMPONENTS").map(PathBuf::from)
}

/// A row of the test feed: `check` answers `{"version", "size", "files": [{"url", "name", "sha256"}]}`.
#[derive(Deserialize)]
struct FeedRow {
    id: String,
    title: String,
    purpose: String,
    #[serde(default)]
    without: String,
    #[serde(default)]
    needs: Option<String>,
    check: String,
}

#[derive(Deserialize)]
struct FeedLatest {
    version: String,
    size: u64,
    files: Vec<FeedFile>,
}

#[derive(Deserialize)]
struct FeedFile {
    url: String,
    name: String,
    sha256: String,
}

fn feed_rows(feed: &Path) -> Vec<Status> {
    // Leaked once per check: test-only rows that live as long as the process anyway.
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let rows: Vec<FeedRow> = std::fs::read(feed).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    rows.into_iter()
        .map(|r| {
            let mut s = Status::row(leak(r.id), leak(r.title), leak(r.purpose), leak(r.without));
            s.needs = r.needs.map(leak);
            match get_json(&r.check).and_then(|j| Ok(serde_json::from_value::<FeedLatest>(j)?)) {
                Ok(l) => {
                    let files = l.files.into_iter().map(|f| (f.url, f.name, Some(f.sha256))).collect();
                    s.offer(l.version, l.size, Plan::Files(files));
                }
                Err(e) => s.failed(&e),
            }
            s
        })
        .collect()
}

/// (sha256, size) of an LFS file in a Hugging Face tree listing.
fn lfs_entry(tree: &Value, path: &str) -> Option<(String, u64)> {
    let f = tree.as_array()?.iter().find(|f| f["path"].as_str() == Some(path))?;
    Some((f["lfs"]["oid"].as_str()?.to_string(), f["size"].as_u64().unwrap_or(0)))
}

/// SigLIP 2's tokenizer from Google's repository: (version part, size, download).
fn tokenizer_download() -> Result<(String, u64, FileDl)> {
    let j = get_json(&format!("https://huggingface.co/api/models/{GOOGLE_REPO}/tree/main"))?;
    let (sha, n) = lfs_entry(&j, TOKENIZER_FILE).ok_or_else(|| anyhow!("{TOKENIZER_FILE} has no published checksum in {GOOGLE_REPO}"))?;
    let v = format!("tokenizer @ {}", &sha[..12.min(sha.len())]);
    Ok((v, n, (format!("https://huggingface.co/{GOOGLE_REPO}/resolve/main/{TOKENIZER_FILE}"), TOKENIZER_FILE.to_string(), Some(sha))))
}

/// Lens profiles: the lensfun database (CC BY-SA 3.0) at the newest commit of its repository,
/// each file checked against the git blob id GitHub lists for it (ADR 0016).
fn lens_profiles() -> Status {
    use crate::lens::lensfun::{COMPONENT, REPO, files_from_tree};
    let mut s = Status::row(
        COMPONENT,
        "Lens profiles",
        "Distortion, vignetting and colour-fringe corrections for lenses whose photos don't carry their own (lensfun database, CC BY-SA 3.0)",
        WITHOUT_LENS,
    );
    let r = (|| -> Result<(String, u64, Vec<FileDl>)> {
        let commit = get_json(&format!("https://api.github.com/repos/{REPO}/commits/master"))?["sha"]
            .as_str()
            .ok_or_else(|| anyhow!("no commit for {REPO}"))?
            .to_string();
        let tree = get_json(&format!("https://api.github.com/repos/{REPO}/git/trees/{commit}?recursive=1"))?;
        let (files, size) = files_from_tree(&tree, &commit);
        if files.is_empty() {
            bail!("no lens database in {REPO}");
        }
        Ok((format!("lensfun {}", &commit[..12.min(commit.len())]), size, files))
    })();
    match r {
        Ok((latest, size, files)) => s.offer(latest, size, Plan::Files(files)),
        Err(e) => s.failed(&e),
    }
    s
}

/// GeoNames' dump, where Place names come from (CC BY 4.0).
const GEONAMES: &str = "https://download.geonames.org/export/dump/";
/// The cities file: every populated place of 1000 people or more (about 165 000; the 500 file has a
/// quarter more villages for a quarter more download).
const GEONAMES_FILES: [&str; 3] = ["cities1000.zip", "admin1CodesASCII.txt", "countryInfo.txt"];

/// Size and Last-Modified day of a remote file, from a HEAD request.
fn head_info(url: &str) -> Result<(u64, Option<String>)> {
    let r = agent().head(url).call().with_context(|| format!("HEAD {url}"))?;
    let h = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
    let size = h("content-length").and_then(|v| v.trim().parse().ok()).ok_or_else(|| anyhow!("{url}: no Content-Length"))?;
    let day = h("last-modified").and_then(|v| chrono::DateTime::parse_from_rfc2822(&v).ok()).map(|d| d.format("%Y-%m-%d").to_string());
    Ok((size, day))
}

/// Place names (ADR 0022): GeoNames' cities, first-level divisions and countries, built into an
/// offline index for naming where photos were taken. Versioned by the cities file's date.
fn place_names() -> Status {
    let mut s = Status::row(
        crate::places::COMPONENT,
        "Place names",
        "Names the town, state and country where photos with GPS were taken, offline (GeoNames, CC BY 4.0)",
        WITHOUT_PLACES,
    );
    let r = (|| -> Result<(String, u64, Vec<SizedDl>)> {
        let mut files = Vec::new();
        let mut version = None;
        for name in GEONAMES_FILES {
            let url = format!("{GEONAMES}{name}");
            let (size, day) = head_info(&url)?;
            if name.starts_with("cities") {
                version = day;
            }
            files.push((url, name.to_string(), size));
        }
        let total = files.iter().map(|f| f.2).sum();
        Ok((format!("GeoNames {}", version.unwrap_or_else(|| "latest".into())), total, files))
    })();
    match r {
        Ok((latest, size, files)) => s.offer(latest, size, Plan::GeoNames(files)),
        Err(e) => s.failed(&e),
    }
    s
}

/// The OpenCV Zoo YuNet face detector on Hugging Face (MIT).
const YUNET_REPO: &str = "opencv/face_detection_yunet";
/// MediaPipe Face Landmarker's mesh and blendshape models as ONNX (Apache-2.0, like the originals;
/// converted with a numerical-parity check against MediaPipe by the QtMeshEditor project).
const MEDIAPIPE_REPO: &str = "fernandotonon/QtMeshEditor-models";

/// The newest float YuNet in the repo's file list: `face_detection_yunet_2023mar.onnx` style
/// names, ordered by (year, month); int8 builds skipped.
fn newest_yunet(paths: &[&str]) -> Option<String> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    paths
        .iter()
        .filter_map(|p| {
            let tag = p.strip_prefix("face_detection_yunet_")?.strip_suffix(".onnx")?;
            let year: u32 = tag.get(..4)?.parse().ok()?;
            let rest = tag.get(4..)?;
            let month = MONTHS.iter().position(|m| rest == *m)?;
            Some(((year, month), p.to_string()))
        })
        .max()
        .map(|(_, p)| p)
}

/// Face checks on a Mac: Apple's Vision framework, part of macOS (always current, nothing to
/// download). The ONNX face models are only the fallback where Vision can't run.
fn mac_faces() -> Status {
    let vision = crate::faces::Engine::load_vision().is_some();
    let mut s = Status::row(
        FACES,
        "Face checks (Apple Vision)",
        "Built into macOS: finds faces for culling (closed eyes, soft faces, looking down)",
        WITHOUT_FACES,
    );
    s.built_in = true;
    s.folder = None;
    s.installed = vision.then(|| "built in".into());
    s.action = if vision { "ok" } else { "error" };
    s.note = if vision { None } else { crate::faces::Engine::why_off() };
    s
}

/// The face models: three small files, each checked against its Hugging Face LFS sha256.
fn face_models() -> Status {
    let mut s = Status::row(
        FACES,
        "Face models",
        "Finds faces for culling: closed eyes and soft faces (YuNet, MediaPipe Face Mesh)",
        WITHOUT_FACES,
    );
    s.needs = Some(RUNTIME);
    let r = (|| -> Result<(String, u64, Vec<FileDl>)> {
        let tree = |repo: &str, dir: &str| get_json(&format!("https://huggingface.co/api/models/{repo}/tree/main{dir}"));
        let yunet_tree = tree(YUNET_REPO, "")?;
        let mp_tree = tree(MEDIAPIPE_REPO, "/mocap/face")?;
        let names: Vec<&str> = yunet_tree.as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()).collect();
        let yunet = newest_yunet(&names).ok_or_else(|| anyhow!("no YuNet model in {YUNET_REPO}"))?;
        let mut files = Vec::new();
        let mut version = Vec::new();
        let mut size = 0;
        for (repo, j, path, name) in [
            (YUNET_REPO, &yunet_tree, yunet.as_str(), crate::faces::YUNET_FILE),
            (MEDIAPIPE_REPO, &mp_tree, "mocap/face/face_landmarks.onnx", crate::faces::MESH_FILE),
            (MEDIAPIPE_REPO, &mp_tree, "mocap/face/face_blendshapes.onnx", crate::faces::BLEND_FILE),
        ] {
            let f = j
                .as_array()
                .into_iter()
                .flatten()
                .find(|f| f["path"].as_str() == Some(path))
                .ok_or_else(|| anyhow!("{path} is no longer in {repo}"))?;
            let sha = f["lfs"]["oid"].as_str().ok_or_else(|| anyhow!("{path} has no published checksum"))?.to_string();
            size += f["size"].as_u64().unwrap_or(0);
            version.push(format!("{} @ {}", path.rsplit('/').next().unwrap_or(path), &sha[..12.min(sha.len())]));
            files.push((format!("https://huggingface.co/{repo}/resolve/main/{path}"), name.to_string(), Some(sha)));
        }
        Ok((version.join(", "), size, files))
    })();
    match r {
        Ok((latest, size, files)) => s.offer(latest, size, Plan::Files(files)),
        Err(e) => s.failed(&e),
    }
    s
}

/// OpenCV Zoo's SFace face recognition model on Hugging Face (Apache-2.0).
const SFACE_REPO: &str = "opencv/face_recognition_sface";
/// InsightFace's model packs are release assets of its GitHub repository.
const INSIGHTFACE_REPO: &str = "deepinsight/insightface";
/// The pack holding ArcFace's IResNet-50 (WebFace600K) recognition model, and the file kept from it.
const ARCFACE_PACK: &str = "buffalo_l.zip";
const ARCFACE_FILE: &str = "w600k_r50.onnx";
/// SHA-256 of InsightFace's release assets that GitHub publishes no digest for (uploaded before
/// GitHub kept digests), as downloaded from InsightFace's release on 2026-11-27. A newer asset
/// must come with a published digest, or it isn't installed.
const INSIGHTFACE_KNOWN: &[(&str, &str)] = &[(
    "https://github.com/deepinsight/insightface/releases/download/v0.7/buffalo_l.zip",
    "80ffe37d8a5940d59a7384c201a2a38d4741f2f3c51eef46ebb28218a7b0ca2f",
)];

/// The summary of InsightFace's model licence the user is shown and accepts (its version is
/// recorded with their answer, `PeopleSettings::arcface_terms`).
pub const ARCFACE_TERMS_VERSION: &str = "insightface-models-2024";
pub const ARCFACE_TERMS: &str = "InsightFace's ArcFace models are licensed for non-commercial research use only. Siftshot downloads the model from InsightFace's own release; whether organising your personal photos with it fits those terms is your call.";

/// The newest SFace in the repo's file list: `face_recognition_sface_2021dec.onnx` style names,
/// ordered by (year, month); quantised builds skipped.
fn newest_sface(paths: &[&str]) -> Option<String> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    paths
        .iter()
        .filter_map(|p| {
            let tag = p.strip_prefix("face_recognition_sface_")?.strip_suffix(".onnx")?;
            let year: u32 = tag.get(..4)?.parse().ok()?;
            let month = MONTHS.iter().position(|m| tag.get(4..) == Some(*m))?;
            Some(((year, month), p.to_string()))
        })
        .max()
        .map(|(_, p)| p)
}

/// The newest InsightFace release carrying the ArcFace pack: (tag, url, size, sha256). Its
/// checksum is GitHub's published digest, else one siftshot recorded for that exact URL.
fn arcface_latest(releases: &Value) -> Result<(String, String, u64, String)> {
    for r in releases.as_array().into_iter().flatten() {
        let Some(a) = r["assets"].as_array().into_iter().flatten().find(|a| a["name"].as_str() == Some(ARCFACE_PACK)) else { continue };
        let url = a["browser_download_url"].as_str().unwrap_or_default().to_string();
        let sha = a["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(str::to_string)
            .or_else(|| INSIGHTFACE_KNOWN.iter().find(|(u, _)| *u == url).map(|(_, h)| h.to_string()))
            .ok_or_else(|| anyhow!("{url} has no published checksum, so siftshot can't verify it"))?;
        return Ok((r["tag_name"].as_str().unwrap_or("?").to_string(), url, a["size"].as_u64().unwrap_or(0), sha));
    }
    bail!("no {ARCFACE_PACK} in {INSIGHTFACE_REPO}'s releases")
}

/// The identity models People needs, when it's switched on: SFace always (it's also ArcFace's
/// fallback), ArcFace only once the user said they don't use siftshot commercially and accepted
/// its terms.
fn people_rows(p: &crate::config::PeopleSettings) -> Vec<Status> {
    if !p.enabled {
        return vec![];
    }
    let mut out = vec![];
    // The same row contract as every other component (stream ONBOARD, J12-21): purpose, size and
    // licence in the row; Install / Reinstall / Remove; a failed check in words.
    if crate::people::model::wanted(p) == crate::people::Model::ArcFace {
        let mut s = Status::row(
            PEOPLE_ARCFACE,
            "Face recognition (ArcFace)",
            "Recognises people for the People view (InsightFace; non-commercial research licence, accepted in Settings)",
            WITHOUT_PEOPLE,
        );
        s.needs = (!cfg!(target_os = "macos")).then_some(RUNTIME); // macOS runs it on MLX
        match get_json(&format!("https://api.github.com/repos/{INSIGHTFACE_REPO}/releases?per_page=30")).and_then(|j| arcface_latest(&j)) {
            Ok((tag, url, size, sha)) => {
                let latest = format!("{ARCFACE_FILE} ({ARCFACE_PACK} {tag} @ {})", &sha[..12.min(sha.len())]);
                s.offer(
                    latest,
                    size,
                    Plan::Zips { zips: vec![Zip { url, sha256: Some(sha), size: Some(size) }], keep: vec![ARCFACE_FILE] },
                );
            }
            Err(e) => s.failed(&e.context("Couldn't check InsightFace's releases")),
        }
        out.push(s);
    }
    let mut s = Status::row(
        PEOPLE_SFACE,
        "Face recognition (SFace)",
        "Recognises people for the People view (OpenCV Zoo, Apache-2.0)",
        WITHOUT_PEOPLE,
    );
    s.needs = (!cfg!(target_os = "macos")).then_some(RUNTIME);
    let r = (|| -> Result<(String, u64, Vec<FileDl>)> {
        let tree = get_json(&format!("https://huggingface.co/api/models/{SFACE_REPO}/tree/main"))?;
        let names: Vec<&str> = tree.as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()).collect();
        let file = newest_sface(&names).ok_or_else(|| anyhow!("no SFace model in {SFACE_REPO}"))?;
        let f =
            tree.as_array().into_iter().flatten().find(|f| f["path"].as_str() == Some(&file)).ok_or_else(|| anyhow!("{file} vanished"))?;
        let sha = f["lfs"]["oid"].as_str().ok_or_else(|| anyhow!("{file} has no published checksum"))?.to_string();
        Ok((
            format!("{file} @ {}", &sha[..12.min(sha.len())]),
            f["size"].as_u64().unwrap_or(0),
            vec![(
                format!("https://huggingface.co/{SFACE_REPO}/resolve/main/{file}"),
                crate::people::Model::SFace.file().to_string(),
                Some(sha),
            )],
        ))
    })();
    match r {
        Ok((latest, size, files)) => s.offer(latest, size, Plan::Files(files)),
        Err(e) => s.failed(&e.context("Couldn't check Hugging Face")),
    }
    out.push(s);
    out
}

/// Newest native Apple Silicon ffmpeg from osxexperts.net (VideoToolbox enabled): the version
/// and its zips. ffprobe is a separate `ffprobe{digits}arm.zip` there; both land in one component.
fn ffmpeg_latest_mac() -> Result<(String, Vec<Zip>)> {
    let mut r = agent().get("https://www.osxexperts.net/").call()?;
    let page = r.body_mut().with_config().limit(8 << 20).read_to_string()?;
    let (ver, digits) = osxexperts_newest(&page)?;
    let mut zips = Vec::new();
    for tool in ["ffmpeg", "ffprobe"] {
        let file = format!("{tool}{digits}arm.zip");
        if tool != "ffmpeg" && !page.contains(&file) {
            continue; // no ffprobe for this build: previews still work, clip details come from ffmpeg
        }
        let url = format!("https://www.osxexperts.net/{file}");
        let sha256 = osxexperts_checksum(&page, &file);
        let size = remote_size(&url).ok();
        if sha256.is_none() && size.is_none() {
            bail!("{file}: no published checksum and no size to check it against");
        }
        zips.push(Zip { url, sha256, size });
    }
    Ok((ver, zips))
}

/// The SHA256 printed under a download link on osxexperts.net ("SHA256 checksum of FFmpeg file : …"),
/// looked for between that link and the next download.
fn osxexperts_checksum(page: &str, file: &str) -> Option<String> {
    let at = page.find(file)? + file.len();
    let rest = &page[at..];
    let window = &rest[..rest.find(".zip").unwrap_or(rest.len())];
    let after = &window[window.to_ascii_lowercase().find("checksum")?..];
    after.split(|c: char| !c.is_ascii_hexdigit()).find(|w| w.len() == 64).map(str::to_ascii_lowercase)
}

/// The newest arm64 build listed: (version "9.0.2", the digits in its file name "902").
fn osxexperts_newest(page: &str) -> Result<(String, String)> {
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
    Ok((ver.iter().map(u64::to_string).collect::<Vec<_>>().join("."), digits))
}

pub const MAC_MODEL_FILE: &str = "siglip2-vision.safetensors";
const GOOGLE_REPO: &str = "google/siglip2-base-patch16-512";

/// The model for MLX: Google's original weights, downloaded whole and checked against their
/// sha256, kept as the vision half (as published) and the text half (in f16), plus the tokenizer.
fn mac_model() -> Status {
    let mut s = Status::row(
        MODEL,
        "AI model (SigLIP 2)",
        "Google's SigLIP 2 image and text models: search by any phrase, tags and learning your taste",
        WITHOUT_AI,
    );
    let url = format!("https://huggingface.co/{GOOGLE_REPO}/resolve/main/model.safetensors");
    let r = (|| -> Result<(String, u64, String, FileDl)> {
        let j = get_json(&format!("https://huggingface.co/api/models/{GOOGLE_REPO}/tree/main"))?;
        let (sha, n) = lfs_entry(&j, "model.safetensors").ok_or_else(|| anyhow!("model.safetensors has no published checksum"))?;
        let (tv, tn, tdl) = tokenizer_download()?;
        Ok((format!("model.safetensors @ {}, {tv}", &sha[..12.min(sha.len())]), n + tn, sha, tdl))
    })();
    match r {
        Ok((latest, size, sha256, tok)) => {
            let parts = vec![
                Part { prefix: "vision_model.".into(), file: MAC_MODEL_FILE.into(), f16: false },
                Part { prefix: "text_model.".into(), file: MAC_TEXT_FILE.into(), f16: true },
            ];
            s.offer(latest, size, Plan::Split { url, sha256, parts, extra: vec![tok] });
        }
        Err(e) => s.failed(&e),
    }
    s
}

// ---------- install ----------

/// Progress: (component id, bytes done, bytes total, what's happening).
pub type Progress<'a> = &'a mut dyn FnMut(&str, u64, u64, &str);

/// What [`install`] did.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Installed and in use from now on.
    pub installed: Vec<String>,
    /// Downloaded, but the copy in use couldn't be replaced while siftshot runs (Windows keeps
    /// a loaded DLL's folder locked): swapped in at the next start.
    pub restart: Vec<String>,
    /// One message per component that failed (the others were still installed).
    pub errors: Vec<String>,
    /// The same failures in words, per component id (D10).
    pub problems: Vec<(String, Problem)>,
}

impl Report {
    fn fail(&mut self, s: &Status, p: Problem) {
        self.errors.push(format!("Installing {}: {}", s.title, p.detail));
        self.problems.push((s.id.to_string(), p));
    }
}

enum Outcome {
    Installed,
    Restart,
}

/// Install or update every component in `rows` whose action is "install" or "update". One
/// failing doesn't stop the others.
pub fn install(rows: &[Status], progress: Progress) -> Report {
    install_with(rows, None, &Ctl::default(), progress)
}

/// Bytes the downloads of `rows` need free on the components disk: each download, room to unpack
/// it (zips and wheels are unpacked beside themselves) and a margin.
pub fn space_needed(rows: &[&Status]) -> u64 {
    let unpack = |s: &&Status| match s.plan {
        Some(Plan::Zips { .. } | Plan::Wheels(_)) => 2 * s.size,
        _ => s.size,
    };
    rows.iter().map(unpack).sum::<u64>() + if rows.is_empty() { 0 } else { 64 << 20 }
}

fn human(b: u64) -> String {
    if b >= 1_000_000_000 { format!("{:.1} GB", b as f64 / 1e9) } else { format!("{} MB", (b / 1_000_000).max(1)) }
}

/// Is there room for `need` bytes on `root`'s disk (`free`: what the disk says)? A D10 problem if not.
pub fn room_for(need: u64, free: Option<u64>, root: &Path) -> Result<(), Problem> {
    match free {
        Some(f) if f < need => Err(Problem {
            kind: "space",
            sentence: format!("These downloads need {} free on the disk that holds Siftshot's data, and it has {}.", human(need), human(f)),
            todo: "Free some space (or pick fewer downloads), then Try again. Nothing was downloaded.".into(),
            detail: format!("{} needs {need} bytes, {f} available", root.display()),
        }),
        _ => Ok(()),
    }
}

/// Install the rows `only` names (None: every row that's missing or out of date). A named row that's
/// already up to date is downloaded again (Reinstall: a damaged file that still counts as complete).
/// Checks free space first, then installs one by one; one failing doesn't stop the others, Cancel
/// stops them all. Nothing in use is ever broken: each builds in `<id>.new` and is swapped in whole.
pub fn install_with(rows: &[Status], only: Option<&[String]>, ctl: &Ctl, progress: Progress) -> Report {
    let mut r = Report::default();
    let picked: Vec<&Status> = rows
        .iter()
        .filter(|s| s.plan.is_some())
        .filter(|s| match only {
            None => matches!(s.action, "install" | "update"),
            Some(ids) => ids.iter().any(|i| i == s.id),
        })
        .collect();
    let free = ctl.free.or_else(|| crate::plan::free_space(&ctl.root));
    if let Err(p) = room_for(space_needed(&picked), free, &ctl.root) {
        for s in &picked {
            r.fail(s, p.clone());
        }
        return r;
    }
    for s in picked {
        // Needs another component that isn't there and isn't coming: say so instead of a useless download.
        if let Some(need) = s.needs
            && installed_in(&ctl.root, need).is_none()
            && !rows.iter().any(|o| o.id == need && (o.built_in || r.installed.iter().chain(&r.restart).any(|i| i == need)))
        {
            let title = rows.iter().find(|o| o.id == need).map_or(need, |o| o.title);
            r.fail(
                s,
                Problem {
                    kind: "other",
                    sentence: format!("{} needs the {title}.", s.title),
                    todo: format!("Install the {title} too."),
                    detail: format!("{} needs {need}", s.id),
                },
            );
            continue;
        }
        let force = only.is_some();
        match install_one(s, force, ctl, progress) {
            Ok(Outcome::Installed) => r.installed.push(s.id.to_string()),
            Ok(Outcome::Restart) => r.restart.push(s.id.to_string()),
            Err(e) => {
                let p = Problem::of(&e, false);
                let stop = p.kind == "cancelled";
                r.fail(s, p);
                if stop {
                    break;
                }
            }
        }
    }
    r
}

/// The `component.json` of `id` under `root`, if complete.
fn installed_in(root: &Path, id: &str) -> Option<Installed> {
    complete(&root.join(id))
}

/// Remove a downloaded component (and any half-done or waiting copy of it). It's offered again.
pub fn remove(id: &str) -> Result<()> {
    remove_in(&root(), id)
}

fn remove_in(root: &Path, id: &str) -> Result<()> {
    // A component Siftshot knows, or one on the UI test's feed (never a path).
    let known = ALL.contains(&id) || test_feed().is_some_and(|f| feed_rows(&f).iter().any(|r| r.id == id));
    anyhow::ensure!(known && !id.contains(['/', '\\', '.']), "no component {id:?}");
    let Some(_held) = lock_in(root, id)? else { bail!("it's being installed right now") };
    let (target, old, stage) = folders_in(root, id);
    for d in [&stage, &old, &target] {
        if d.exists() {
            std::fs::remove_dir_all(d).with_context(|| format!("removing {} (in use? Restart Siftshot, then Remove)", d.display()))?;
        }
    }
    Ok(())
}

fn install_one(s: &Status, force: bool, ctl: &Ctl, progress: Progress) -> Result<Outcome> {
    let id = s.id;
    // ArcFace only with the user's recorded answer and acceptance of InsightFace's terms.
    if id == PEOPLE_ARCFACE && crate::people::model::wanted(&crate::config::Settings::load().people) != crate::people::Model::ArcFace {
        bail!("ArcFace is only installed after you answer the People question in Settings and accept InsightFace's terms");
    }
    let root = &ctl.root;
    let Some(plan) = &s.plan else { bail!("nothing to download for {id}") };
    // One installer at a time across processes (the app and the CLI share this folder).
    let Some(_held) = lock_in(root, id)? else { bail!("it's already being installed by another siftshot") };
    recover_in(root, id);
    let latest = s.latest.clone().unwrap_or_default();
    let total = s.size.max(1);
    let (_, _, stage) = folders_in(root, id);
    if !force {
        if installed_in(root, id).is_some_and(|i| i.version == latest) {
            progress(id, total, total, "Installed");
            return Ok(Outcome::Installed); // a download waiting for a restart was just swapped in
        }
        if complete(&stage).is_some_and(|i| i.version == latest) {
            progress(id, total, total, "Downloaded: restart Siftshot to finish");
            return Ok(Outcome::Restart);
        }
    }
    // Build in a fresh folder, then swap it in, so a failed download never breaks a working install.
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    let built = build(id, plan, &stage, total, ctl, progress).and_then(|(detail, files)| {
        let meta = Installed { version: latest, detail, files };
        // Written last: its presence marks the stage as finished.
        Ok(std::fs::write(stage.join("component.json"), serde_json::to_vec_pretty(&meta)?)?)
    });
    if let Err(e) = built {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e);
    }
    match swap_in(root, id) {
        Ok(()) => {
            // stream MAC: re-downloadable, so kept out of Time Machine (sticky per-folder flag).
            #[cfg(target_os = "macos")]
            crate::apple::backup::exclude_downloads();
            progress(id, total, total, "Installed");
            Ok(Outcome::Installed)
        }
        Err(e) => {
            // In use (on Windows, ONNX Runtime's DLLs once loaded): keep the finished download;
            // recover_all() swaps it in at the next start.
            tracing::info!("siftshot: {id} downloaded; swapping it in waits for a restart ({e})");
            progress(id, total, total, "Downloaded: restart Siftshot to finish");
            Ok(Outcome::Restart)
        }
    }
}

/// Download and unpack `plan` into `stage`: (detail, files kept). Downloads land in the stage too,
/// so a failure leaves nothing behind once the stage is removed.
fn build(id: &str, plan: &Plan, stage: &Path, total: u64, ctl: &Ctl, progress: Progress) -> Result<(String, Vec<String>)> {
    let mut got = 0u64;
    let mut files: Vec<String> = Vec::new();
    let detail = match plan {
        Plan::Files(list) => {
            for (url, name, sha) in list {
                progress(id, got, total, &format!("Downloading {name}"));
                // A git blob id (lens profiles from GitHub) is checked after the download.
                let git = sha.as_deref().and_then(|s| s.strip_prefix("git-sha1:"));
                download(url, &stage.join(name), sha.as_deref().filter(|_| git.is_none()), None, ctl, &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
                if let Some(want) = git
                    && !crate::lens::lensfun::git_blob_sha1(&stage.join(name))?.eq_ignore_ascii_case(want)
                {
                    bail!("{url} didn't match its published checksum (damaged or tampered download)");
                }
                files.push(name.clone());
            }
            if id == crate::places::COMPONENT {
                // The test site serves the same files: built into the index like the real download.
                files = crate::places::index::build_in(stage)?;
            }
            if id == CLOUDFLARED {
                make_executable(&stage.join(cloudflared_exe_name()))?;
            }
            match id {
                CLOUDFLARED => "cloudflare/cloudflared (Apache-2.0)".to_string(),
                FACES => format!("{YUNET_REPO}, {MEDIAPIPE_REPO}"),
                crate::places::COMPONENT => "GeoNames (CC BY 4.0), https://www.geonames.org".to_string(),
                PEOPLE_SFACE => format!("{SFACE_REPO} (Apache-2.0)"),
                crate::lens::lensfun::COMPONENT => "lensfun database (CC BY-SA 3.0), https://github.com/lensfun/lensfun".to_string(),
                _ => HF_REPO.to_string(),
            }
        }
        Plan::GeoNames(list) => {
            for (url, name, size) in list {
                progress(id, got, total, &format!("Downloading {name}"));
                download(url, &stage.join(name), None, Some(*size), ctl, &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
            }
            progress(id, got, total, "Building the place index");
            files = crate::places::index::build_in(stage)?;
            "GeoNames cities1000 (CC BY 4.0), https://www.geonames.org".to_string()
        }
        Plan::Split { url, sha256, parts, extra } => {
            progress(id, 0, total, "Downloading the model");
            let body = ctl.get(url)?;
            split_safetensors(body, sha256, parts, stage, &mut |n| {
                got += n;
                progress(id, got, total, "");
            })
            .with_context(|| url.clone())?;
            files.extend(parts.iter().map(|p| p.file.clone()));
            for (u, name, sha) in extra {
                progress(id, got, total, &format!("Downloading {name}"));
                download(u, &stage.join(name), sha.as_deref(), None, ctl, &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
                files.push(name.clone());
            }
            url.clone()
        }
        Plan::Zips { zips, keep } => {
            let mut names = Vec::new();
            for z in zips {
                let name = z.url.rsplit('/').next().unwrap_or("download.zip").to_string();
                let zip = stage.join(format!("{name}.download"));
                progress(id, got, total, &format!("Downloading {name}"));
                let digest = download(&z.url, &zip, None, z.size, ctl, &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
                progress(id, got, total, &format!("Unpacking {name}"));
                let want = |n: &str| keep.iter().any(|k| n.eq_ignore_ascii_case(k));
                let new = if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
                    extract_targz(&zip, stage, want)
                } else {
                    extract(&zip, stage, want)
                };
                let _ = std::fs::remove_file(&zip);
                let new = new?;
                // A published checksum may be of the zip (BtbN) or of the program inside (osxexperts).
                if let Some(want) = z.sha256.as_deref().filter(|w| !w.is_empty()) {
                    let inner = || new.iter().any(|f| sha256_file(&stage.join(f)).is_ok_and(|h| h.eq_ignore_ascii_case(want)));
                    if !digest.eq_ignore_ascii_case(want) && !inner() {
                        bail!("{} didn't match its published checksum (damaged or tampered download)", z.url);
                    }
                }
                files.extend(new);
                names.push(name);
            }
            names.join(", ")
        }
        Plan::Wheels(list) => {
            let mut names = Vec::new();
            for (url, label, sha) in list {
                let whl = stage.join(format!("{label}.whl"));
                progress(id, got, total, &format!("Downloading {label}"));
                download(url, &whl, sha.as_deref(), None, ctl, &mut |n| {
                    got += n;
                    progress(id, got, total, "");
                })?;
                progress(id, got, total, &format!("Unpacking {label}"));
                let new = extract(&whl, stage, is_shared_lib);
                let _ = std::fs::remove_file(&whl);
                files.extend(new?);
                names.push(label.clone());
            }
            names.join(", ")
        }
    };
    files.sort();
    files.dedup();
    Ok((detail, files))
}

/// Stream a safetensors file from `r`, hashing every byte, and write the tensors of each part to
/// `<dest>/<part.file>` (a valid safetensors file of its own, f32 tensors turned to f16 where asked).
/// Fails, leaving partial files for the caller's stage to remove, unless the sha256 matches.
fn split_safetensors(r: impl Read, sha256: &str, parts: &[Part], dest: &Path, progress: &mut dyn FnMut(u64)) -> Result<()> {
    use sha2::Digest;
    struct Hashing<R> {
        r: R,
        h: sha2::Sha256,
        n: u64,
    }
    impl<R: Read> Read for Hashing<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.r.read(buf)?;
            self.h.update(&buf[..n]);
            self.n += n as u64;
            Ok(n)
        }
    }
    let mut r = Hashing { r, h: sha2::Sha256::new(), n: 0 };
    let mut n8 = [0u8; 8];
    r.read_exact(&mut n8)?;
    let hlen = u64::from_le_bytes(n8);
    anyhow::ensure!(hlen < 64 << 20, "not a safetensors file");
    let mut hb = vec![0u8; hlen as usize];
    r.read_exact(&mut hb)?;
    let header: serde_json::Map<String, Value> = serde_json::from_slice(&hb).context("safetensors header")?;
    let off = |v: &Value, i: usize| v["data_offsets"][i].as_u64().unwrap_or(0);
    let mut all: Vec<(&String, &Value)> = header.iter().filter(|(k, _)| *k != "__metadata__").collect();
    all.sort_by_key(|(_, v)| off(v, 0));
    // Each part's own header: its tensors in file order, offsets packed from 0.
    let part_of = |k: &str| parts.iter().position(|p| k.starts_with(&p.prefix));
    let mut outs = Vec::new();
    for (pi, p) in parts.iter().enumerate() {
        let mut h = serde_json::Map::new();
        let mut at = 0u64;
        for (k, v) in all.iter().filter(|(k, _)| part_of(k) == Some(pi)) {
            let mut v = (*v).clone();
            let mut len = off(&v, 1) - off(&v, 0);
            if p.f16 && v["dtype"] == "F32" {
                v["dtype"] = "F16".into();
                len /= 2;
            }
            v["data_offsets"] = serde_json::json!([at, at + len]);
            at += len;
            h.insert((*k).clone(), v);
        }
        anyhow::ensure!(!h.is_empty(), "no {}* tensors", p.prefix);
        let mut hj = serde_json::to_vec(&Value::Object(h))?;
        while hj.len() % 8 != 0 {
            hj.push(b' ');
        }
        let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(dest.join(&p.file))?);
        f.write_all(&(hj.len() as u64).to_le_bytes())?;
        f.write_all(&hj)?;
        outs.push(f);
    }
    let mut pos = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    let mut half_out: Vec<u8> = Vec::with_capacity(1 << 19);
    let mut copy = |r: &mut Hashing<_>, n: u64, mut sink: Option<(&mut dyn Write, bool)>| -> Result<()> {
        let mut left = n;
        while left > 0 {
            let k = left.min(buf.len() as u64) as usize;
            r.read_exact(&mut buf[..k])?;
            progress(k as u64);
            if let Some((w, f16)) = sink.as_mut() {
                if *f16 {
                    anyhow::ensure!(k.is_multiple_of(4), "f32 tensor of odd length");
                    half_out.clear();
                    for c in buf[..k].as_chunks::<4>().0 {
                        half_out.extend_from_slice(&half::f16::from_f32(f32::from_le_bytes(*c)).to_le_bytes());
                    }
                    w.write_all(&half_out)?;
                } else {
                    w.write_all(&buf[..k])?;
                }
            }
            left -= k as u64;
        }
        Ok(())
    };
    for (k, v) in &all {
        let (a, b) = (off(v, 0), off(v, 1));
        anyhow::ensure!(a >= pos && b >= a, "overlapping tensors in the safetensors header");
        copy(&mut r, a - pos, None)?; // a gap: hashed, not kept
        match part_of(k) {
            Some(pi) => {
                let f16 = parts[pi].f16 && v["dtype"] == "F32";
                copy(&mut r, b - a, Some((&mut outs[pi] as &mut dyn Write, f16)))?;
            }
            None => copy(&mut r, b - a, None)?,
        }
        pos = b;
    }
    // Anything after the last tensor still counts toward the checksum.
    std::io::copy(&mut r, &mut std::io::sink())?;
    for mut f in outs {
        f.flush()?;
    }
    let digest = hex(&r.h.finalize());
    if !digest.eq_ignore_ascii_case(sha256) {
        bail!("didn't match its published checksum (damaged or tampered download)");
    }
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

/// Unpack the regular files of a .tar.gz whose file name passes `want` into `dest`, flattened
/// (ustar, with GNU long names and pax headers skipped). Returns the names written.
fn extract_targz(tgz: &Path, dest: &Path, want: impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let mut r = flate2::read::GzDecoder::new(std::io::BufReader::new(std::fs::File::open(tgz)?));
    let mut out = Vec::new();
    let mut long_name: Option<String> = None;
    let mut header = [0u8; 512];
    loop {
        if r.read_exact(&mut header).is_err() || header.iter().all(|b| *b == 0) {
            break;
        }
        let field = |a: usize, b: usize| String::from_utf8_lossy(&header[a..b]).trim_end_matches('\0').to_string();
        let size = u64::from_str_radix(field(124, 136).trim_matches(|c: char| c == ' ' || c == '\0'), 8)
            .with_context(|| format!("{}: bad tar header", tgz.display()))?;
        let kind = header[156];
        let mut name = long_name.take().unwrap_or_else(|| {
            let (n, prefix) = (field(0, 100), field(345, 500));
            if prefix.is_empty() { n } else { format!("{prefix}/{n}") }
        });
        let padded = size.div_ceil(512) * 512;
        let mut body = (&mut r).take(padded);
        match kind {
            b'L' => {
                let mut b = vec![];
                body.read_to_end(&mut b)?;
                b.truncate(size as usize);
                long_name = Some(String::from_utf8_lossy(&b).trim_end_matches('\0').to_string());
                continue;
            }
            b'0' | 0 => {
                name = name.rsplit('/').next().unwrap_or("").to_string();
                if !name.is_empty() && !name.contains("..") && want(&name) {
                    let mut f = std::fs::File::create(dest.join(&name))?;
                    std::io::copy(&mut (&mut body).take(size), &mut f)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o755));
                    }
                    out.push(name);
                }
            }
            _ => {}
        }
        std::io::copy(&mut body, &mut std::io::sink())?;
    }
    Ok(out)
}

// ---------- uv ----------

/// The release asset for this machine: the static (musl) build on Linux.
fn uv_asset() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "uv-aarch64-apple-darwin.tar.gz",
        ("macos", "x86_64") => "uv-x86_64-apple-darwin.tar.gz",
        ("linux", "x86_64") => "uv-x86_64-unknown-linux-musl.tar.gz",
        ("linux", "aarch64") => "uv-aarch64-unknown-linux-musl.tar.gz",
        ("windows", "x86_64") => "uv-x86_64-pc-windows-msvc.zip",
        ("windows", "aarch64") => "uv-aarch64-pc-windows-msvc.zip",
        _ => return None,
    })
}

/// uv's newest release: (version, url, size, sha256 from GitHub's asset digest).
fn uv_latest() -> Result<(String, String, u64, Option<String>)> {
    let asset = uv_asset().ok_or_else(|| anyhow!("uv has no build for this computer"))?;
    let rel = get_json("https://api.github.com/repos/astral-sh/uv/releases/latest")?;
    let tag = rel["tag_name"].as_str().ok_or_else(|| anyhow!("no uv release"))?.to_string();
    let a = rel["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(asset)))
        .ok_or_else(|| anyhow!("uv {tag} has no {asset}"))?;
    let url = a["browser_download_url"].as_str().ok_or_else(|| anyhow!("no download for {asset}"))?.to_string();
    let sha = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string);
    Ok((tag, url, a["size"].as_u64().unwrap_or(0), sha))
}

fn uv_exe_name() -> &'static str {
    if cfg!(windows) { "uv.exe" } else { "uv" }
}

/// The uv to use: Siftshot's own, else one on PATH (degrade: a user's uv works as well).
pub fn uv_path() -> Option<PathBuf> {
    installed(UV).map(|_| dir(UV).join(uv_exe_name())).filter(|p| p.is_file()).or_else(|| which("uv"))
}

/// uv, installing Siftshot's own copy first when there's none (progress as for [`install`]).
pub fn ensure_uv(ctl: &Ctl, progress: Progress) -> Result<PathBuf> {
    if let Some(p) = uv_path() {
        return Ok(p);
    }
    let row = uv_row();
    if let Some(p) = &row.problem {
        bail!("{} {}", p.sentence, p.todo);
    }
    let r = install_with(&[row], Some(&[UV.to_string()]), ctl, progress);
    if let Some((_, p)) = r.problems.first() {
        bail!("{} ({})", p.sentence, p.detail);
    }
    uv_path().ok_or_else(|| anyhow!("uv was installed but isn't there"))
}

fn uv_row() -> Status {
    let mut s = Status::row(
        UV,
        "Python tools (uv)",
        "Installs and runs tools written in Python, such as Clean backdrop, with their own Python",
        WITHOUT_UV,
    );
    match uv_latest() {
        Ok((ver, url, size, sha256)) => {
            if s.installed.is_none()
                && let Some(p) = which("uv")
            {
                s.action = "system";
                s.latest = Some(ver);
                s.note = Some(format!("Using uv already on this computer ({})", p.display()));
            } else {
                s.offer(ver, size, Plan::Zips { zips: vec![Zip { url, sha256, size: Some(size) }], keep: vec![uv_exe_name()] });
            }
        }
        Err(e) => {
            if s.installed.is_none()
                && let Some(p) = which("uv")
            {
                s.action = "system";
                s.note = Some(format!("Using uv already on this computer ({})", p.display()));
            } else {
                s.failed(&e);
            }
        }
    }
    s
}

// ---------- cloudflared (the phone library's tunnel connector) ----------

const CLOUDFLARED_REPO: &str = "cloudflare/cloudflared";

/// The release asset for `os`/`arch`, and whether it's the program itself (else a .tgz holding it).
/// Windows on Arm runs the x64 build (there is no Arm one).
fn cloudflared_asset(os: &str, arch: &str) -> Option<(&'static str, bool)> {
    Some(match (os, arch) {
        ("macos", "aarch64") => ("cloudflared-darwin-arm64.tgz", false),
        ("macos", "x86_64") => ("cloudflared-darwin-amd64.tgz", false),
        ("linux", "x86_64") => ("cloudflared-linux-amd64", true),
        ("linux", "aarch64") => ("cloudflared-linux-arm64", true),
        ("windows", "x86_64" | "aarch64") => ("cloudflared-windows-amd64.exe", true),
        _ => return None,
    })
}

fn cloudflared_exe_name() -> &'static str {
    if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" }
}

/// What to fetch from a GitHub release (`releases/latest`'s JSON) for `os`/`arch`: (version, plan,
/// size). Only with GitHub's published SHA-256 of the asset: no checksum, no install.
fn cloudflared_plan(rel: &Value, os: &str, arch: &str) -> Result<(String, Plan, u64)> {
    let (asset, bare) = cloudflared_asset(os, arch).ok_or_else(|| anyhow!("cloudflared has no build for this computer"))?;
    let tag = rel["tag_name"].as_str().ok_or_else(|| anyhow!("no cloudflared release"))?.to_string();
    let a = rel["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(asset)))
        .ok_or_else(|| anyhow!("cloudflared {tag} has no {asset}"))?;
    let url = a["browser_download_url"].as_str().ok_or_else(|| anyhow!("no download for {asset}"))?.to_string();
    let sha = a["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64)
        .ok_or_else(|| anyhow!("cloudflared {tag}'s {asset} has no published checksum"))?
        .to_string();
    let size = a["size"].as_u64().unwrap_or(0);
    let exe = if os == "windows" { "cloudflared.exe" } else { "cloudflared" };
    let plan = if bare {
        Plan::Files(vec![(url, exe.to_string(), Some(sha))])
    } else {
        Plan::Zips {
            zips: vec![Zip { url, sha256: Some(sha), size: Some(size) }],
            keep: vec![if os == "windows" { "cloudflared.exe" } else { "cloudflared" }],
        }
    };
    Ok((tag, plan, size))
}

#[cfg(unix)]
fn make_executable(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    Ok(std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?)
}
#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}

/// The cloudflared to run: Siftshot's own, else one on PATH (Homebrew's works as well).
pub fn cloudflared_path() -> Option<PathBuf> {
    installed(CLOUDFLARED).map(|_| dir(CLOUDFLARED).join(cloudflared_exe_name())).filter(|p| p.is_file()).or_else(|| which("cloudflared"))
}

/// cloudflared, installing Siftshot's own copy first when there's none (progress as for [`install`]).
pub fn ensure_cloudflared(ctl: &Ctl, progress: Progress) -> Result<PathBuf> {
    if let Some(p) = cloudflared_path() {
        return Ok(p);
    }
    let row = cloudflared_row();
    if let Some(p) = &row.problem {
        bail!("{} {}", p.sentence, p.todo);
    }
    let r = install_with(&[row], Some(&[CLOUDFLARED.to_string()]), ctl, progress);
    if let Some((_, p)) = r.problems.first() {
        bail!("{} ({})", p.sentence, p.detail);
    }
    cloudflared_path().ok_or_else(|| anyhow!("cloudflared was installed but isn't there"))
}

fn cloudflared_row() -> Status {
    let mut s = Status::row(
        CLOUDFLARED,
        "Phone library tunnel (cloudflared)",
        "Lets a paired phone open the library from anywhere, through Cloudflare",
        WITHOUT_CLOUDFLARED,
    );
    let none = s.installed.is_none();
    let system = || which("cloudflared").filter(|_| none);
    match get_json(&format!("https://api.github.com/repos/{CLOUDFLARED_REPO}/releases/latest"))
        .and_then(|rel| cloudflared_plan(&rel, std::env::consts::OS, std::env::consts::ARCH))
    {
        Ok((ver, plan, size)) => {
            if let Some(p) = system() {
                s.action = "system";
                s.latest = Some(ver);
                s.note = Some(format!("Using cloudflared already on this computer ({})", p.display()));
            } else {
                s.offer(ver, size, plan);
            }
        }
        Err(e) => {
            if let Some(p) = system() {
                s.action = "system";
                s.note = Some(format!("Using cloudflared already on this computer ({})", p.display()));
            } else {
                s.failed(&e);
            }
        }
    }
    s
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
    /// A safetensors file: (name, dtype, shape, raw bytes), stored in the given order.
    fn safetensors(tensors: &[(&str, &str, Vec<u64>, Vec<u8>)]) -> Vec<u8> {
        let mut h = serde_json::Map::new();
        let mut at = 0u64;
        for (k, dt, shape, b) in tensors {
            h.insert(k.to_string(), serde_json::json!({ "dtype": dt, "shape": shape, "data_offsets": [at, at + b.len() as u64] }));
            at += b.len() as u64;
        }
        h.insert("__metadata__".into(), serde_json::json!({ "format": "pt" }));
        let hj = serde_json::to_vec(&h).unwrap();
        let mut out = (hj.len() as u64).to_le_bytes().to_vec();
        out.extend(hj);
        for (.., b) in tensors {
            out.extend(b);
        }
        out
    }

    fn f32s(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// Read back a written part: name → (dtype, values as f32).
    fn read_part(p: &Path) -> BTreeMap<String, (String, Vec<f32>)> {
        let b = std::fs::read(p).unwrap();
        let n = u64::from_le_bytes(b[..8].try_into().unwrap()) as usize;
        assert_eq!(n % 8, 0, "header padded to 8 bytes");
        let h: serde_json::Map<String, Value> = serde_json::from_slice(&b[8..8 + n]).unwrap();
        let data = &b[8 + n..];
        h.into_iter()
            .map(|(k, v)| {
                let (a, e) = (v["data_offsets"][0].as_u64().unwrap() as usize, v["data_offsets"][1].as_u64().unwrap() as usize);
                let dt = v["dtype"].as_str().unwrap().to_string();
                let vals = match dt.as_str() {
                    "F32" => data[a..e].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect(),
                    "F16" => data[a..e].as_chunks::<2>().0.iter().map(|c| half::f16::from_le_bytes(*c).to_f32()).collect(),
                    _ => panic!("{dt}"),
                };
                (k, (dt, vals))
            })
            .collect()
    }

    fn sha(b: &[u8]) -> String {
        use sha2::Digest;
        hex(&sha2::Sha256::digest(b))
    }

    #[test]
    fn split_keeps_each_part_and_halves_the_text_tower() {
        let file = safetensors(&[
            ("logit_bias", "F32", vec![1], f32s(&[-16.5])),
            ("text_model.b", "F32", vec![2], f32s(&[0.5, -2.0])),
            ("text_model.a", "F32", vec![3], f32s(&[1.0, 0.25, 3.0])),
            ("vision_model.w", "F32", vec![2], f32s(&[0.1, 0.2])),
        ]);
        let d = tempfile::tempdir().unwrap();
        let parts = [
            Part { prefix: "vision_model.".into(), file: "v.safetensors".into(), f16: false },
            Part { prefix: "text_model.".into(), file: "t.safetensors".into(), f16: true },
        ];
        let mut seen = 0;
        split_safetensors(&file[..], &sha(&file), &parts, d.path(), &mut |n| seen += n).unwrap();
        let v = read_part(&d.path().join("v.safetensors"));
        assert_eq!(v.len(), 1);
        assert_eq!(v["vision_model.w"], ("F32".to_string(), vec![0.1, 0.2])); // bit for bit
        let t = read_part(&d.path().join("t.safetensors"));
        assert_eq!(t["text_model.a"], ("F16".to_string(), vec![1.0, 0.25, 3.0]));
        assert_eq!(t["text_model.b"], ("F16".to_string(), vec![0.5, -2.0]));
        assert!(!t.contains_key("logit_bias"));
        assert_eq!(seen as usize, file.len() - 8 - u64::from_le_bytes(file[..8].try_into().unwrap()) as usize);
    }

    #[test]
    fn split_refuses_a_file_that_does_not_match_its_checksum() {
        let file = safetensors(&[("text_model.a", "F32", vec![1], f32s(&[1.0])), ("vision_model.w", "F32", vec![1], f32s(&[2.0]))]);
        let mut bad = file.clone();
        *bad.last_mut().unwrap() ^= 1;
        let d = tempfile::tempdir().unwrap();
        let parts = [Part { prefix: "vision_model.".into(), file: "v.safetensors".into(), f16: false }];
        let e = split_safetensors(&bad[..], &sha(&file), &parts, d.path(), &mut |_| {}).unwrap_err();
        assert!(format!("{e:#}").contains("checksum"), "{e:#}");
        // A cut-off download fails too.
        assert!(split_safetensors(&file[..file.len() - 2], &sha(&file), &parts, d.path(), &mut |_| {}).is_err());
    }

    #[test]
    fn text_parts_are_never_taken_for_the_image_model() {
        assert!(is_text_part(TOKENIZER_FILE) && is_text_part(MAC_TEXT_FILE) && is_text_part("text_model_fp16.onnx"));
        assert!(!is_text_part("vision_model_fp16.onnx") && !is_text_part(MAC_MODEL_FILE));
    }

    use super::*;

    /// On a Mac face checks are Apple Vision: built in, nothing to download.
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_face_checks_are_built_in() {
        let s = mac_faces();
        assert_eq!(s.id, FACES);
        assert!(s.plan.is_none() && s.size == 0);
        if crate::faces::Engine::load_vision().is_some() {
            assert_eq!((s.installed.as_deref(), s.action), (Some("built in"), "ok"));
        } else {
            assert_eq!(s.action, "error");
            assert!(s.note.is_some());
        }
    }

    #[test]
    fn newest_sface_by_date() {
        let names = [
            "face_recognition_sface_2021dec.onnx",
            "face_recognition_sface_2021dec_int8.onnx",
            "face_recognition_sface_2023mar.onnx",
            "README.md",
        ];
        assert_eq!(newest_sface(&names).as_deref(), Some("face_recognition_sface_2023mar.onnx"));
        assert_eq!(newest_sface(&["LICENSE"]), None);
    }

    #[test]
    fn arcface_pack_needs_a_checksum() {
        let rel = |url: &str, digest: Option<&str>| {
            serde_json::json!([{ "tag_name": "v0.8", "assets": [{ "name": "other.zip" }] },
                { "tag_name": "v0.7", "assets": [{ "name": ARCFACE_PACK, "browser_download_url": url, "size": 5, "digest": digest }] }])
        };
        let known = INSIGHTFACE_KNOWN[0];
        let (tag, url, size, sha) = arcface_latest(&rel(known.0, None)).unwrap();
        assert_eq!((tag.as_str(), url.as_str(), size, sha.as_str()), ("v0.7", known.0, 5, known.1));
        // A published digest wins; an unknown asset without one is refused.
        assert_eq!(arcface_latest(&rel("https://x/buffalo_l.zip", Some("sha256:abc"))).unwrap().3, "abc");
        assert!(arcface_latest(&rel("https://x/buffalo_l.zip", None)).is_err());
        assert!(arcface_latest(&serde_json::json!([])).is_err());
    }

    #[test]
    fn people_rows_follow_the_answer() {
        let p = crate::config::PeopleSettings { commercial: Some(false), arcface_terms: Some("x".into()), ..Default::default() };
        assert!(people_rows(&p).is_empty(), "nothing while People is off");
    }

    #[test]
    fn newest_yunet_by_date() {
        let names = [
            "face_detection_yunet_2022mar.onnx",
            "face_detection_yunet_2023mar.onnx",
            "face_detection_yunet_2023mar_int8.onnx",
            "face_detection_yunet_2022dec.onnx",
            "README.md",
        ];
        assert_eq!(newest_yunet(&names).as_deref(), Some("face_detection_yunet_2023mar.onnx"));
        assert_eq!(
            newest_yunet(&["face_detection_yunet_2023mar.onnx", "face_detection_yunet_2024jan.onnx"]).as_deref(),
            Some("face_detection_yunet_2024jan.onnx")
        );
    }
    #[test]
    fn version_specs() {
        assert!(satisfies("13.0.88", "~=13.0"));
        assert!(!satisfies("14.0", "~=13.0"));
        assert!(satisfies("9.28.1.4", "~=9.0"));
        assert!(!satisfies("8.9", "~=9.0"));
        assert!(satisfies("12.9.1.4", ">=12.0,<13"));
        assert!(satisfies("1.32.0", ""));
        // Every operator, and the ones a shorter operator is a prefix of.
        assert!(satisfies("12.8.3", "==12.8.*") && !satisfies("12.9", "==12.8.*"));
        assert!(satisfies("2.0.0", "==2.0") && !satisfies("2.0.1", "==2.0"));
        assert!(satisfies("2.1", "!=2.0") && !satisfies("2.0", "!=2.0") && !satisfies("12.8.1", "!=12.8.*"));
        assert!(satisfies("1.0", "===1.0") && !satisfies("1.0.0", "===1.0"));
        assert!(satisfies("13", "<=13") && !satisfies("13.0.1", "<=13"));
        assert!(satisfies("13.0.1", ">13") && !satisfies("13", ">13"));
        assert!(!satisfies("13", "<13") && satisfies("13", ">=13"));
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

#[cfg(test)]
mod resolver_tests {
    use super::*;

    #[test]
    fn versions_pad_trailing_zeros() {
        assert!(satisfies("2.0.0", "==2.0") && satisfies("2.0", "==2.0.0"));
        assert!(satisfies("2", ">=2.0.0") && !satisfies("2", ">2.0.0"));
        assert!(satisfies("13.0", "~=13.0.0") && !satisfies("13.1", "~=13.0.0"));
        assert!(satisfies("12", "==12.0.*") && !satisfies("12", "==12.1.*"));
    }

    #[test]
    fn not_equal_and_arbitrary_equality() {
        assert!(!satisfies("1.2.0", "!=1.2") && satisfies("1.2.1", "!=1.2"));
        assert!(!satisfies("1.2.7", "!=1.2.*") && satisfies("1.3", "!=1.2.*"));
        assert!(satisfies("1.0", ">=1, !=1.5, <2") && !satisfies("1.5.0", ">=1, !=1.5, <2"));
        assert!(satisfies("1.0", "===1.0") && !satisfies("1.0.0", "===1.0"));
    }

    #[test]
    fn requirement_names_drop_extras() {
        let r = parse_req("Nvidia_CUDNN.cu13[x, y]~=9.0; extra == \"cudnn\"").unwrap();
        assert_eq!(r.name, "nvidia-cudnn-cu13");
        assert_eq!(r.extras, ["x", "y"]);
        assert_eq!(r.spec, "~=9.0");
        assert_eq!(r.marker, "extra == \"cudnn\"");
        let r = parse_req("nvidia-cublas (>=13.0)").unwrap();
        assert_eq!((r.name.as_str(), r.spec.as_str(), r.marker.as_str()), ("nvidia-cublas", ">=13.0", ""));
        assert!(parse_req("pkg @ https://example.com/pkg.whl").is_none());
    }

    // Markers as published on PyPI (onnxruntime-gpu 1.32.0, torch 2.15.0, cuda-toolkit 13.5.0).
    const TOOLKIT: &str = r#"(sys_platform == "linux" and platform_machine == "aarch64" or sys_platform == "linux" and platform_machine == "x86_64" or sys_platform == "win32" and platform_machine == "ARM64" or sys_platform == "win32" and platform_machine == "AMD64") and extra == "all""#;
    const TOOLKIT_LINUX_ONLY: &str = r#"(sys_platform == "linux" and platform_machine == "aarch64" or sys_platform == "linux" and platform_machine == "x86_64") and extra == "all""#;

    #[test]
    fn markers() {
        let (w, l, m) = (MarkerEnv::WINDOWS, MarkerEnv::LINUX, MarkerEnv::MAC);
        let ex = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Extras (onnxruntime-gpu).
        assert!(marker_holds(r#"extra == "cuda""#, &w, &ex(&["cuda", "cudnn"])));
        assert!(!marker_holds(r#"extra == "quantization""#, &w, &ex(&["cuda", "cudnn"])));
        assert!(!marker_holds(r#"extra == "cuda""#, &w, &[]));
        assert!(marker_holds("", &w, &[]));
        // Platform (torch): != is not a substring match on "Windows".
        assert!(!marker_holds(r#"platform_system != "Windows""#, &w, &[]));
        assert!(marker_holds(r#"platform_system != "Windows""#, &l, &[]));
        assert!(marker_holds(r#"platform_system == "Linux""#, &l, &[]) && !marker_holds(r#"platform_system == "Linux""#, &w, &[]));
        // Single quotes; python_version compares as a version.
        assert!(marker_holds(r#"platform_system == 'Linux' and python_version < "3.15""#, &l, &[]));
        assert!(!marker_holds(r#"platform_system == "Linux" and python_version < "3.13""#, &l, &[]));
        assert!(marker_holds("python_version >= '3.9'", &w, &[]));
        // Parentheses, or, platform_machine (cuda-toolkit).
        assert!(marker_holds(TOOLKIT, &w, &ex(&["all"])) && !marker_holds(TOOLKIT, &w, &[]));
        assert!(!marker_holds(TOOLKIT, &m, &ex(&["all"])));
        assert!(!marker_holds(TOOLKIT_LINUX_ONLY, &w, &ex(&["all"])) && marker_holds(TOOLKIT_LINUX_ONLY, &l, &ex(&["all"])));
        assert!(marker_holds(r#"os_name == "nt" and sys_platform == "win32""#, &w, &[]));
        assert!(marker_holds(r#""arm" in platform_machine"#, &m, &[]) && marker_holds(r#"'arm' not in platform_machine"#, &w, &[]));
        // Unreadable: not met.
        assert!(!marker_holds(r#"platform_system == "Windows" and"#, &w, &[]));
        assert!(!marker_holds(r#"weird_var == "x""#, &w, &[]));
    }

    type Fake<'a> = &'a [(&'a str, &'a [(&'a str, &'a [&'a str])])];
    type Releases = Vec<(String, Vec<String>)>;

    /// A fake PyPI: name → [(version, requires_dist)].
    fn pypi(pkgs: Fake) -> impl FnMut(&str) -> Result<Value> {
        let pkgs: Vec<(String, Releases)> = pkgs
            .iter()
            .map(|(n, vs)| (n.to_string(), vs.iter().map(|(v, r)| (v.to_string(), r.iter().map(|s| s.to_string()).collect())).collect()))
            .collect();
        move |url: &str| {
            let path = url.strip_prefix("https://pypi.org/pypi/").unwrap().strip_suffix("/json").unwrap();
            let (name, ver) = path.split_once('/').map_or((path, None), |(n, v)| (n, Some(v)));
            let (_, vs) = pkgs.iter().find(|(n, _)| n == name).ok_or_else(|| anyhow!("404 {name}"))?;
            Ok(match ver {
                Some(v) => serde_json::json!({ "info": { "requires_dist": vs.iter().find(|(x, _)| x == v).unwrap().1 } }),
                None => {
                    let rel: serde_json::Map<String, Value> = vs
                        .iter()
                        .map(|(v, _)| {
                            let f = format!("{name}-{v}-py3-none-{}_x86_64.whl", plat_wheel_tag());
                            (v.clone(), serde_json::json!([{ "filename": f, "url": format!("https://x/{f}"), "size": 1 }]))
                        })
                        .collect();
                    serde_json::json!({ "releases": rel })
                }
            })
        }
    }

    fn picks(w: &[Wheel]) -> Vec<String> {
        let mut v: Vec<String> = w.iter().map(|w| format!("{} {}", w.name, w.version)).collect();
        v.sort();
        v
    }

    const ORT: &[&str] = &[
        "numpy>=1.21.6",
        "nvidia-cuda-nvrtc~=13.0; extra == \"cuda\"",
        "nvidia-cudnn-cu13~=9.0; extra == \"cudnn\"",
        "nvidia-nccl-cu13==2.30.7; platform_system == \"Linux\"",
        "nvidia-quant~=1.0; extra == \"quantization\"",
    ];

    #[test]
    fn every_specifier_counts_not_just_the_first_seen() {
        // cudnn → cublas → nvrtc with no version: ONNX Runtime's own ~=13.0 must still hold.
        let mut f = pypi(&[
            ("onnxruntime-gpu", &[("1.32.0", ORT)]),
            ("nvidia-cudnn-cu13", &[("9.28.1.4", &["nvidia-cublas"]), ("10.0", &[])]),
            ("nvidia-cublas", &[("13.10.1.6", &["nvidia-cuda-nvrtc"])]),
            ("nvidia-cuda-nvrtc", &[("13.0.88", &[]), ("14.0.1", &[])]),
        ]);
        let (w, notes) = resolve("onnxruntime-gpu", &["cuda", "cudnn"], &MarkerEnv::WINDOWS, &mut f).unwrap();
        assert_eq!(
            picks(&w),
            ["nvidia-cublas 13.10.1.6", "nvidia-cuda-nvrtc 13.0.88", "nvidia-cudnn-cu13 9.28.1.4", "onnxruntime-gpu 1.32.0"]
        );
        assert!(notes.is_empty());
    }

    #[test]
    fn a_deeper_constraint_tightens_an_earlier_pick() {
        let mut f = pypi(&[
            ("onnxruntime-gpu", &[("1.32.0", ORT)]),
            ("nvidia-cudnn-cu13", &[("9.28.1.4", &["nvidia-cublas"])]),
            ("nvidia-cublas", &[("13.10.1.6", &["nvidia-cuda-nvrtc<13.0.50"])]),
            ("nvidia-cuda-nvrtc", &[("13.0.10", &[]), ("13.0.88", &[]), ("14.0.1", &[])]),
        ]);
        let (w, notes) = resolve("onnxruntime-gpu", &["cuda", "cudnn"], &MarkerEnv::WINDOWS, &mut f).unwrap();
        assert!(picks(&w).contains(&"nvidia-cuda-nvrtc 13.0.10".to_string()));
        assert!(notes.is_empty());
    }

    #[test]
    fn conflicting_constraints_prefer_the_nearest_parent() {
        let mut f = pypi(&[
            ("onnxruntime-gpu", &[("1.32.0", ORT)]),
            ("nvidia-cudnn-cu13", &[("9.28.1.4", &["nvidia-cublas"])]),
            ("nvidia-cublas", &[("13.10.1.6", &["nvidia-cuda-nvrtc>=14"])]),
            ("nvidia-cuda-nvrtc", &[("13.0.88", &[]), ("14.0.1", &[])]),
        ]);
        let (w, notes) = resolve("onnxruntime-gpu", &["cuda", "cudnn"], &MarkerEnv::WINDOWS, &mut f).unwrap();
        assert!(picks(&w).contains(&"nvidia-cuda-nvrtc 13.0.88".to_string()));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("onnxruntime-gpu") && notes[0].contains("~=13.0"), "{notes:?}");
    }

    #[test]
    fn linux_only_and_unrequested_extras_are_skipped() {
        // nvidia-nccl-cu13 (Linux only) and nvidia-quant (extra "quantization") aren't in this
        // fake PyPI: asking for them would fail.
        let mut f = pypi(&[
            ("onnxruntime-gpu", &[("1.32.0", ORT)]),
            ("nvidia-cudnn-cu13", &[("9.28.1.4", &[])]),
            ("nvidia-cuda-nvrtc", &[("13.0.88", &[])]),
        ]);
        let (w, _) = resolve("onnxruntime-gpu", &["cuda", "cudnn"], &MarkerEnv::WINDOWS, &mut f).unwrap();
        assert_eq!(w.len(), 3);
    }

    #[test]
    fn osxexperts_page() {
        let page = r#"<a href="https://www.osxexperts.net/ffmpeg902arm.zip" class="btn">Download ffmpeg 9.0.2 (Apple Silicon)</a>
            <p><br>SHA256 checksum of FFmpeg file : 6deb2860c3dc0c08e0f96bab119196c024103046fa3cc7ef72e3a77797d8553c<br>Source used to compile : <a href="https://github.com/FFmpeg/FFmpeg/tree/release/6.1">here</a></p>
            <a href="https://www.osxexperts.net/ffmpeg80intel.zip">Download ffmpeg 8.0 (Intel)</a>
            <p><br>SHA256 checksum of FFmpeg file: df3f1e3facdc1ae0ad0bd898cdfb072fbc9641bf47b11f172844525a05db8d11<br></p>
            <a href="https://www.osxexperts.net/ffprobe902arm.zip">Download ffprobe 9.0.2 (Apple Silicon)</a>
            <p><br>Source used : <a href="x">here</a></p>
            <a href="https://www.osxexperts.net/ffmpeg81arm.zip">Download ffmpeg 8.1 (Apple Silicon)</a>"#;
        assert_eq!(osxexperts_newest(page).unwrap(), ("9.0.2".to_string(), "902".to_string()));
        assert_eq!(
            osxexperts_checksum(page, "ffmpeg902arm.zip").as_deref(),
            Some("6deb2860c3dc0c08e0f96bab119196c024103046fa3cc7ef72e3a77797d8553c")
        );
        // No checksum before the next download: none (not the Intel build's).
        assert_eq!(osxexperts_checksum(page, "ffprobe902arm.zip"), None);
    }

    #[test]
    fn recover_swaps_in_a_finished_stage_and_clears_strays() {
        // Its own folder and a fake lock: no process-wide env var, no OS lock shared with other test threads.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let write = |d: &Path, v: &str| {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("a.bin"), v).unwrap();
            let meta = Installed { version: v.into(), detail: String::new(), files: vec!["a.bin".into()] };
            std::fs::write(d.join("component.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        };
        let held = std::cell::Cell::new(false);
        let lock = |id: &str| (id != MODEL || !held.get()).then(|| Box::new(()) as Box<dyn std::any::Any>);
        let (target, _, stage) = folders_in(root, MODEL);
        write(&target, "1");
        write(&stage, "2");
        std::fs::write(root.join("x.whl.part"), "").unwrap();
        // Reading what's installed is read-only: the stage stays until recovery runs.
        assert_eq!(complete(&target).unwrap().version, "1");
        assert!(stage.exists());
        // While someone holds the lock, recovery leaves it alone.
        held.set(true);
        recover_all_in(root, lock);
        assert_eq!(complete(&target).unwrap().version, "1");
        held.set(false);
        recover_all_in(root, lock);
        assert_eq!(complete(&target).unwrap().version, "2");
        assert!(!stage.exists() && !root.join("x.whl.part").exists());
        // An unfinished stage (no component.json) is just removed.
        std::fs::create_dir_all(&stage).unwrap();
        recover_all_in(root, lock);
        assert!(!stage.exists());
    }

    /// The real lock: a second taker is refused while the first holds it.
    #[test]
    fn lock_is_exclusive() {
        let tmp = tempfile::tempdir().unwrap();
        let first = lock_in(tmp.path(), MODEL).unwrap();
        assert!(first.is_some());
        assert!(lock_in(tmp.path(), MODEL).unwrap().is_none());
    }
}

/// Installing from a local fake site (`testkit::downloads`), each test in its own folder: stalls,
/// Cancel, offline, a full disk, picking rows, reinstall and remove (J12-01/03/11/14, J1-05).
#[cfg(test)]
mod install_tests {
    use super::*;
    use crate::testkit::downloads::{OFFLINE, Serve, Site, write_feed};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    fn rows(site_rows: &[serde_json::Value]) -> (tempfile::TempDir, Vec<Status>) {
        let d = tempfile::tempdir().unwrap();
        let feed = d.path().join("feed.json");
        write_feed(&feed, site_rows);
        let r = feed_rows(&feed);
        (d, r)
    }

    /// The stall timeout is generous: a download that never stalls must not be called stalled because
    /// the machine was busy for a second (the full suite runs beside builds and other test processes).
    /// Only the stall test shortens it.
    fn ctl(root: &Path) -> Ctl {
        Ctl { cancel: Default::default(), stall: Duration::from_secs(60), root: root.to_path_buf(), free: Some(u64::MAX) }
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A GitHub `releases/latest` answer for cloudflared with these (name, url, bytes) assets.
    fn release(assets: &[(&str, String, &[u8])]) -> Value {
        use sha2::Digest;
        let list: Vec<Value> = assets
            .iter()
            .map(|(name, url, body)| {
                let sha: String = sha2::Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
                serde_json::json!({ "name": name, "browser_download_url": url, "size": body.len(), "digest": format!("sha256:{sha}") })
            })
            .collect();
        serde_json::json!({ "tag_name": "2026.11.2", "assets": list })
    }

    /// A .tgz holding `./cloudflared` (ustar, as Cloudflare packs the Mac builds).
    fn tgz(program: &[u8]) -> Vec<u8> {
        let mut h = [0u8; 512];
        h[..13].copy_from_slice(b"./cloudflared");
        h[100..108].copy_from_slice(b"0000755\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        h[124..136].copy_from_slice(format!("{:011o}\0", program.len()).as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut tar = h.to_vec();
        tar.extend(program);
        tar.resize(512 + program.len().div_ceil(512) * 512 + 1024, 0);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap()
    }

    fn cloudflared_status(plan: Plan, ver: String, size: u64) -> Status {
        let mut s = Status::row(CLOUDFLARED, "cloudflared", "test", WITHOUT_CLOUDFLARED);
        s.offer(ver, size, plan);
        s
    }

    #[test]
    fn cloudflared_picks_this_computers_build_and_needs_a_checksum() {
        let rel = release(&[
            ("cloudflared-darwin-arm64.tgz", "https://x/mac-arm".into(), b"a"),
            ("cloudflared-darwin-amd64.tgz", "https://x/mac-x64".into(), b"b"),
            ("cloudflared-linux-amd64", "https://x/linux".into(), b"c"),
            ("cloudflared-linux-arm64", "https://x/linux-arm".into(), b"d"),
            ("cloudflared-windows-amd64.exe", "https://x/win".into(), b"e"),
        ]);
        let pick = |os, arch| match cloudflared_plan(&rel, os, arch).unwrap() {
            (v, Plan::Zips { zips, keep }, _) => (v, zips[0].url.clone(), keep[0].to_string(), zips[0].sha256.clone().unwrap().len()),
            (v, Plan::Files(f), _) => (v, f[0].0.clone(), f[0].1.clone(), f[0].2.clone().unwrap().len()),
            _ => panic!(),
        };
        assert_eq!(pick("macos", "aarch64"), ("2026.11.2".into(), "https://x/mac-arm".into(), "cloudflared".into(), 64));
        assert_eq!(pick("macos", "x86_64").1, "https://x/mac-x64");
        assert_eq!(pick("linux", "x86_64").1, "https://x/linux");
        assert_eq!(pick("linux", "aarch64").1, "https://x/linux-arm");
        assert_eq!(pick("windows", "x86_64"), ("2026.11.2".into(), "https://x/win".into(), "cloudflared.exe".into(), 64));
        assert_eq!(pick("windows", "aarch64").1, "https://x/win", "Windows on Arm runs the x64 build");
        assert!(cloudflared_plan(&rel, "freebsd", "x86_64").is_err());
        // No published checksum, no install.
        let mut bare = rel.clone();
        bare["assets"][0]["digest"] = Value::Null;
        assert!(format!("{:#}", cloudflared_plan(&bare, "macos", "aarch64").unwrap_err()).contains("checksum"));
        assert!(cloudflared_plan(&serde_json::json!({ "tag_name": "x", "assets": [] }), "macos", "aarch64").is_err());
    }

    #[test]
    fn cloudflared_installs_from_its_tgz_or_as_the_program_itself_checked() {
        let site = Site::start();
        let program = b"#!/bin/sh\necho cloudflared\n".to_vec();
        let packed = tgz(&program);
        site.put("/mac.tgz", packed.clone(), Serve::Fast);
        site.put("/linux", program.clone(), Serve::Fast);
        for (os, arch, asset, path, body) in [
            ("macos", "aarch64", "cloudflared-darwin-arm64.tgz", "/mac.tgz", &packed),
            ("linux", "x86_64", "cloudflared-linux-amd64", "/linux", &program),
        ] {
            let rel = release(&[(asset, site.url(path), body)]);
            let (ver, plan, size) = cloudflared_plan(&rel, os, arch).unwrap();
            let d = tempfile::tempdir().unwrap();
            let r = install_with(&[cloudflared_status(plan, ver, size)], Some(&ids(&[CLOUDFLARED])), &ctl(d.path()), &mut |_, _, _, _| {});
            assert!(r.problems.is_empty(), "{asset}: {:?}", r.problems.iter().map(|p| &p.1.detail).collect::<Vec<_>>());
            let i = installed_in(d.path(), CLOUDFLARED).unwrap();
            assert_eq!(i.version, "2026.11.2");
            assert_eq!(i.files, ["cloudflared"], "{asset}: only the program is kept");
            let exe = d.path().join(CLOUDFLARED).join("cloudflared");
            assert_eq!(std::fs::read(&exe).unwrap(), program);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o111, 0o111, "{asset}: runnable");
            }
        }
        // A download that doesn't match GitHub's checksum is refused and leaves nothing.
        let rel = release(&[("cloudflared-linux-amd64", site.url("/linux"), b"something else")]);
        let (ver, plan, size) = cloudflared_plan(&rel, "linux", "x86_64").unwrap();
        let d = tempfile::tempdir().unwrap();
        let r = install_with(&[cloudflared_status(plan, ver, size)], Some(&ids(&[CLOUDFLARED])), &ctl(d.path()), &mut |_, _, _, _| {});
        assert!(r.problems[0].1.detail.contains("checksum"), "{:?}", r.problems[0].1);
        assert!(installed_in(d.path(), CLOUDFLARED).is_none());
    }

    #[test]
    fn a_stalled_download_stops_with_a_plain_sentence_and_leaves_nothing() {
        let site = Site::start();
        let row = site.component("stall", "Stalling", "1", &[("big.bin", vec![7u8; 1 << 20], Serve::Stall { after: 1000 })]);
        let (d, rows) = rows(&[row]);
        let started = Instant::now();
        let c = Ctl { stall: Duration::from_secs(1), ..ctl(d.path()) };
        let r = install_with(&rows, Some(&ids(&["stall"])), &c, &mut |_, _, _, _| {});
        assert!(started.elapsed() < Duration::from_secs(10), "gave up after the stall timeout, not never");
        let (id, p) = &r.problems[0];
        assert_eq!((id.as_str(), p.kind), ("stall", "stalled"));
        assert_eq!(p.sentence, "The download stopped: no data arrived for a while.");
        assert!(p.todo.contains("Try again") && p.todo.contains("still works"), "{}", p.todo);
        assert!(installed_in(d.path(), "stall").is_none() && !d.path().join("stall.new").exists());
    }

    #[test]
    fn place_names_install_as_an_index_with_the_attribution_and_nothing_else() {
        let site = Site::start();
        let (cities, admin1, countries) = crate::places::tests::fixture();
        let row = site.component(
            crate::places::COMPONENT,
            "Place names",
            "GeoNames 2026-11-28",
            &[
                ("cities1000.txt", cities.into_bytes(), Serve::Fast),
                ("admin1CodesASCII.txt", admin1.into_bytes(), Serve::Fast),
                ("countryInfo.txt", countries.into_bytes(), Serve::Fast),
            ],
        );
        let (d, list) = rows(&[row]);
        let r = install_with(&list, None, &ctl(d.path()), &mut |_, _, _, _| {});
        assert!(r.problems.is_empty(), "{:?}", r.problems.iter().map(|p| &p.1.sentence).collect::<Vec<_>>());
        let i = installed_in(d.path(), crate::places::COMPONENT).unwrap();
        assert_eq!(i.files, ["ATTRIBUTION.txt", crate::places::index::FILE]);
        let dir = d.path().join(crate::places::COMPONENT);
        assert!(!dir.join("cities1000.txt").exists(), "the downloads are gone once indexed");
        let g = crate::places::index::Gazetteer::load(&dir.join(crate::places::index::FILE)).unwrap();
        assert_eq!(g.nearest([-33.8915, 151.2767], 30.0).unwrap().name, "Bondi Beach");
        // A file that isn't GeoNames' is refused and leaves nothing installed.
        let bad =
            site.component("place-names", "Place names", "2", &[("cities1000.txt", b"<html>captive portal</html>".to_vec(), Serve::Fast)]);
        let (d2, list) = rows(&[bad]);
        let r = install_with(&list, None, &ctl(d2.path()), &mut |_, _, _, _| {});
        assert_eq!(r.problems.len(), 1);
        assert!(installed_in(d2.path(), crate::places::COMPONENT).is_none());
    }

    #[test]
    fn cancel_stops_at_once_and_keeps_the_working_copy() {
        let site = Site::start();
        let v1 = site.component("slow", "Slow", "1", &[("a.bin", vec![1u8; 2000], Serve::Fast)]);
        let (d, first) = rows(&[v1]);
        let c = ctl(d.path());
        assert!(install_with(&first, None, &c, &mut |_, _, _, _| {}).problems.is_empty());
        assert_eq!(installed_in(d.path(), "slow").unwrap().version, "1");
        // Version 2 trickles in; Cancel once the first bytes arrive.
        let every = Duration::from_millis(50);
        let v2 = site.component("slow", "Slow", "2", &[("a.bin", vec![2u8; 200_000], Serve::Slow { chunk: 1000, every })]);
        let (_d2, second) = rows(&[v2]);
        let cancel = c.cancel.clone();
        let started = Instant::now();
        let r = install_with(&second, Some(&ids(&["slow"])), &c, &mut |_, got, _, _| {
            if got > 0 {
                cancel.store(true, Ordering::SeqCst);
            }
        });
        assert!(started.elapsed() < Duration::from_secs(3), "stopped promptly");
        assert_eq!(r.problems[0].1.kind, "cancelled");
        assert_eq!(installed_in(d.path(), "slow").unwrap().version, "1", "the working copy is untouched");
        assert!(!d.path().join("slow.new").exists());
    }

    #[test]
    fn offline_checks_say_so_in_one_sentence_with_the_detail_behind() {
        let row = serde_json::json!({ "id": "far", "title": "Far away", "purpose": "p", "check": format!("{OFFLINE}/far.json") });
        let (_d, rows) = rows(&[row]);
        let s = &rows[0];
        assert_eq!(s.action, "error");
        assert_eq!(s.note.as_deref(), Some("Couldn't reach the download site."));
        let p = s.problem.as_ref().unwrap();
        assert_eq!(p.kind, "offline");
        assert!(p.detail.contains("127.0.0.1:1"), "the raw error is kept for Details: {}", p.detail);
        assert!(!s.note.as_deref().unwrap().contains("http"), "no URLs in the sentence");
    }

    #[test]
    fn no_room_is_refused_before_anything_downloads() {
        let site = Site::start();
        let row = site.component("big", "Big", "1", &[("a.bin", vec![0u8; 50_000], Serve::Fast)]);
        let (d, rows) = rows(&[row]);
        let c = Ctl { free: Some(1_000_000), ..ctl(d.path()) };
        let r = install_with(&rows, None, &c, &mut |_, _, _, _| {});
        let p = &r.problems[0].1;
        assert_eq!(p.kind, "space");
        assert!(p.sentence.contains("need") && p.sentence.contains("MB"), "{}", p.sentence);
        assert_eq!(site.hits("/big/a.bin"), 0, "nothing was downloaded");
        assert!(r.installed.is_empty());
    }

    #[test]
    fn only_the_picked_rows_install_and_a_picked_current_one_reinstalls() {
        let site = Site::start();
        let a = site.component("a", "A", "1", &[("a.bin", b"aaaa".to_vec(), Serve::Fast)]);
        let b = site.component("b", "B", "1", &[("b.bin", b"bbbb".to_vec(), Serve::Fast)]);
        let (d, rows) = rows(&[a, b]);
        let c = ctl(d.path());
        let r = install_with(&rows, Some(&ids(&["a"])), &c, &mut |_, _, _, _| {});
        assert_eq!(r.installed, ids(&["a"]));
        assert!(installed_in(d.path(), "a").is_some() && installed_in(d.path(), "b").is_none());
        // A damaged file that still counts as complete: Reinstall downloads it again.
        std::fs::write(d.path().join("a").join("a.bin"), b"junk").unwrap();
        let r = install_with(&rows, Some(&ids(&["a"])), &c, &mut |_, _, _, _| {});
        assert_eq!(r.installed, ids(&["a"]));
        assert_eq!(site.hits("/a/a.bin"), 2);
        assert_eq!(std::fs::read(d.path().join("a").join("a.bin")).unwrap(), b"aaaa");
    }

    #[test]
    fn a_component_that_needs_another_says_which() {
        let site = Site::start();
        let mut faces = site.component("faces", "Face models", "1", &[("f.bin", b"f".to_vec(), Serve::Fast)]);
        faces["needs"] = "runtime".into();
        let runtime = site.component("runtime", "AI runtime", "1", &[("r.bin", b"r".to_vec(), Serve::Fast)]);
        let (d, rows) = rows(&[runtime, faces]);
        let c = ctl(d.path());
        let r = install_with(&rows, Some(&ids(&["faces"])), &c, &mut |_, _, _, _| {});
        assert_eq!(r.problems[0].1.sentence, "Face models needs the AI runtime.");
        assert_eq!(site.hits("/faces/f.bin"), 0);
        // Picked together, the runtime comes first and both install.
        let r = install_with(&rows, Some(&ids(&["runtime", "faces"])), &c, &mut |_, _, _, _| {});
        assert_eq!(r.installed, ids(&["runtime", "faces"]));
    }

    #[test]
    fn remove_takes_every_copy_away() {
        let tmp = tempfile::tempdir().unwrap();
        let (target, old, stage) = folders_in(tmp.path(), FFMPEG);
        for d in [&target, &old, &stage] {
            std::fs::create_dir_all(d).unwrap();
        }
        remove_in(tmp.path(), FFMPEG).unwrap();
        assert!(!target.exists() && !old.exists() && !stage.exists());
        assert!(remove_in(tmp.path(), "not-a-component").is_err());
    }

    /// J12-19: an interrupted lens-profile install is finished at the next start like the others.
    #[test]
    fn recovery_covers_every_component() {
        let tmp = tempfile::tempdir().unwrap();
        for id in ALL {
            let (_, _, stage) = folders_in(tmp.path(), id);
            std::fs::create_dir_all(&stage).unwrap();
            std::fs::write(stage.join("x"), "1").unwrap();
            let meta = Installed { version: "2".into(), detail: String::new(), files: vec!["x".into()] };
            std::fs::write(stage.join("component.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        }
        recover_all_in(tmp.path(), |_| Some(Box::new(()) as Box<dyn std::any::Any>));
        for id in ALL {
            assert_eq!(installed_in(tmp.path(), id).map(|i| i.version).as_deref(), Some("2"), "{id}");
        }
    }

    #[test]
    fn problems_by_cause() {
        let full: anyhow::Error = std::io::Error::from(std::io::ErrorKind::StorageFull).into();
        assert_eq!(Problem::of(&full, false).kind, "space");
        let denied: anyhow::Error = std::io::Error::from(std::io::ErrorKind::PermissionDenied).into();
        assert_eq!(Problem::of(&denied, false).kind, "denied");
        let damaged = anyhow!("https://x didn't match its published checksum (damaged or tampered download)");
        assert_eq!(Problem::of(&damaged, false).kind, "damaged");
        let stalled: anyhow::Error = std::io::Error::other(Stopped::Stalled).into();
        assert_eq!(Problem::of(&stalled.context("GET x"), false).kind, "stalled");
    }
}
