//! Where errors go, and getting them to the developer (stream ONBOARD, J12-04/05).
//!
//! * A log file on every OS (stderr: every `tracing` event, `eprintln!` and panic message), 4 MB with one rotated copy:
//!   macOS `~/Library/Logs/Shotseer` (Console.app lists it), Windows `%LOCALAPPDATA%\shotseer\logs`,
//!   Linux `~/.local/state/shotseer/logs`. `SHOTSEER_LOG_DIR` overrides; a test instance logs beside
//!   its scratch settings.
//! * A panic writes a crash report next to the log; the next start offers to report it.
//! * *Report a Problem…*: a GitHub issue prefilled with the version, OS and the end of the log, shown
//!   to the user to read and edit first, opened in their browser. Nothing is ever sent by Shotseer.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! logging_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            logging::problem_report,
            logging::open_problem_report,
            logging::show_logs,
            logging::show_data_folder,
            logging::crash_seen,
        ] $($rest)*)
    };
}
pub(crate) use logging_commands;

/// Biggest the log grows before it's rotated (one old copy kept: `Shotseer.1.log`).
pub(crate) const LOG_MAX: u64 = 4 << 20;
/// Crash reports kept (oldest removed first).
const CRASHES_KEPT: usize = 5;

pub(crate) fn log_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("SHOTSEER_LOG_DIR") {
        return Some(PathBuf::from(d));
    }
    if std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() {
        return Settings::path().parent().map(|p| p.join("logs"));
    }
    #[cfg(target_os = "macos")]
    return dirs::home_dir().map(|h| h.join("Library/Logs/Shotseer"));
    #[cfg(windows)]
    return dirs::data_local_dir().map(|d| d.join("shotseer").join("logs"));
    #[cfg(not(any(windows, target_os = "macos")))]
    return dirs::state_dir().or_else(dirs::data_local_dir).map(|d| d.join("shotseer").join("logs"));
}

pub(crate) fn log_file() -> Option<PathBuf> {
    log_dir().map(|d| d.join("Shotseer.log"))
}

/// Open `<dir>/Shotseer.log` for appending, first moving a full one to `Shotseer.1.log`.
pub(crate) fn open_log(dir: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let log = dir.join("Shotseer.log");
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > LOG_MAX) {
        std::fs::rename(&log, dir.join("Shotseer.1.log"))?;
    }
    std::fs::OpenOptions::new().create(true).append(true).open(log)
}

/// An app opened from Finder, the Start menu or at login has nowhere to print: send stderr (every
/// `eprintln!`, panics) to the log file. Left alone when stderr already goes somewhere: a terminal
/// (a developer running it), or a file or pipe someone gave it (the UI test).
pub(crate) fn start_log() {
    init_tracing();
    let Some(f) = log_dir().and_then(|d| open_log(&d).ok()) else { return };
    if !redirect_stderr(f) {
        return;
    }
    tracing::info!("--- Shotseer {} started {} on {}", env!("CARGO_PKG_VERSION"), chrono::Local::now().to_rfc3339(), os_description());
}

/// The library's and the app's `tracing` events go to stderr (so into the log file once [`start_log`] has
/// redirected it), one line each with the time and level. `SHOTSEER_LOG=debug|info|warn|error|off`
/// chooses how much (info by default).
fn init_tracing() {
    let level = std::env::var("SHOTSEER_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(tracing_subscriber::filter::LevelFilter::INFO);
    let _ = tracing::subscriber::set_global_default(log_lines(std::io::stderr, level));
}

/// One plain line per event (time, level, message) to `w`, up to `level`.
fn log_lines<W>(w: W, level: tracing_subscriber::filter::LevelFilter) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt().with_writer(w).with_ansi(false).with_target(false).with_max_level(level).finish()
}

#[cfg(unix)]
fn redirect_stderr(f: std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: fstat / isatty / dup2 on the process's own stderr.
    unsafe {
        if libc::isatty(2) == 1 {
            return false;
        }
        let mut st: libc::stat = std::mem::zeroed();
        // Somewhere real already (a regular file or a pipe): keep it. /dev/null (Finder, launchd) or nothing: ours.
        if libc::fstat(2, &mut st) == 0 && matches!(st.st_mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFIFO | libc::S_IFSOCK) {
            return false;
        }
        libc::dup2(f.as_raw_fd(), 2);
    }
    true
}

