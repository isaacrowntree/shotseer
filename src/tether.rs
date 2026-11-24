//! Tethered shooting without controlling the camera: the camera's own FTP transfer sends each
//! shot as it's taken (Sony: MENU → Network → Transfer/Remote → FTP Transfer Func.; over Wi-Fi,
//! wired LAN or USB), siftshot receives it and files it like a card import.
//!
//! A small FTP server (threads, no async runtime, like `sync`) writes uploads into a staging folder
//! on the photo library's drive (`<library>/.siftshot/tether`). Each upload lands under a hidden
//! `.part` name and is renamed when complete, so the importer never sees half a file. When uploads
//! pause for a moment, the [`Importer`] runs the normal import plan in move mode: dated folders,
//! checksums, the ledger (so importing the card afterwards skips these shots), RAW+JPEG rules.
//!
//! Only what a camera needs is implemented: login, passive (and active) data connections, STOR,
//! directory commands answered virtually (everything lands flat in staging), SIZE/LIST of what's
//! staged. Plain FTP: the password crosses the local network in clear, as with any camera FTP
//! without TLS; it only grants uploading into staging (no reads, deletes or paths outside it).

use crate::config::{Settings, TetherSettings};
use crate::plan::{self, Mode, PlanOptions, Progress, Skip};
use anyhow::{Result, anyhow};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// Wrong passwords allowed per connection before it's dropped.
const MAX_LOGIN_TRIES: u32 = 3;
/// A camera that stops talking for this long is disconnected (it reconnects for the next shot).
const IDLE: Duration = Duration::from_secs(300);
/// How long to wait for the camera to open a data connection.
const DATA_WAIT: Duration = Duration::from_secs(30);
/// Import once uploads have paused this long (a RAW and its JPEG arrive back to back).
const SETTLE: Duration = Duration::from_secs(2);

/// Where uploads wait to be imported: on the photo library's drive, so moving them in is a rename.
pub fn staging_dir(settings: &Settings) -> Option<PathBuf> {
    let dest = settings.photos.dest.as_ref().or(settings.videos.dest.as_ref())?;
    Some(dest.join(crate::library::STATE_DIR).join("tether"))
}

/// Fill in a password the first time; returns true if the settings changed (save them).
pub fn ensure_password(t: &mut TetherSettings) -> bool {
    if t.password.is_empty() {
        t.password = uuid::Uuid::new_v4().simple().to_string()[..10].to_string();
        return true;
    }
    false
}

/// This computer's address on the local network, for the camera's "Host Name" setting.
pub fn local_ip() -> Option<IpAddr> {
    // Routing only: nothing is sent.
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

/// What the app's Settings sheet shows for setting up the camera.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct TetherInfo {
    /// This computer's address on the network (the camera's "Host Name").
    pub host: Option<String>,
    pub port: u16,
    pub user: String,
    pub password: String,
    /// Listening and switched on.
    pub running: bool,
    /// Why it isn't (port taken, no library…).
    pub error: Option<String>,
}

/// What the importer did with one batch of uploads.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct Batch {
    /// Files filed into the library.
    pub imported: usize,
    /// Day folders they went into (library-relative, `2026/2026-11-24`).
    pub days: Vec<String>,
    /// Already in the library or left out by your import rules (stay in staging).
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// Imports whatever is in `staging` whenever uploads pause. Send a path per finished upload.
pub struct Importer {
    tx: mpsc::Sender<PathBuf>,
}

impl Importer {
    pub fn start(staging: PathBuf, config: PathBuf, on_batch: impl Fn(Batch) + Send + 'static) -> Importer {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        std::thread::spawn(move || {
            // Anything left from last time (siftshot closed mid-shoot) goes in first.
            if has_files(&staging) {
                on_batch(import_staged(&staging, &Settings::load_from(&config)));
            }
            while rx.recv().is_ok() {
                // Wait for a pause, then import everything that's there.
                while rx.recv_timeout(SETTLE).is_ok() {}
                on_batch(import_staged(&staging, &Settings::load_from(&config)));
            }
        });
        Importer { tx }
    }
    pub fn uploaded(&self, path: PathBuf) {
        let _ = self.tx.send(path);
    }
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|mut r| r.any(|e| e.is_ok_and(|e| e.path().is_file()))).unwrap_or(false)
}

