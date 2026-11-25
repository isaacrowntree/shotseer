//! Tethered shooting without controlling the camera: the camera's own FTP transfer sends each
//! shot as it's taken (Sony: MENU → Network → Transfer/Remote → FTP Transfer Func.; Nikon, Canon
//! and others likewise; over Wi-Fi, wired LAN or USB), siftshot receives it and files it like a card
//! import.
//!
//! The FTP server is [libunftp](https://github.com/bolcom/libunftp) (Apache-2.0), see [`serve_on`]:
//! uploads arrive in `<library>/.siftshot/tether/.incoming` and move into the staging folder only
//! once complete, so the importer never sees half a file. When uploads pause for a moment, the
//! [`Importer`] runs the normal import plan in move mode: dated folders (and segments), checksums,
//! the ledger (so importing the card afterwards skips these shots), RAW+JPEG rules.
//!
//! Plain FTP, passive mode: the password crosses the local network in clear, as with any camera FTP
//! without TLS. The one login only reaches `.incoming`; nothing already received can be read back.

pub mod usb;

use crate::config::{Settings, TetherSettings};
use crate::plan::{self, Mode, PlanOptions, Progress, Skip};
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Wrong passwords allowed (per user and address) before that login is locked for a while.
pub const MAX_LOGIN_TRIES: u32 = 3;
/// A camera that stops talking for this long is disconnected (it reconnects for the next shot).
const IDLE: Duration = Duration::from_secs(300);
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
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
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
    /// The segment new shots go into, and its day folder (library-relative).
    pub segment: Option<crate::segments::Segment>,
    pub segment_day: Option<String>,
    /// Cameras on USB (`None`: receiving over USB is off).
    pub usb: Option<usb::UsbStatus>,
}

/// What the importer did with one batch of uploads.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct Batch {
    /// Files filed into the library.
    pub imported: usize,
    /// Day folders they went into (library-relative, `2026/2026-11-24`).
    pub days: Vec<String>,
    /// Already in the library or left out by your import rules (stay in staging).
    pub skipped: usize,
    pub errors: Vec<String>,
    /// The segment they were filed into (`None`: the day folder itself).
    pub segment: Option<crate::segments::Segment>,
}

/// Imports whatever is in `staging` whenever uploads pause. Send a path per finished upload.
pub struct Importer {
    tx: mpsc::Sender<Msg>,
}

enum Msg {
    Uploaded,
    /// Start the next segment: file what has arrived into the current one, then switch.
    Segment(Option<String>, Option<String>, mpsc::Sender<Option<crate::segments::Segment>>),
    /// Name (or rename) the current segment.
    Name(Option<String>, Option<String>, mpsc::Sender<Result<crate::segments::Segment, String>>),
    /// Stop using segments: back to the day folder.
    NoSegments(mpsc::Sender<()>),
}

