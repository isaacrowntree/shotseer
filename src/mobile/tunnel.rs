//! Tunnel mode (ADR 0025 addendum): the phone library through a Cloudflare Tunnel, for a phone
//! anywhere, with WARP on, or on a Wi-Fi that keeps its clients apart.
//!
//! - **The tunnel is the install's own**, made by the DNS broker (`POST /v1/tunnel`): named
//!   `siftshot-<install-id>`, remotely managed, its only ingress `http://127.0.0.1:<tunnel_port>`.
//!   Its public name is [`host`], one level under the zone and proxied, so Cloudflare's Universal
//!   SSL certificate (`*.<zone>`) covers it at the edge: no ACME in this mode.
//! - **The connector** is `cloudflared` (the `cloudflared` component, or one on PATH), run by
//!   [`Supervisor`] as a child while a tunnel mode is on: restarted with backoff when it stops,
//!   stopped with the phone library and when Siftshot quits. Its token comes from the broker and is
//!   kept in the OS keychain ([`TOKEN_NAME`]), so the tunnel comes up even when the broker can't be
//!   reached. The token goes to cloudflared in its environment (`TUNNEL_TOKEN`), never on the
//!   command line (where `ps` shows it) and never in a log: every line of cloudflared's that is
//!   logged has it blanked.
//! - **What it serves** is the same API with the same pairing, tokens and signed addresses, on a
//!   loopback-only plain HTTP listener (`server::serve_plain`) that answers only to the tunnel's
//!   name. The public name makes nothing public.

use anyhow::Result;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The keychain entry for the tunnel's connector token.
pub const TOKEN_NAME: &str = "phone library tunnel token";
/// The loopback port cloudflared forwards to (Settings `mobile.tunnel_port`).
pub const DEFAULT_PORT: u16 = 47823;

/// The tunnel's public name: `siftshot-<install-id>.<ZONE>`, one level under the zone (a proxied
/// `<id>.siftshot.<zone>` would have no edge certificate on Cloudflare's free plan).
pub fn host(install_id: &str) -> String {
    format!("siftshot-{install_id}.{}", super::ZONE)
}

/// What phones open in tunnel mode.
pub fn origin(install_id: &str) -> String {
    format!("https://{}", host(install_id))
}

/// How the connector is doing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The child is running now.
    pub running: bool,
    /// Connections to Cloudflare's edge it has registered (0: not reachable from outside yet).
    pub connections: u32,
    /// How many times it was started again after stopping.
    pub restarts: u32,
    /// Its last error line (the token blanked), or why it couldn't start.
    pub last_error: Option<String>,
}

/// How quickly a stopped connector is started again.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
    /// Running this long counts as healthy: the next wait starts from `first` again.
    pub healthy_after: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Backoff { first: Duration::from_secs(2), max: Duration::from_secs(120), healthy_after: Duration::from_secs(60) }
    }
}

struct Shared {
    stop: AtomicBool,
    child: Mutex<Option<Child>>,
    state: Mutex<State>,
    nap: (Mutex<()>, Condvar),
}

/// cloudflared as a supervised child. Dropping it stops the child.
pub struct Supervisor {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
    exe: PathBuf,
    token_hash: blake3::Hash,
    pidfile: Option<PathBuf>,
}

impl std::fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Supervisor").field("exe", &self.exe).finish_non_exhaustive()
    }
}