/// Staged files the import rules left out (JPEG twins when RAW only, shots already in the library)
/// move here, so they're kept but never considered again (the scan isn't recursive).
pub const LEFT_OUT: &str = "left-out";
/// The RAWs filed from staging (`group<TAB>shot time`), so a JPEG twin that arrives, or stays,
/// after its RAW was filed is still recognised as a twin.
const FILED_RAWS: &str = ".filed-raws";

/// Run the normal import, in move mode, over the staging folder.
pub fn import_staged(staging: &Path, settings: &Settings) -> Batch {
    use crate::media::Kind;
    let mut b = Batch { imported: 0, days: vec![], skipped: 0, errors: vec![] };
    let filed_path = staging.join(FILED_RAWS);
    let filed: std::collections::HashSet<String> =
        std::fs::read_to_string(&filed_path).unwrap_or_default().lines().map(str::to_string).collect();
    let key = |i: &crate::media::Item| format!("{}\t{}", i.group, i.taken);
    let mut items = crate::card::scan_with(staging, false);
    if !settings.photos.keep_companions {
        let (twins, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.kind == Kind::Jpeg && filed.contains(&key(i)));
        for i in &twins {
            set_aside(staging, &i.path);
        }
        b.skipped += twins.len();
        items = rest;
    }
    let raw_keys: std::collections::HashMap<PathBuf, String> =
        items.iter().filter(|i| i.kind == Kind::Raw).map(|i| (i.path.clone(), key(i))).collect();
    let mut opts = PlanOptions::from_settings(settings);
    opts.mode = Mode::Move;
    let plan = match plan::build_from_items(staging, items, &opts) {
        Ok(p) => p,
        Err(e) => {
            b.errors.push(format!("{e:#}"));
            return b;
        }
    };
    let left_out: Vec<PathBuf> = plan
        .skipped
        .iter()
        .filter(|(_, s)| matches!(s, Skip::CompanionOff | Skip::AlreadyImported | Skip::Duplicate(_)))
        .map(|(i, _)| i.path.clone())
        .collect();
    b.skipped += left_out.len();
    if !plan.copies.is_empty() {
        if !plan.fits() {
            b.errors.push("not enough free space in the library".into());
            return b;
        }
        let roots: Vec<PathBuf> = [&settings.photos.dest, &settings.videos.dest].into_iter().flatten().cloned().collect();
        let out = plan::execute(plan, &Progress::default());
        b.imported = out.copied;
        let mut log = String::new();
        for (from, to) in &out.moves {
            if let Some(k) = raw_keys.get(from) {
                log.push_str(k);
                log.push('\n');
            }
            if let Some(day) = to.parent()
                && let Some(rel) = roots.iter().find_map(|r| day.strip_prefix(r).ok())
            {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if !b.days.contains(&rel) {
                    b.days.push(rel);
                }
            }
        }
        if !log.is_empty()
            && let Err(e) =
                std::fs::OpenOptions::new().create(true).append(true).open(&filed_path).and_then(|mut f| f.write_all(log.as_bytes()))
        {
            b.errors.push(format!("{}: {e}", filed_path.display()));
        }
        b.errors.extend(out.errors.iter().map(|(p, e)| format!("{}: {e}", p.display())));
    }
    for p in &left_out {
        set_aside(staging, p);
    }
    b
}

/// Move a staged file into `left-out/` (kept, but out of the importer's way).
fn set_aside(staging: &Path, p: &Path) {
    let dir = staging.join(LEFT_OUT);
    if std::fs::create_dir_all(&dir).is_ok()
        && let Some(n) = p.file_name()
    {
        let _ = std::fs::rename(p, free_name(&dir, &n.to_string_lossy()));
    }
}

/// Serve forever on `t.port`. `on_upload` gets each finished file in `staging`.
pub fn serve(t: &TetherSettings, staging: &Path, on_upload: impl Fn(PathBuf) + Send + Sync + 'static) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", t.port)).map_err(|e| anyhow!("can't listen on port {}: {e}", t.port))?;
    serve_listener(listener, t, staging, on_upload)
}