impl Importer {
    pub fn start(staging: PathBuf, config: PathBuf, on_batch: impl Fn(Batch) + Send + 'static) -> Importer {
        let (tx, rx) = mpsc::channel::<Msg>();
        std::thread::spawn(move || {
            let run = |on_batch: &dyn Fn(Batch)| {
                let b = import_staged(&staging, &Settings::load_from(&config));
                if b.imported + b.skipped + b.errors.len() > 0 {
                    on_batch(b);
                }
            };
            // Anything left from last time (siftshot closed mid-shoot) goes in first.
            if has_files(&staging) {
                run(&on_batch);
            }
            let mut next = rx.recv().ok();
            while let Some(msg) = next.take() {
                match msg {
                    Msg::Uploaded => {
                        // Wait for a pause, then import everything that's there.
                        loop {
                            match rx.recv_timeout(SETTLE) {
                                Ok(Msg::Uploaded) => continue,
                                Ok(m) => {
                                    next = Some(m); // a segment change: handled right after this import
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        run(&on_batch);
                    }
                    Msg::Segment(name, place, ack) => {
                        // What arrived before the switch belongs to the segment it arrived in.
                        run(&on_batch);
                        let mut s = Settings::load_from(&config);
                        let seg = next_segment(&s, name, place);
                        s.tether.segment_day = today_rel(&s);
                        s.tether.segment = seg.clone();
                        let _ = s.save_to(&config);
                        let _ = ack.send(seg);
                    }
                    Msg::Name(name, place, ack) => {
                        run(&on_batch);
                        let _ = ack.send(name_current(&config, name, place).map_err(|e| format!("{e:#}")));
                    }
                    Msg::NoSegments(ack) => {
                        run(&on_batch);
                        let mut s = Settings::load_from(&config);
                        s.tether.segment = None;
                        s.tether.segment_day = None;
                        let _ = s.save_to(&config);
                        let _ = ack.send(());
                    }
                }
                if next.is_none() {
                    next = rx.recv().ok();
                }
            }
        });
        Importer { tx }
    }
    pub fn uploaded(&self, _path: PathBuf) {
        let _ = self.tx.send(Msg::Uploaded);
    }
    /// Start the next segment of today (`name` and `place` optional: name it later). Shots already
    /// received are filed into the current one first. Returns the segment now in use.
    pub fn new_segment(&self, name: Option<String>, place: Option<String>) -> Option<crate::segments::Segment> {
        let (ack, done) = mpsc::channel();
        self.tx.send(Msg::Segment(name, place, ack)).ok()?;
        done.recv_timeout(Duration::from_secs(600)).ok().flatten()
    }
    /// Name the current segment: renames its folder if shots are already in it.
    pub fn name_segment(&self, name: Option<String>, place: Option<String>) -> Result<crate::segments::Segment> {
        let (ack, done) = mpsc::channel();
        self.tx.send(Msg::Name(name, place, ack)).map_err(|_| anyhow!("the receiver has stopped"))?;
        done.recv_timeout(Duration::from_secs(600)).map_err(|_| anyhow!("the receiver didn't answer"))?.map_err(|e| anyhow!(e))
    }
    /// Stop using segments: new shots go to the day folder itself.
    pub fn end_segments(&self) {
        let (ack, done) = mpsc::channel();
        if self.tx.send(Msg::NoSegments(ack)).is_ok() {
            let _ = done.recv_timeout(Duration::from_secs(600));
        }
    }
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

/// Today's day folder (library-relative), as a shot taken now would be filed.
fn today_rel(s: &Settings) -> Option<String> {
    let dest = s.photos.dest.as_ref()?;
    let now = chrono::Local::now().naive_local() - chrono::Duration::hours(s.day_starts_at_hour as i64);
    let day = crate::library::day_dir_in(dest, &plan::render_layout(&s.photos.layout, now));
    day.strip_prefix(dest).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
}

/// The segment that follows the current one today. The current one is reused (renamed) if
/// nothing has arrived in it yet, so a stray Space doesn't leave gaps in the numbering.
fn next_segment(s: &Settings, name: Option<String>, place: Option<String>) -> Option<crate::segments::Segment> {
    let dest = s.photos.dest.as_ref()?;
    let rel = today_rel(s)?;
    let day = dest.join(&rel);
    let place = clean(place);
    let unused = s
        .tether
        .segment
        .as_ref()
        .filter(|c| s.tether.segment_day.as_deref() == Some(rel.as_str()) && crate::segments::find(&day, c.number).is_none());
    let number = match unused {
        Some(c) => c.number,
        None => crate::segments::next_number(&day),
    };
    Some(crate::segments::Segment { number, name: clean(name), place })
}

/// Name the current segment: in the settings, and on disk if its folder exists.
fn name_current(config: &Path, name: Option<String>, place: Option<String>) -> Result<crate::segments::Segment> {
    let mut s = Settings::load_from(config);
    let mut seg = s.tether.segment.clone().ok_or_else(|| anyhow!("no segment has been started"))?;
    seg.name = clean(name);
    seg.place = clean(place);
    if let (Some(dest), Some(rel)) = (s.photos.dest.clone(), s.tether.segment_day.clone()) {
        let day = dest.join(rel);
        if crate::segments::find(&day, seg.number).is_some() {
            crate::segments::rename(&dest, &day, seg.number, seg.name.clone(), seg.place.clone(), s.lightroom.as_deref())?;
        }
    }
    s.tether.segment = Some(seg.clone());
    s.save_to(config)?;
    Ok(seg)
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut r| r.any(|e| e.is_ok_and(|e| e.path().is_file() && !e.file_name().to_string_lossy().starts_with('.'))))
        .unwrap_or(false)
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
    let mut b = Batch { imported: 0, days: vec![], skipped: 0, errors: vec![], segment: settings.tether.segment.clone() };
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
    opts.segment = settings.tether.segment.clone();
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
            // The day folder (a segment's parent), as the library lists days.
            let day = to.parent().map(|d| if crate::segments::is_segment_dir(d) { d.parent().unwrap_or(d) } else { d });
            if let Some(day) = day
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
    serve_listener_on(t, staging, Arc::new(AtomicBool::new(true)), on_upload)
}

/// [`serve`] on `t.port`, turning cameras away while `on` is false (the app's switch: the port stays
/// bound so switching back on needs no restart).
pub fn serve_listener_on(
    t: &TetherSettings,
    staging: &Path,
    on: Arc<AtomicBool>,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
) -> Result<()> {
    serve_on(SocketAddr::from(([0, 0, 0, 0], t.port)), t, staging, on, on_upload)
}

/// The FTP server itself is [libunftp](https://github.com/bolcom/libunftp) (Apache-2.0) with its
/// filesystem back-end rooted at `<staging>/.incoming`. A file there is only ever moved into
/// staging once libunftp reports its STOR complete, so the importer never sees half a file, and
/// whatever a dropped connection left in `.incoming` is cleared at the next start.
pub fn serve_on(
    addr: SocketAddr,
    t: &TetherSettings,
    staging: &Path,
    on: Arc<AtomicBool>,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
) -> Result<()> {
    if t.password.is_empty() {
        return Err(anyhow!("no FTP password set"));
    }
    let incoming = staging.join(INCOMING);
    let _ = std::fs::remove_dir_all(&incoming); // partial uploads from last time
    std::fs::create_dir_all(&incoming)?;
    let root = incoming.clone();
    let auth = Arc::new(Auth { user: t.user.clone(), password: t.password.clone(), on });
    let listener = Arrivals { incoming, staging: staging.to_path_buf(), on_upload: Arc::new(on_upload), moved: Mutex::new(HashMap::new()) };
    let server = libunftp::ServerBuilder::with_authenticator(
        Box::new(move || CameraFs(unftp_sbe_fs::Filesystem::new(root.clone()).expect("the incoming folder exists"))),
        auth,
    )
    .greeting("siftshot ready")
    .idle_session_timeout(IDLE.as_secs())
    // Passive only: libunftp's active mode would connect wherever a client's PORT says.
    .active_passive_mode(libunftp::options::ActivePassiveMode::PassiveOnly)
    .failed_logins_policy(libunftp::options::FailedLoginsPolicy::new(
        MAX_LOGIN_TRIES,
        LOCKOUT,
        libunftp::options::FailedLoginsBlock::UserAndIP,
    ))
    .notify_data(listener)
    .build()
    .map_err(|e| anyhow!("FTP server: {e}"))?;
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    rt.block_on(server.listen(addr.to_string())).map_err(|e| anyhow!("can't listen on port {}: {e}", addr.port()))
}

/// The camera's view of `.incoming`: libunftp's filesystem back-end, except that changing into a
/// folder creates it (cameras CWD into their upload folder without always making it first, and a
/// camera that can't is a camera that stops sending), and nothing can be downloaded back.
#[derive(Debug)]
struct CameraFs(unftp_sbe_fs::Filesystem);

#[async_trait::async_trait]
impl unftp_core::storage::StorageBackend<unftp_core::auth::DefaultUser> for CameraFs {
    type Metadata = unftp_sbe_fs::Meta;
    fn supported_features(&self) -> u32 {
        unftp_core::storage::StorageBackend::<unftp_core::auth::DefaultUser>::supported_features(&self.0)
    }
    async fn metadata<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<Self::Metadata> {
        self.0.metadata(u, path).await
    }
    async fn list<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<Vec<unftp_core::storage::Fileinfo<PathBuf, Self::Metadata>>> {
        self.0.list(u, path).await
    }
    async fn get<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        _u: &unftp_core::auth::DefaultUser,
        _path: P,
        _start: u64,
    ) -> unftp_core::storage::Result<Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin>> {
        Err(unftp_core::storage::ErrorKind::PermissionDenied.into())
    }
    async fn put<P: AsRef<Path> + Send + std::fmt::Debug, R: tokio::io::AsyncRead + Send + Sync + Unpin + 'static>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        input: R,
        path: P,
        start: u64,
    ) -> unftp_core::storage::Result<u64> {
        // Flat, by file name: shots are filed by date, so the camera's folders don't matter, and
        // libunftp reports a finished upload by the name the camera sent (not its full path).
        self.0.put(u, input, flat(path.as_ref())?, start).await
    }
    async fn del<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        self.0.del(u, path).await
    }
    async fn mkd<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        // Already there is fine: cameras make their folder every time they connect.
        match self.0.mkd(u, path.as_ref()).await {
            Err(_) if self.0.metadata(u, path.as_ref()).await.is_ok_and(|m| unftp_core::storage::Metadata::is_dir(&m)) => Ok(()),
            r => r,
        }
    }
    async fn rename<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        from: P,
        to: P,
    ) -> unftp_core::storage::Result<()> {
        let (from, to) = (flat(from.as_ref())?, flat(to.as_ref())?);
        // Already moved into staging (it was complete): the Renamed event renames it there.
        if self.0.metadata(u, &from).await.is_err() {
            return Ok(());
        }
        self.0.rename(u, from, to).await
    }
    async fn rmd<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        self.0.rmd(u, path).await
    }
    async fn cwd<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        let mut acc = PathBuf::new();
        for c in path.as_ref().components() {
            acc.push(c);
            if matches!(c, std::path::Component::Normal(_)) {
                let _ = self.mkd(u, acc.clone()).await;
            }
        }
        self.0.cwd(u, path).await
    }
}