#[cfg(windows)]
fn redirect_stderr(f: std::fs::File) -> bool {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, SetStdHandle};
    // SAFETY: the process's own standard handles. Rust's stderr asks for the handle at every write.
    unsafe {
        let cur = GetStdHandle(STD_ERROR_HANDLE);
        let mut mode = 0u32;
        // A console (a debug build, or run from a terminal): keep printing there.
        if !cur.is_null() && cur != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE && GetConsoleMode(cur, &mut mode) != 0 {
            return false;
        }
        SetStdHandle(STD_ERROR_HANDLE, f.into_raw_handle().cast()) != 0
    }
}

// ---------- crash reports ----------

/// A panic anywhere writes `crash-<time>.txt` beside the log (version, OS, the message, where, a
/// backtrace and the log's last lines); the panic message itself still goes to the log.
pub(crate) fn install_crash_handler() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        prev(info);
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        if let Some(d) = log_dir() {
            let _ = write_crash_report(&d, &format!("Panic in thread '{thread}' at {at}: {msg}\n\n{bt}"));
        }
    }));
}

/// Write a crash report into `dir` and keep only the newest few. Returns its path.
pub(crate) fn write_crash_report(dir: &Path, what: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let now = chrono::Local::now();
    let p = dir.join(format!("crash-{}.txt", now.format("%Y%m%d-%H%M%S%.3f")));
    let tail = log_tail(&dir.join("Shotseer.log"), 40);
    let body = format!(
        "Shotseer {} crash report\nTime: {}\nOS: {}\n\n{what}\n\n--- last log lines ---\n{tail}\n",
        env!("CARGO_PKG_VERSION"),
        now.to_rfc3339(),
        os_description()
    );
    std::fs::write(&p, redact(&body))?;
    let mut all = crash_reports(dir);
    while all.len() > CRASHES_KEPT {
        let _ = std::fs::remove_file(all.remove(0));
    }
    Ok(p)
}

/// Crash reports in `dir`, oldest first.
fn crash_reports(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("crash-") && n.to_string_lossy().ends_with(".txt")))
        .collect();
    v.sort();
    v
}

/// The newest crash report the user hasn't been told about.
pub(crate) fn unseen_crash() -> Option<PathBuf> {
    unseen_crash_in(&log_dir()?)
}

fn unseen_crash_in(dir: &Path) -> Option<PathBuf> {
    let last = crash_reports(dir).pop()?;
    let seen = std::fs::read_to_string(dir.join("crash-seen")).unwrap_or_default();
    (seen.trim() != last.file_name()?.to_string_lossy()).then_some(last)
}

/// The user has seen (reported or dismissed) the newest crash report.
#[tauri::command]
#[specta::specta]
pub(crate) fn crash_seen() {
    if let Some(d) = log_dir() {
        mark_seen(&d);
    }
}

fn mark_seen(dir: &Path) {
    if let Some(last) = crash_reports(dir).pop().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) {
        let _ = std::fs::write(dir.join("crash-seen"), last);
    }
}

// ---------- what the report says ----------

/// The last `n` lines of a file ("" when there's none).
pub(crate) fn log_tail(p: &Path, n: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(p) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(64 << 10)));
    let mut b = vec![];
    let _ = f.read_to_end(&mut b);
    let s = String::from_utf8_lossy(&b);
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Take the user's home folder (and so their account name) out of a report: `~` instead.
pub(crate) fn redact(s: &str) -> String {
    redact_home(s, dirs::home_dir().as_deref())
}

fn redact_home(s: &str, home: Option<&Path>) -> String {
    let Some(h) = home.map(|h| h.display().to_string()).filter(|h| h.len() > 3) else { return s.to_string() };
    let mut out = s.replace(&h, "~");
    // Windows paths also appear with forward slashes, and in any case.
    let fwd = h.replace('\\', "/");
    if fwd != h {
        out = out.replace(&fwd, "~");
    }
    out
}

/// "macOS 15.3", "Windows 11 (build 26100)", "Debian GNU/Linux 12 (bookworm)".
pub(crate) fn os_description() -> String {
    static OS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    OS.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            let v = std::process::Command::new("sw_vers")
                .arg("-productVersion")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            format!("macOS {v} ({})", std::env::consts::ARCH)
        }
        #[cfg(windows)]
        {
            let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
            let build: u32 =
                k.as_ref().ok().and_then(|k| k.get_value::<String, _>("CurrentBuild").ok()).and_then(|b| b.parse().ok()).unwrap_or(0);
            let display = k.as_ref().ok().and_then(|k| k.get_value::<String, _>("DisplayVersion").ok()).unwrap_or_default();
            // ProductName still says "Windows 10" on 11: the build number tells them apart.
            let name = if build >= 22000 { "Windows 11" } else { "Windows 10" };
            format!("{name} {display} (build {build})").replace("  ", " ")
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            std::fs::read_to_string("/etc/os-release")
                .ok()
                .and_then(|s| s.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())))
                .unwrap_or_else(|| "Linux".into())
        }
    })
    .clone()
}