/// The command for `exe` with `token`: `cloudflared tunnel --no-autoupdate run`, the token in
/// `TUNNEL_TOKEN` (cloudflared reads it there), nothing on stdin or stdout, its log on stderr.
pub fn command(exe: &Path, token: &str) -> Command {
    let mut c = Command::new(exe);
    c.args(["tunnel", "--no-autoupdate", "--loglevel", "info", "run"])
        .env("TUNNEL_TOKEN", token)
        .env_remove("TUNNEL_ORIGIN_CERT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// `line` with every copy of `token` blanked.
pub fn redact(line: &str, token: &str) -> String {
    if token.len() < 8 { line.to_string() } else { line.replace(token, "[token]") }
}

/// What one line of cloudflared's log says, applied to `st`.
fn observe(st: &mut State, line: &str) {
    if line.contains("Registered tunnel connection") {
        st.connections += 1;
        st.last_error = None;
    } else if line.contains("Unregistered tunnel connection") || line.contains("Connection terminated") {
        st.connections = st.connections.saturating_sub(1);
    }
    if line.contains(" ERR ") || line.starts_with("ERR ") {
        st.last_error = Some(line.split(" ERR ").last().unwrap_or(line).trim().to_string());
    }
}

impl Supervisor {
    /// Start `exe` with `token` and keep it running until dropped. `pidfile`: where its process id
    /// is kept while it runs, so a copy left by a Siftshot that crashed is stopped next time
    /// ([`reap`]).
    pub fn start(exe: PathBuf, token: String, pidfile: Option<PathBuf>, backoff: Backoff) -> Supervisor {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            child: Mutex::new(None),
            state: Mutex::new(State::default()),
            nap: (Mutex::new(()), Condvar::new()),
        });
        let token_hash = blake3::hash(token.as_bytes());
        let (sh, e, pf) = (shared.clone(), exe.clone(), pidfile.clone());
        let thread =
            std::thread::Builder::new().name("cloudflared".into()).spawn(move || run(&sh, &e, &token, pf.as_deref(), backoff)).ok();
        Supervisor { shared, thread, exe, token_hash, pidfile }
    }

    /// Already running `exe` with `token`?
    pub fn runs(&self, exe: &Path, token: &str) -> bool {
        self.exe == exe && self.token_hash == blake3::hash(token.as_bytes())
    }

    pub fn state(&self) -> State {
        self.shared.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The child's process id while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.shared.child.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(Child::id)
    }

    /// Stop the child and the supervision; returns once both have.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(c) = self.shared.child.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            let _ = c.kill();
        }
        self.shared.nap.1.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if let Some(p) = &self.pidfile {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.halt();
    }
}

fn set(sh: &Shared, f: impl FnOnce(&mut State)) {
    f(&mut sh.state.lock().unwrap_or_else(|p| p.into_inner()));
}

/// The supervision loop: start, read the log, wait, back off, start again; until stopped.
fn run(sh: &Shared, exe: &Path, token: &str, pidfile: Option<&Path>, backoff: Backoff) {
    let mut wait = backoff.first;
    let mut first = true;
    while !sh.stop.load(Ordering::SeqCst) {
        if !first {
            set(sh, |s| s.restarts += 1);
        }
        first = false;
        let started = Instant::now();
        match command(exe, token).spawn() {
            Err(e) => set(sh, |s| {
                s.running = false;
                s.last_error = Some(format!("couldn't start cloudflared ({}): {e}", exe.display()));
            }),
            Ok(mut child) => {
                let stderr = child.stderr.take();
                if let Some(p) = pidfile {
                    let _ = std::fs::write(p, child.id().to_string());
                }
                *sh.child.lock().unwrap_or_else(|p| p.into_inner()) = Some(child);
                if sh.stop.load(Ordering::SeqCst) {
                    // Stopped between the spawn and storing the child: halt() didn't see it.
                    if let Some(c) = sh.child.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
                        let _ = c.kill();
                    }
                }
                set(sh, |s| {
                    s.running = true;
                    s.connections = 0;
                });
                tracing::info!("siftshot: phone library: cloudflared started ({})", exe.display());
                if let Some(err) = stderr {
                    for line in BufReader::new(err).lines() {
                        let Ok(line) = line else { break };
                        let line = redact(&line, token);
                        tracing::debug!("cloudflared: {line}");
                        set(sh, |s| observe(s, &line));
                    }
                }
                let status = sh.child.lock().unwrap_or_else(|p| p.into_inner()).take().map(|mut c| c.wait());
                if let Some(p) = pidfile {
                    let _ = std::fs::remove_file(p);
                }
                let how = match status {
                    Some(Ok(s)) => s.to_string(),
                    Some(Err(e)) => e.to_string(),
                    None => "gone".into(),
                };
                set(sh, |s| {
                    s.running = false;
                    s.connections = 0;
                    if !sh.stop.load(Ordering::SeqCst) {
                        let why = s.last_error.clone().map(|e| format!(": {e}")).unwrap_or_default();
                        s.last_error = Some(format!("cloudflared stopped ({how}){why}"));
                    }
                });
                if !sh.stop.load(Ordering::SeqCst) {
                    tracing::warn!("siftshot: phone library: cloudflared stopped ({how}); starting it again in {wait:?}");
                }
            }
        }
        if started.elapsed() >= backoff.healthy_after {
            wait = backoff.first;
        }
        // Wait (woken at once by stop), then try again with a longer wait next time.
        let g = sh.nap.0.lock().unwrap_or_else(|p| p.into_inner());
        let _ = sh.nap.1.wait_timeout_while(g, wait, |_| !sh.stop.load(Ordering::SeqCst));
        wait = (wait * 2).min(backoff.max);
    }
}