/// An uploaded file's place in `.incoming`: its name alone, at the top (refused if it has none).
fn flat(path: &Path) -> unftp_core::storage::Result<PathBuf> {
    file_name(&path.to_string_lossy())
        .map(|n| PathBuf::from("/").join(n))
        .ok_or_else(|| unftp_core::storage::ErrorKind::FileNameNotAllowedError.into())
}

/// Where uploads are written while they arrive (inside staging; hidden, never scanned).
const INCOMING: &str = ".incoming";
/// How long a user and address stay locked out after too many wrong passwords.
const LOCKOUT: Duration = Duration::from_secs(300);

/// The camera's login: the one user name and password from Settings, and only while switched on.
#[derive(Debug)]
struct Auth {
    user: String,
    password: String,
    on: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl unftp_core::auth::Authenticator for Auth {
    async fn authenticate(
        &self,
        username: &str,
        creds: &unftp_core::auth::Credentials,
    ) -> std::result::Result<unftp_core::auth::Principal, unftp_core::auth::AuthenticationError> {
        use unftp_core::auth::AuthenticationError as E;
        if !self.on.load(Ordering::Relaxed) {
            return Err(E::IpDisallowed);
        }
        if !same(username, &self.user) {
            return Err(E::BadUser);
        }
        match &creds.password {
            Some(p) if same(p, &self.password) => Ok(unftp_core::auth::Principal { username: username.to_string() }),
            _ => Err(E::BadPassword),
        }
    }
}

/// Moves each completed upload from `.incoming` into staging and hands it to the importer.
struct Arrivals {
    incoming: PathBuf,
    staging: PathBuf,
    on_upload: Arc<dyn Fn(PathBuf) + Send + Sync>,
    /// Uploaded path → where it went in staging (a client that uploads under a temporary name and
    /// renames afterwards renames the staged file).
    moved: Mutex<HashMap<String, PathBuf>>,
}

impl std::fmt::Debug for Arrivals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arrivals").field("staging", &self.staging).finish()
    }
}