/// [`serve`], turning cameras away while `on` is false (the app's switch).
pub fn serve_listener_on(
    t: &TetherSettings,
    staging: &Path,
    on: std::sync::Arc<AtomicBool>,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", t.port)).map_err(|e| anyhow!("can't listen on port {}: {e}", t.port))?;
    serve_gated(listener, t, staging, on_upload, on)
}

/// [`serve`] on a listener that's already bound (tests use port 0).
pub fn serve_listener(
    listener: TcpListener,
    t: &TetherSettings,
    staging: &Path,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
) -> Result<()> {
    serve_gated(listener, t, staging, on_upload, std::sync::Arc::new(AtomicBool::new(true)))
}

/// [`serve_listener`] that turns cameras away while `on` is false (the app's switch: the port stays
/// bound so switching back on needs no restart).
pub fn serve_gated(
    listener: TcpListener,
    t: &TetherSettings,
    staging: &Path,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
    on: std::sync::Arc<AtomicBool>,
) -> Result<()> {
    if t.password.is_empty() {
        return Err(anyhow!("no FTP password set"));
    }
    std::fs::create_dir_all(staging)?;
    let on_upload = std::sync::Arc::new(on_upload);
    for conn in listener.incoming() {
        let Ok(mut stream) = conn else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if !on.load(Ordering::Relaxed) {
            let _ = stream.write_all(b"421 Receiving from the camera is switched off in siftshot\r\n");
            continue;
        }
        let (t, staging, on_upload) = (t.clone(), staging.to_path_buf(), on_upload.clone());
        std::thread::spawn(move || {
            let _ = Session::new(stream, t, staging).and_then(|mut s| s.run(&*on_upload));
        });
    }
    Ok(())
}

struct Session {
    ctl: BufReader<TcpStream>,
    out: TcpStream,
    t: TetherSettings,
    staging: PathBuf,
    user: Option<String>,
    authed: bool,
    tries: u32,
    cwd: String,
    passive: Option<TcpListener>,
    active: Option<SocketAddr>,
    rename_from: Option<PathBuf>,
}

impl Session {
    fn new(stream: TcpStream, t: TetherSettings, staging: PathBuf) -> Result<Session> {
        stream.set_read_timeout(Some(IDLE))?;
        let out = stream.try_clone()?;
        Ok(Session {
            ctl: BufReader::new(stream),
            out,
            t,
            staging,
            user: None,
            authed: false,
            tries: 0,
            cwd: "/".into(),
            passive: None,
            active: None,
            rename_from: None,
        })
    }

    fn reply(&mut self, code: u16, text: &str) -> Result<()> {
        self.out.write_all(format!("{code} {text}\r\n").as_bytes())?;
        Ok(())
    }