/// Stop a cloudflared left running by a Siftshot that ended without stopping it (its id in
/// `pidfile`), only if that process is still a cloudflared.
pub fn reap(pidfile: &Path) {
    let Some(pid) = std::fs::read_to_string(pidfile).ok().and_then(|s| s.trim().parse::<u32>().ok()) else { return };
    let _ = std::fs::remove_file(pidfile);
    #[cfg(unix)]
    {
        let name = Command::new("ps").args(["-o", "comm=", "-p", &pid.to_string()]).output().ok();
        let is_ours = name.is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim().rsplit('/').next() == Some("cloudflared"));
        if is_ours {
            tracing::info!("siftshot: phone library: stopping a cloudflared left from before (pid {pid})");
            // SAFETY: a plain signal to a process id we checked is a cloudflared.
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string(), "/FI", "IMAGENAME eq cloudflared.exe"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Where the running connector's process id is kept (beside the settings).
pub fn pidfile(config: &Path) -> PathBuf {
    super::state_dir(config).join("cloudflared.pid")
}

/// Does a broker refusal mean this install can't have a tunnel at all (not a passing failure)?
pub fn unavailable(e: &anyhow::Error) -> bool {
    e.downcast_ref::<super::broker::Refused>().is_some_and(|r| matches!(r.status, 403 | 503))
}

/// The token for the tunnel: kept in `secrets`, replaced when the broker hands out another.
pub fn keep_token(secrets: &dyn crate::publish::SecretStore, token: &str) -> Result<()> {
    if secrets.get(TOKEN_NAME)?.as_deref() != Some(token) {
        secrets.set(TOKEN_NAME, token)?;
    }
    Ok(())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    /// A stand-in cloudflared: a shell script that records its arguments and whether it got the
    /// token, then behaves as `body` says.
    fn fake(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("cloudflared");
        let script = format!(
            "#!/bin/sh\necho \"$@\" > \"{d}/args\"\n[ \"$TUNNEL_TOKEN\" = \"secret-token-123\" ] && echo yes > \"{d}/token\"\necho run >> \"{d}/runs\"\n{body}\n",
            d = dir.display()
        );
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    const QUICK: Backoff =
        Backoff { first: Duration::from_millis(50), max: Duration::from_millis(200), healthy_after: Duration::from_secs(60) };

    #[test]
    fn runs_with_the_token_in_its_environment_and_counts_connections() {
        let d = tempfile::tempdir().unwrap();
        let exe = fake(
            d.path(),
            "echo '2026-11-30T00:00:00Z INF Starting tunnel tunnelID=abc' >&2\n\
             echo '2026-11-30T00:00:00Z INF Registered tunnel connection connIndex=0 location=bkk01 protocol=quic' >&2\n\
             echo '2026-11-30T00:00:00Z INF Registered tunnel connection connIndex=1 location=sin02 protocol=quic' >&2\n\
             echo '2026-11-30T00:00:00Z ERR something mentioned secret-token-123' >&2\n\
             exec sleep 30",
        );
        let pf = d.path().join("cloudflared.pid");
        let s = Supervisor::start(exe.clone(), "secret-token-123".into(), Some(pf.clone()), QUICK);
        until("two connections", || s.state().connections == 2);
        let st = s.state();
        assert!(st.running);
        assert_eq!(st.last_error.as_deref(), Some("something mentioned [token]"), "the token never reaches a log or the UI");
        let args = std::fs::read_to_string(d.path().join("args")).unwrap();
        assert_eq!(args.trim(), "tunnel --no-autoupdate --loglevel info run");
        assert!(!args.contains("secret"), "the token is never on the command line");
        assert_eq!(std::fs::read_to_string(d.path().join("token")).unwrap().trim(), "yes");
        assert!(s.runs(&exe, "secret-token-123") && !s.runs(&exe, "another") && !s.runs(Path::new("/x"), "secret-token-123"));
        let pid = s.pid().unwrap();
        assert_eq!(std::fs::read_to_string(&pf).unwrap(), pid.to_string());
        s.stop();
        // The child is gone and so is its pid file.
        assert!(!pf.exists());
        // SAFETY: signal 0 only asks whether the process exists.
        let alive = unsafe { libc::kill(pid as i32, 0) } == 0;
        assert!(!alive, "cloudflared was stopped");
    }

    #[test]
    fn a_connector_that_stops_is_started_again_with_backoff() {
        let d = tempfile::tempdir().unwrap();
        let exe = fake(d.path(), "echo '2026-11-30T00:00:00Z ERR Provided Tunnel token is not valid.' >&2\nexit 1");
        let s = Supervisor::start(exe, "secret-token-123".into(), None, QUICK);
        until("three starts", || s.state().restarts >= 3);
        let st = s.state();
        assert_eq!(st.connections, 0);
        let err = st.last_error.unwrap();
        assert!(err.contains("cloudflared stopped") && err.contains("Provided Tunnel token is not valid"), "{err}");
        let started = Instant::now();
        s.stop();
        assert!(started.elapsed() < Duration::from_secs(2), "stop doesn't wait out the backoff");
        let runs = std::fs::read_to_string(d.path().join("runs")).unwrap().lines().count();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(std::fs::read_to_string(d.path().join("runs")).unwrap().lines().count(), runs, "nothing starts after stop");
    }

    #[test]
    fn connections_go_down_when_cloudflare_drops_them() {
        let mut st = State::default();
        observe(&mut st, "INF Registered tunnel connection connIndex=0");
        observe(&mut st, "INF Registered tunnel connection connIndex=1");
        observe(&mut st, "INF Unregistered tunnel connection connIndex=1");
        assert_eq!(st.connections, 1);
        observe(&mut st, "ERR Connection terminated error=\"timeout\" connIndex=0");
        assert_eq!(st.connections, 0);
        assert!(st.last_error.is_some());
    }

    #[test]
    fn a_missing_program_is_reported_not_fatal() {
        let d = tempfile::tempdir().unwrap();
        let s = Supervisor::start(d.path().join("nope"), "secret-token-123".into(), None, QUICK);
        until("an error", || s.state().last_error.is_some());
        assert!(s.state().last_error.unwrap().contains("couldn't start cloudflared"));
        assert!(!s.state().running);
    }

    #[test]
    fn a_leftover_connector_is_stopped_only_if_it_is_cloudflared() {
        let d = tempfile::tempdir().unwrap();
        let pf = d.path().join("cloudflared.pid");
        // The pid now belongs to something else (ids are reused): left alone.
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        std::fs::write(&pf, child.id().to_string()).unwrap();
        reap(&pf);
        assert!(!pf.exists());
        std::thread::sleep(Duration::from_millis(100));
        assert!(child.try_wait().unwrap().is_none(), "a process that isn't cloudflared is never signalled");
        let _ = child.kill();
        let _ = child.wait();
        // A real-looking cloudflared (a copy of `sleep` named so) is stopped.
        let sleeper = d.path().join("bin").join("cloudflared");
        std::fs::create_dir_all(sleeper.parent().unwrap()).unwrap();
        std::fs::copy("/bin/sleep", &sleeper).unwrap();
        let mut c = Command::new(&sleeper).arg("30").spawn().unwrap();
        std::fs::write(&pf, c.id().to_string()).unwrap();
        reap(&pf);
        let t = Instant::now();
        while c.try_wait().unwrap().is_none() {
            assert!(t.elapsed() < Duration::from_secs(5), "the leftover cloudflared was stopped");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn names_one_level_under_the_zone() {
        assert_eq!(host("abcd2345"), format!("siftshot-abcd2345.{}", crate::mobile::ZONE));
        assert_eq!(origin("abcd2345"), format!("https://siftshot-abcd2345.{}", crate::mobile::ZONE));
        assert_eq!(host("abcd2345").matches('.').count(), crate::mobile::ZONE.matches('.').count() + 1);
    }

    #[test]
    fn the_token_is_kept_in_the_keychain() {
        use crate::publish::SecretStore;
        let d = tempfile::tempdir().unwrap();
        let store = crate::publish::secrets::FileStore::new(d.path().join("s.json"));
        keep_token(&store, "t1").unwrap();
        keep_token(&store, "t1").unwrap();
        assert_eq!(store.get(TOKEN_NAME).unwrap().as_deref(), Some("t1"));
        keep_token(&store, "t2").unwrap();
        assert_eq!(store.get(TOKEN_NAME).unwrap().as_deref(), Some("t2"));
    }
}