#[async_trait::async_trait]
impl libunftp::notification::DataListener for Arrivals {
    async fn receive_data_event(&self, e: libunftp::notification::DataEvent, _m: libunftp::notification::EventMeta) {
        use libunftp::notification::DataEvent;
        match e {
            DataEvent::Put { path, .. } => {
                let Some(name) = file_name(&path) else { return };
                let from = self.incoming.join(&name);
                let to = free_name(&self.staging, &name);
                if std::fs::rename(&from, &to).is_ok() {
                    self.moved.lock().unwrap_or_else(|p| p.into_inner()).insert(name, to.clone());
                    (self.on_upload)(to);
                }
            }
            DataEvent::Renamed { from, to } => {
                let staged = file_name(&from).and_then(|f| self.moved.lock().unwrap_or_else(|p| p.into_inner()).remove(&f));
                if let (Some(staged), Some(name)) = (staged, file_name(&to))
                    && staged.exists()
                {
                    let dest = free_name(&self.staging, &name);
                    if std::fs::rename(&staged, &dest).is_ok() {
                        (self.on_upload)(dest);
                    }
                }
            }
            _ => {}
        }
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

/// `name`, or `stem_1.ext`… if a different file with that name is still waiting in `dir`.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.rsplit_once('.').map(|(s, e)| (s.to_string(), format!(".{e}"))).unwrap_or((name.to_string(), String::new()));
    (1..).map(|i| dir.join(format!("{stem}_{i}{ext}"))).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests;