    fn run(&mut self, on_upload: &dyn Fn(PathBuf)) -> Result<()> {
        self.reply(220, "siftshot ready")?;
        let mut line = String::new();
        loop {
            line.clear();
            if self.ctl.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let l = line.trim_end_matches(['\r', '\n']);
            let (cmd, arg) = l.split_once(' ').unwrap_or((l, ""));
            let cmd = cmd.to_ascii_uppercase();
            if !self.authed && !matches!(cmd.as_str(), "USER" | "PASS" | "QUIT" | "FEAT" | "SYST" | "NOOP" | "AUTH" | "OPTS") {
                self.reply(530, "Please log in")?;
                continue;
            }
            match cmd.as_str() {
                "USER" => {
                    self.user = Some(arg.to_string());
                    self.authed = false;
                    self.reply(331, "Password please")?;
                }
                "PASS" => {
                    let ok = self.user.as_deref() == Some(self.t.user.as_str()) && same(arg, &self.t.password);
                    if ok {
                        self.authed = true;
                        self.reply(230, "Logged in")?;
                    } else {
                        self.tries += 1;
                        std::thread::sleep(Duration::from_secs(1));
                        self.reply(530, "Wrong user name or password")?;
                        if self.tries >= MAX_LOGIN_TRIES {
                            return Ok(());
                        }
                    }
                }
                "AUTH" => self.reply(502, "TLS not supported: turn Secure Protocol off on the camera")?,
                "SYST" => self.reply(215, "UNIX Type: L8")?,
                "FEAT" => {
                    self.out.write_all(b"211-Features:\r\n UTF8\r\n EPSV\r\n PASV\r\n SIZE\r\n211 End\r\n")?;
                }
                "OPTS" | "TYPE" | "MODE" | "STRU" | "ALLO" | "NOOP" | "CLNT" => self.reply(200, "OK")?,
                "PWD" | "XPWD" => {
                    let c = format!("\"{}\" is the current directory", self.cwd);
                    self.reply(257, &c)?
                }
                "CWD" | "XCWD" => {
                    self.cwd = join_virtual(&self.cwd, arg);
                    self.reply(250, "OK")?
                }
                "CDUP" | "XCUP" => {
                    self.cwd = join_virtual(&self.cwd, "..");
                    self.reply(250, "OK")?
                }
                "MKD" | "XMKD" => {
                    let d = format!("\"{}\" created", join_virtual(&self.cwd, arg));
                    self.reply(257, &d)?
                }
                "PASV" | "EPSV" => {
                    let ip = self.out.local_addr()?.ip();
                    let l = TcpListener::bind((ip, 0))?;
                    let port = l.local_addr()?.port();
                    self.passive = Some(l);
                    self.active = None;
                    if cmd == "EPSV" {
                        self.reply(229, &format!("Entering Extended Passive Mode (|||{port}|)"))?;
                    } else if let IpAddr::V4(v4) = ip {
                        let o = v4.octets();
                        let msg = format!("Entering Passive Mode ({},{},{},{},{},{})", o[0], o[1], o[2], o[3], port >> 8, port & 255);
                        self.reply(227, &msg)?;
                    } else {
                        self.reply(522, "Use EPSV")?;
                    }
                }
                "PORT" => match parse_port(arg) {
                    // Only back to the camera itself: never connect elsewhere for someone else.
                    Some(a) if a.ip() == self.out.peer_addr()?.ip() => {
                        self.active = Some(a);
                        self.passive = None;
                        self.reply(200, "OK")?;
                    }
                    _ => self.reply(501, "Bad PORT")?,
                },
                "STOR" | "APPE" => {
                    let Some(name) = file_name(arg) else {
                        self.reply(553, "Bad file name")?;
                        continue;
                    };
                    match self.receive(&name, cmd == "APPE") {
                        Ok(path) => {
                            self.reply(226, "Transfer complete")?;
                            on_upload(path);
                        }
                        Err(e) => self.reply(451, &format!("Transfer failed: {e}"))?,
                    }
                }
                "SIZE" => match file_name(arg).map(|n| self.staging.join(n)).and_then(|p| std::fs::metadata(p).ok()) {
                    Some(m) if m.is_file() => self.reply(213, &m.len().to_string())?,
                    _ => self.reply(550, "No such file")?,
                },
                "LIST" | "NLST" | "MLSD" => {
                    let names: Vec<String> = std::fs::read_dir(&self.staging)
                        .map(|r| {
                            r.flatten()
                                .filter(|e| e.path().is_file())
                                .map(|e| e.file_name().to_string_lossy().into_owned())
                                .filter(|n| !n.starts_with('.'))
                                .collect()
                        })
                        .unwrap_or_default();
                    self.reply(150, "Listing")?;
                    match self.data() {
                        Ok(mut d) => {
                            for n in names {
                                d.write_all(format!("{n}\r\n").as_bytes())?;
                            }
                            drop(d);
                            self.reply(226, "Done")?;
                        }
                        Err(e) => self.reply(425, &format!("No data connection: {e}"))?,
                    }
                }
                "RNFR" => match file_name(arg).map(|n| self.staging.join(n)) {
                    Some(p) if p.is_file() => {
                        self.rename_from = Some(p);
                        self.reply(350, "Ready")?;
                    }
                    _ => self.reply(550, "No such file")?,
                },
                "RNTO" => match (self.rename_from.take(), file_name(arg)) {
                    (Some(from), Some(n)) => {
                        let to = self.staging.join(n);
                        if to.exists() || std::fs::rename(&from, &to).is_err() {
                            self.reply(553, "Can't rename")?;
                        } else {
                            self.reply(250, "Renamed")?;
                            on_upload(to);
                        }
                    }
                    _ => self.reply(503, "RNFR first")?,
                },
                "QUIT" => {
                    self.reply(221, "Bye")?;
                    return Ok(());
                }
                _ => self.reply(502, "Not implemented")?,
            }
        }
    }