/// What *Report a Problem…* shows the user before anything leaves their computer.
#[derive(Serialize, specta::Type)]
pub(crate) struct ProblemReport {
    pub(crate) version: String,
    pub(crate) os: String,
    /// The components installed (versions only: nothing is checked online).
    pub(crate) components: String,
    /// The end of the log (and the newest crash report, if unseen), home folder taken out.
    pub(crate) logs: String,
    pub(crate) log_path: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn problem_report() -> ProblemReport {
    tauri::async_runtime::spawn_blocking(|| {
        let mut logs = log_file().map(|f| log_tail(&f, 60)).unwrap_or_default();
        if let Some(c) = unseen_crash() {
            logs = format!(
                "{}\n\n--- {} ---\n{}",
                logs,
                c.file_name().unwrap_or_default().to_string_lossy(),
                std::fs::read_to_string(&c).unwrap_or_default()
            );
        }
        let components = shotseer::components::ALL
            .iter()
            .filter_map(|id| shotseer::components::installed(id).map(|i| format!("{id}: {}", i.version)))
            .collect::<Vec<_>>()
            .join("\n");
        ProblemReport {
            version: env!("CARGO_PKG_VERSION").into(),
            os: os_description(),
            components: if components.is_empty() { "none downloaded".into() } else { components },
            logs: redact(&logs),
            log_path: log_file().map(|p| p.display().to_string()),
        }
    })
    .await
    .unwrap_or_else(|_| ProblemReport {
        version: env!("CARGO_PKG_VERSION").into(),
        os: os_description(),
        components: String::new(),
        logs: String::new(),
        log_path: None,
    })
}

/// Longest issue URL browsers and GitHub take comfortably.
const URL_MAX: usize = 7500;

/// The new-issue page of the bug report form, prefilled; the log is cut from the top to fit.
pub(crate) fn issue_url(what: &str, version: &str, os: &str, logs: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode as enc};
    let base = format!(
        "{}/issues/new?template=bug_report.yml&labels=bug&title={}&version={}&os-version={}&what={}",
        crate::update::FEED,
        enc(&format!("Problem: {}", what.lines().next().unwrap_or("").chars().take(80).collect::<String>()), NON_ALPHANUMERIC),
        enc(version, NON_ALPHANUMERIC),
        enc(os, NON_ALPHANUMERIC),
        enc(what, NON_ALPHANUMERIC),
    );
    let mut lines: Vec<&str> = logs.lines().collect();
    loop {
        let url = format!("{base}&logs={}", enc(&lines.join("\n"), NON_ALPHANUMERIC));
        if url.len() <= URL_MAX || lines.is_empty() {
            return url;
        }
        lines.remove(0);
    }
}

/// Open the prefilled issue in the user's browser (they submit it there, or not).
#[tauri::command]
#[specta::specta]
pub(crate) fn open_problem_report(app: AppHandle, what: String, logs: String) -> Res<()> {
    let url = issue_url(&what, env!("CARGO_PKG_VERSION"), &os_description(), &logs);
    crash_seen();
    if std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() {
        // The UI test checks the address without a browser opening (no network in tests).
        if let Some(d) = log_dir() {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join("last-report-url"), &url);
        }
        return Ok(());
    }
    app.opener().open_url(url, None::<&str>).map_err(err)
}

/// Show the log file in Finder / File Explorer (Help › Show Logs).
#[tauri::command]
#[specta::specta]
pub(crate) async fn show_logs(app: AppHandle) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let f = log_file().ok_or("Shotseer has no log folder on this computer.")?;
        if !f.exists() {
            std::fs::create_dir_all(f.parent().unwrap_or(Path::new("."))).map_err(err)?;
            std::fs::OpenOptions::new().create(true).append(true).open(&f).map_err(err)?;
        }
        app.opener().reveal_item_in_dir(&f).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Settings › Show data folder (J12-18): Shotseer's own data on this computer (downloaded