    /// Open the data connection the camera asked for.
    fn data(&mut self) -> Result<TcpStream> {
        let s = if let Some(l) = self.passive.take() {
            l.set_nonblocking(true)?;
            let peer = self.out.peer_addr()?.ip();
            let start = std::time::Instant::now();
            loop {
                match l.accept() {
                    // Only the camera on this control connection may connect.
                    Ok((s, a)) if a.ip() == peer => break s,
                    Ok(_) => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < DATA_WAIT => {
                        std::thread::sleep(Duration::from_millis(20))
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        } else if let Some(a) = self.active.take() {
            TcpStream::connect_timeout(&a, DATA_WAIT)?
        } else {
            return Err(anyhow!("send PASV or PORT first"));
        };
        s.set_nonblocking(false)?;
        s.set_read_timeout(Some(DATA_WAIT))?;
        Ok(s)
    }

    /// Receive one file into staging: written as `.name.part`, synced, then renamed.
    fn receive(&mut self, name: &str, append: bool) -> Result<PathBuf> {
        self.reply(150, "Send it")?;
        let mut d = self.data()?;
        let final_path = free_name(&self.staging, name);
        let part = self.staging.join(format!(".{name}.part"));
        let mut f = if append { std::fs::OpenOptions::new().create(true).append(true).open(&part)? } else { std::fs::File::create(&part)? };
        let mut buf = vec![0u8; 1 << 20];
        let copied = (|| -> std::io::Result<()> {
            loop {
                let n = d.read(&mut buf)?;
                if n == 0 {
                    return f.sync_all();
                }
                f.write_all(&buf[..n])?;
            }
        })();
        drop(f);
        if let Err(e) = copied {
            // A dropped connection (Wi-Fi out of range, cable pulled): nothing half-received stays.
            let _ = std::fs::remove_file(&part);
            return Err(e.into());
        }
        std::fs::rename(&part, &final_path)?;
        Ok(final_path)
    }
}

/// Constant-time comparison for the password.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Just the file name of an FTP path; refuses anything that could leave staging or hide itself.
fn file_name(arg: &str) -> Option<String> {
    let n = arg.trim().rsplit(['/', '\\']).next()?.trim();
    let ok = !n.is_empty() && !n.starts_with('.') && !n.contains(':') && !n.chars().any(|c| c.is_control());
    ok.then(|| n.to_string())
}

/// `name`, or `stem_1.ext`… if a different file with that name is still waiting in staging.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.rsplit_once('.').map(|(s, e)| (s.to_string(), format!(".{e}"))).unwrap_or((name.to_string(), String::new()));
    (1..).map(|i| dir.join(format!("{stem}_{i}{ext}"))).find(|p| !p.exists()).unwrap()
}

fn join_virtual(cwd: &str, arg: &str) -> String {
    let mut parts: Vec<&str> = if arg.starts_with('/') { vec![] } else { cwd.split('/').filter(|s| !s.is_empty()).collect() };
    for s in arg.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("/{}", parts.join("/"))
}

fn parse_port(arg: &str) -> Option<SocketAddr> {
    let n: Vec<u16> = arg.split(',').map(|s| s.trim().parse().ok()).collect::<Option<_>>()?;
    let [a, b, c, d, p1, p2] = n[..] else { return None };
    if n.iter().take(4).any(|v| *v > 255) || p1 > 255 || p2 > 255 {
        return None;
    }
    Some(SocketAddr::from(([a as u8, b as u8, c as u8, d as u8], p1 << 8 | p2)))
}

#[cfg(test)]
mod tests;