/// components, caches, logs), never the photos. The README lists what each folder holds.
#[tauri::command]
#[specta::specta]
pub(crate) async fn show_data_folder(app: AppHandle) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let d = shotseer::components::root();
        let d = d.parent().map(Path::to_path_buf).unwrap_or(d);
        std::fs::create_dir_all(&d).map_err(err)?;
        app.opener().open_path(d.display().to_string(), None::<&str>).map_err(err)
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    #[test]
    fn tracing_events_are_plain_log_lines() {
        #[derive(Clone, Default)]
        struct Buf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Buf::default();
        let w = buf.clone();
        tracing::subscriber::with_default(super::log_lines(move || w.clone(), tracing_subscriber::filter::LevelFilter::INFO), || {
            tracing::warn!("shotseer: local network: browse");
            tracing::debug!("not at info");
        });
        let out = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(out.lines().count(), 1, "{out}");
        assert!(out.contains(" WARN shotseer: local network: browse"), "{out}");
        assert!(!out.contains('\u{1b}'), "no colour codes in a log file: {out}");
    }

    use super::*;
    use std::io::Write;

    #[test]
    fn log_rotates_when_full() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        std::fs::write(dir.join("Shotseer.log"), vec![b'x'; (LOG_MAX + 1) as usize]).unwrap();
        open_log(dir).unwrap().write_all(b"new\n").unwrap();
        assert_eq!(std::fs::read(dir.join("Shotseer.log")).unwrap(), b"new\n");
        assert_eq!(std::fs::metadata(dir.join("Shotseer.1.log")).unwrap().len(), LOG_MAX + 1);
        open_log(dir).unwrap().write_all(b"more\n").unwrap();
        assert_eq!(std::fs::read(dir.join("Shotseer.log")).unwrap(), b"new\nmore\n");
    }

    /// J12-04: every OS has a log folder of its own (Windows had none).
    #[test]
    fn every_os_has_a_log_folder() {
        if std::env::var_os("SHOTSEER_LOG_DIR").is_some() || std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() {
            return; // overridden in this environment
        }
        let d = log_dir().expect("a log folder");
        let s = d.display().to_string();
        if cfg!(windows) {
            assert!(s.ends_with(r"shotseer\logs"), "{s}");
        } else if cfg!(target_os = "macos") {
            assert!(s.ends_with("Library/Logs/Shotseer"), "{s}");
        } else {
            assert!(s.ends_with("shotseer/logs"), "{s}");
        }
    }

    /// A crash leaves a report with what happened and the log's end; the next start offers it once.
    #[test]
    fn crash_reports_are_written_offered_once_and_pruned() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Shotseer.log"), "line one\nimport started\n").unwrap();
        assert_eq!(unseen_crash_in(d.path()), None);
        let p = write_crash_report(d.path(), "Panic in thread 'main' at src/x.rs:1: boom").unwrap();
        let body = std::fs::read_to_string(&p).unwrap();
        assert!(body.contains(env!("CARGO_PKG_VERSION")) && body.contains("boom") && body.contains("import started"), "{body}");
        assert_eq!(unseen_crash_in(d.path()), Some(p));
        mark_seen(d.path());
        assert_eq!(unseen_crash_in(d.path()), None, "offered once");
        for i in 0..8 {
            std::thread::sleep(Duration::from_millis(2));
            write_crash_report(d.path(), &format!("crash {i}")).unwrap();
        }
        assert_eq!(crash_reports(d.path()).len(), CRASHES_KEPT);
    }

    #[test]
    fn reports_never_carry_the_home_folder() {
        assert_eq!(redact_home("/Users/ana/Pictures/x.ARW failed", Some(Path::new("/Users/ana"))), "~/Pictures/x.ARW failed");
        assert_eq!(redact_home(r"C:\Users\ana\Pictures and C:/Users/ana/x", Some(Path::new(r"C:\Users\ana"))), r"~\Pictures and ~/x");
    }

    /// The issue opens the repository's bug form with the fields filled in, and fits in a URL.
    #[test]
    fn the_issue_is_prefilled_and_fits() {
        let logs = (0..5000).map(|i| format!("log line {i}")).collect::<Vec<_>>().join("\n");
        let u = issue_url("The import stopped\nat 40%", "0.1.5", "macOS 15.3", &logs);
        assert!(u.starts_with("https://github.com/isaacrowntree/shotseer/issues/new?template=bug_report.yml"), "{u}");
        assert!(u.contains("&version=0%2E1%2E5") && u.contains("&os-version=macOS%2015%2E3") && u.contains("&what=The%20import"));
        assert!(u.len() <= URL_MAX);
        assert!(u.contains("log%20line%204999"), "the newest lines are kept");
        assert!(!u.contains("log%20line%200%0A"), "the oldest are cut");
    }
}
