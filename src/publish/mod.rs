//! Publishing (ADR 0021 §3): picks or a selection go to a web destination, Nexxara first
//! ([`nexxara`]), behind one [`Publisher`] trait so other destinations can follow.
//!
//! - Sign-in is a device code: Siftshot shows a code and opens the destination's page, the user
//!   approves there while signed in, and Siftshot receives a revocable token that only uploads. The
//!   token lives in the OS keychain ([`secrets`]).
//! - A publish is a [`Job`] saved beside the settings (`publish-jobs/<id>.json`) after every batch,
//!   so an interrupted one resumes: what's done is skipped, the rest goes again, and the
//!   destination's idempotency key (the content hash) keeps a re-sent photo from being added twice.
//! - What's sent is chosen per job ([`SendAs`]: the original, or a JPEG rendered with the photo's
//!   edit into a temporary folder) with the metadata the user ticked ([`Share`]), read from
//!   Siftshot's own stores ([`gather`]). Local files are only ever read.
//! - Every request retries with backoff on network errors, 429 and 5xx ([`retry`]); a job can be
//!   cancelled between and during files; each file ends with its own result.

pub mod fake;
pub mod gather;
pub mod live;
pub mod nexxara;
pub mod records;
pub mod replace;
pub mod secrets;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use secrets::{SecretStore, Stored};

/// Production Nexxara (Settings › Publish can point elsewhere; tests always do).
pub const NEXXARA_URL: &str = "https://nexxara.media";

/// Stop a sign-in or a job (cheap to clone; every clone sees the same flag).
#[derive(Debug, Clone, Default)]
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

/// What the user enters on the destination's page to let Siftshot in.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct DeviceCode {
    pub user_code: String,
    /// The page to approve on, and the same with the code filled in (what Siftshot opens).
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: u32,
    /// Seconds between checks (the destination may ask for slower).
    pub interval: u32,
    /// Secret: only Siftshot exchanges it for the token.
    #[serde(skip_serializing, default)]
    #[specta(skip)]
    pub device_code: String,
}

/// Who Siftshot is signed in as at a destination.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct Account {
    pub publisher: String,
    pub server: String,
    pub email: String,
    pub name: Option<String>,
    /// The name the destination lists this sign-in under (to revoke it there).
    pub token_name: String,
    pub stored: Stored,
}

/// Somewhere photos can go (a Nexxara edition), with the groups it sits in for the picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Destination {
    pub id: String,
    pub name: String,
    /// Outer group (Nexxara: the company) and inner (the event).
    pub group: String,
    pub subgroup: String,
    pub date: Option<String>,
    /// The page to open afterwards ("Open in Nexxara").
    pub url: Option<String>,
    pub admin_url: Option<String>,
    /// Behind a password: the destination won't run its AI on it.
    pub protected: bool,
}

/// A company (or "No company": `id` None) the user may create galleries in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Company {
    pub id: Option<String>,
    pub name: String,
}

/// A gallery to create (Nexxara: an edition, in an event created too if there's none by that
/// name in the company). Creating the same names again gives back the same gallery.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewEdition {
    /// None: an event of the user's own, in no company.
    pub company_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    pub edition_name: String,
    /// `YYYY-MM-DD` or an ISO date-time (its date is used); none: today.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starts_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
    /// IANA zone for the gallery's capture times ("Australia/Sydney").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

/// The gallery a [`NewEdition`] gave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CreatedEdition {
    pub id: String,
    pub name: String,
    pub event_id: String,
    pub company_id: Option<String>,
    /// False: it already existed (same company, event and gallery names).
    pub created: bool,
    pub event_created: bool,
}

/// A gallery's watermark to set (drawn by the destination on what it serves).
#[derive(Debug, Clone)]
pub struct EditionWatermark {
    /// PNG, JPEG or WebP bytes (an SVG is drawn to a PNG first).
    pub bytes: Vec<u8>,
    pub mime: String,
    pub file_name: String,
    /// top-left, top-right, bottom-left, bottom-right, center or tile.
    pub position: String,
    /// 0..1.
    pub opacity: f32,
}

/// Where a gallery watermark can go.
pub const WATERMARK_POSITIONS: [&str; 6] = ["top-left", "top-right", "bottom-left", "bottom-right", "center", "tile"];

/// A gallery watermark as the destination stored it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WatermarkSet {
    pub edition: String,
    pub key: String,
    pub file_name: String,
    pub content_type: String,
    pub position: String,
    pub opacity: f32,
}

/// A photo already in a gallery (contract v1.2: `GET /api/device/editions/{id}/photos`), as
/// replacing needs it: its id, the file name it was sent as and its idempotency key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RemotePhoto {
    pub id: String,
    /// "DSC01019.jpg" (a RAW goes as a JPEG of the same name).
    pub file_name: String,
    /// `blake3:<hex>` when the uploader gave one (Siftshot always does).
    pub content_hash: Option<String>,
    pub file_size: Option<u64>,
    /// When it was added (ISO), to tell an original from a later copy with the same name.
    pub created_at: Option<String>,
}

/// What file goes for each photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum SendAs {
    /// The photo as it is (a JPEG/PNG/WebP; a RAW goes as its JPEG twin, else rendered full size).
    Original,
    /// Rendered with its edit: full size, quality 92.
    Full,
    /// Rendered with its edit: long edge 2560 px, quality 85.
    Web,
}

impl SendAs {
    pub fn parse(s: &str) -> Option<SendAs> {
        match s.to_ascii_lowercase().as_str() {
            "original" => Some(SendAs::Original),
            "full" => Some(SendAs::Full),
            "web" => Some(SendAs::Web),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            SendAs::Original => "original",
            SendAs::Full => "full",
            SendAs::Web => "web",
        }
    }
    /// (JPEG quality, longest edge) when this renders.
    pub fn render(self) -> (u8, Option<u32>) {
        match self {
            SendAs::Original | SendAs::Full => (92, None),
            SendAs::Web => (85, Some(2560)),
        }
    }
}

/// The metadata the user agreed to send. Names are off unless ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Share {
    pub capture_time: bool,
    pub keywords: bool,
    /// People's names (off by default: a name is personal data).
    pub names: bool,
    pub quality: bool,
    pub faces: bool,
    /// Titles and captions from the photo's IPTC.
    pub captions: bool,
    /// Let the destination's AI fill in whatever Siftshot didn't send.
    pub ai: bool,
}

impl Default for Share {
    fn default() -> Self {
        Share { capture_time: true, keywords: true, names: false, quality: true, faces: true, captions: true, ai: true }
    }
}

/// A photo's metadata as sent (each part only when shared and known).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    /// The camera's wall clock, "2026-11-20T18:30:12.345" (no zone).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    /// The photo's own EXIF offset, minutes east of UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_offset_minutes: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub people: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality_score: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<Faces>,
    /// The bracket the photo goes in at the destination (contract v1.1), chosen per photo by
    /// whoever starts the job (an agent decides from what's in the photos).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bracket: Option<Bracket>,
}

/// A group of photos inside a gallery (Nexxara: a bracket), as the uploader decided it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Bracket {
    /// Stable id within the gallery: the same key is the same bracket on every upload.
    pub key: String,
    pub name: String,
    /// Its place among the gallery's brackets (0 first); none: by time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
}

impl Bracket {
    /// A bracket called `name`, keyed by its name ("First Dance!" → `first-dance`), so the
    /// same name sent again lands in the same bracket. None for a name with nothing usable.
    pub fn named(name: &str) -> Option<Bracket> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let key = bracket_key(&name);
        if key.is_empty() || name.chars().count() > 200 {
            return None;
        }
        Some(Bracket { key, name, order: None })
    }
}

/// `First Dance – Town Hall!` → `first-dance-town-hall`: lowercase letters and digits joined by
/// `-` (other scripts are kept as they are, lowercased), at most 100 bytes.
pub fn bracket_key(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if c.is_ascii() {
                out.push(c);
            } else {
                // Keys are ASCII on the wire: other letters go as their code point.
                out.push_str(&format!("u{:04x}", c as u32));
            }
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    while out.len() > 100 {
        out.pop();
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Faces {
    pub count: u32,
    pub boxes: Vec<FaceBox>,
}

/// A face as fractions of the upright picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One photo ready to go: the file (maybe a temporary render), its idempotency key, what to say.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The library photo it stands for (its identity in the job).
    pub photo: PathBuf,
    pub file: PathBuf,
    pub file_name: String,
    pub mime: String,
    pub size: u64,
    /// `blake3:<hex>`: the same photo sent the same way always has the same key.
    pub content_hash: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub metadata: Metadata,
    /// The file is a render in a temporary folder (removed once sent).
    pub temporary: bool,
    /// Contract v1.2: the destination's photo this file replaces (it keeps that photo's id,
    /// brackets and place; None: a new photo).
    pub replaces: Option<String>,
}

/// How one photo ended up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase", rename = "PublishState")]
pub enum State {
    Pending,
    /// Uploaded and confirmed (or already there).
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ItemState {
    pub photo: String,
    pub state: State,
    /// The destination's id for it.
    pub remote_id: Option<String>,
    /// It was already there (sent before): nothing was added twice.
    pub duplicate: bool,
    pub error: Option<String>,
    /// What went, when it wasn't the file itself ("rendered as JPEG").
    pub note: Option<String>,
    /// The bracket it goes in at the destination (kept for resume).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bracket: Option<Bracket>,
    /// The destination's photo it replaces (contract v1.2; kept for resume).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// It took over that photo (its file was different).
    #[serde(default)]
    pub replaced: bool,
}

/// A publish: where, how, and each photo's state. Saved after every batch for resume.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct Job {
    pub id: String,
    pub publisher: String,
    pub server: String,
    pub destination: Destination,
    pub send: SendAs,
    pub share: Share,
    pub items: Vec<ItemState>,
    /// Unix seconds.
    pub created: f64,
    /// Live publishing ([`live`]): this session's frames that don't go yet (not picked, rejected,
    /// called by the cull), kept so a pick after a restart mid-shoot still sends them.
    #[serde(default)]
    pub held: Vec<String>,
    /// Laid on every JPEG Siftshot renders for this job (the user's watermarks that are on, when
    /// ticked); an original that goes as it is never has them.
    #[serde(default)]
    pub watermarks: Vec<crate::develop::export::Watermark>,
}

impl Job {
    pub fn new(publisher: &str, server: &str, destination: Destination, send: SendAs, share: Share, photos: &[PathBuf]) -> Job {
        let mut seen = std::collections::HashSet::new();
        Job {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_string(),
            publisher: publisher.into(),
            server: server.into(),
            destination,
            send,
            share,
            items: photos
                .iter()
                .filter(|p| seen.insert((*p).clone()))
                .map(|p| ItemState {
                    photo: p.display().to_string(),
                    state: State::Pending,
                    remote_id: None,
                    duplicate: false,
                    error: None,
                    note: None,
                    bracket: None,
                    replaces: None,
                    replaced: false,
                })
                .collect(),
            created: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0),
            held: vec![],
            watermarks: vec![],
        }
    }
    /// The same job with these watermarks on its renders.
    pub fn with_watermarks(mut self, w: Vec<crate::develop::export::Watermark>) -> Job {
        self.watermarks = w;
        self
    }
    /// The same job with each photo's bracket (photos not in `brackets` go in none).
    pub fn with_brackets(mut self, brackets: &std::collections::HashMap<PathBuf, Bracket>) -> Job {
        for it in &mut self.items {
            it.bracket = brackets.get(Path::new(&it.photo)).cloned();
        }
        self
    }
    /// The same job with the photos in `replaces` sent as replacements of those destination photos
    /// (contract v1.2); the others go as new photos.
    pub fn with_replacements(mut self, replaces: &std::collections::HashMap<PathBuf, String>) -> Job {
        for it in &mut self.items {
            it.replaces = replaces.get(Path::new(&it.photo)).cloned();
        }
        self
    }
    /// Queue one more photo (live publishing); false if it's already in the job.
    pub fn add(&mut self, photo: &Path) -> bool {
        let p = photo.display().to_string();
        if self.items.iter().any(|i| i.photo == p) {
            return false;
        }
        self.items.push(ItemState {
            photo: p,
            state: State::Pending,
            remote_id: None,
            duplicate: false,
            error: None,
            note: None,
            bracket: None,
            replaces: None,
            replaced: false,
        });
        true
    }
    pub fn count(&self, s: State) -> usize {
        self.items.iter().filter(|i| i.state == s).count()
    }
    pub fn finished(&self) -> bool {
        self.count(State::Pending) == 0
    }
}

/// Where unfinished jobs are kept: beside the settings (so a test's settings keep its own).
pub fn jobs_dir() -> PathBuf {
    crate::config::Settings::path().with_file_name("publish-jobs")
}

pub fn save_job(dir: &Path, job: &Job) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    crate::records::write_atomic(&dir.join(format!("{}.json", job.id)), &serde_json::to_vec_pretty(job)?)
}

pub fn load_job(dir: &Path, id: &str) -> Result<Job> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(anyhow!("no publish job {id:?}"));
    }
    let b = std::fs::read(dir.join(format!("{id}.json"))).map_err(|_| anyhow!("no publish job {id:?}"))?;
    Ok(serde_json::from_slice(&b)?)
}

pub fn forget_job(dir: &Path, id: &str) {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) {
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    }
}

/// Jobs that still have photos to send (not tried yet, or failed), newest first.
pub fn unfinished_jobs(dir: &Path) -> Vec<Job> {
    let mut v: Vec<Job> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| serde_json::from_slice::<Job>(&b).ok())
        .filter(|j| !j.finished() || j.count(State::Failed) > 0)
        .collect();
    v.sort_by(|a, b| b.created.total_cmp(&a.created));
    v
}

/// What a job is doing, for a progress bar.
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
#[serde(rename = "PublishProgress")]
pub struct Progress {
    pub job: String,
    /// Photos finished (done or failed) of the job's total.
    pub done: u32,
    pub failed: u32,
    pub total: u32,
    /// "Preparing", "Uploading", "Confirming", "Waiting to retry".
    pub stage: String,
    pub current: Option<String>,
    /// Bytes of the current file sent / its size.
    pub bytes: f64,
    pub file_bytes: f64,
}

/// One photo's result as a job reports it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename = "PublishFileResult")]
pub struct FileResult {
    pub photo: String,
    pub ok: bool,
    pub duplicate: bool,
    /// It took over a photo already in the gallery (contract v1.2).
    pub replaced: bool,
    pub remote_id: Option<String>,
    pub error: Option<String>,
    pub note: Option<String>,
}

/// How a job ended (this run of it).
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename = "PublishReport")]
pub struct Report {
    pub job: String,
    /// New photos added.
    pub sent: u32,
    /// Photos in the gallery given their new file (contract v1.2).
    pub replaced: u32,
    pub duplicates: u32,
    pub failed: u32,
    /// Photos not tried yet (cancelled, or stopped by an error that ends the job).
    pub pending: u32,
    pub cancelled: bool,
    /// What stopped the job before every photo was tried (signed out, no access…).
    pub problem: Option<String>,
    pub results: Vec<FileResult>,
    /// "Open in Nexxara".
    pub url: Option<String>,
}

/// One photo's outcome from a destination.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// `replaced`: it took over the photo it replaces (a replacement whose file was the same is a
    /// `duplicate`).
    Done {
        remote_id: Option<String>,
        duplicate: bool,
        replaced: bool,
    },
    Failed(String),
}

/// An error that ends the whole job (not just one file): signed out, no access, quota.
#[derive(Debug)]
pub struct Fatal(pub String);

impl std::fmt::Display for Fatal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Fatal {}

/// The job was cancelled mid-request.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}
impl std::error::Error for Cancelled {}

/// A destination. Nexxara first; the trait is what another one implements.
pub trait Publisher: Send + Sync {
    /// "nexxara".
    fn id(&self) -> &'static str;
    /// "Nexxara".
    fn name(&self) -> &'static str;
    fn server(&self) -> &str;
    /// Ask for a device code to show the user.
    fn begin_sign_in(&self, client_name: &str) -> Result<DeviceCode>;
    /// Wait for the user to approve `code` (checking at the interval it asks for), then keep the
    /// token. Ends early on cancel, a refusal or the code's expiry.
    fn finish_sign_in(&self, code: &DeviceCode, cancel: &Cancel) -> Result<Account>;
    /// Who's signed in (checked with the destination), None when nobody is.
    fn account(&self) -> Result<Option<Account>>;
    /// Forget the token here (revoking it is on the destination's own page).
    fn sign_out(&self) -> Result<()>;
    fn destinations(&self) -> Result<Vec<Destination>>;
    /// Send a batch to `dest`: one outcome per item, in order. An `Err` that is a [`Fatal`] ends
    /// the job; [`Cancelled`] stops it; any other error fails just this batch's photos.
    fn send(
        &self,
        dest: &Destination,
        batch: &[Prepared],
        share: &Share,
        on_bytes: &mut dyn FnMut(&str, u64, u64),
        cancel: &Cancel,
    ) -> Result<Vec<Outcome>>;
    /// The companies the user may create galleries in (contract v1.1).
    fn companies(&self) -> Result<Vec<Company>> {
        Err(anyhow!("{} can't create galleries from Siftshot", self.name()))
    }
    /// Create a gallery, or give back the one with the same names (contract v1.1).
    fn create_edition(&self, _new: &NewEdition) -> Result<CreatedEdition> {
        Err(anyhow!("{} can't create galleries from Siftshot", self.name()))
    }
    /// Set a gallery's own watermark (contract v1.1).
    fn set_edition_watermark(&self, _edition: &str, _mark: &EditionWatermark) -> Result<WatermarkSet> {
        Err(anyhow!("{} can't take a gallery watermark from Siftshot", self.name()))
    }
    /// The photos already in a gallery (contract v1.2), to match local photos to for replacing.
    fn edition_photos(&self, _edition: &str) -> Result<Vec<RemotePhoto>> {
        Err(anyhow!("{} can't list a gallery's photos for Siftshot", self.name()))
    }
    /// How many photos go in one `send`.
    fn batch_size(&self) -> usize {
        10
    }
}

/// Retry policy for one request: network errors, 408, 429 and 5xx, with doubling waits.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub tries: u32,
    pub first: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Backoff { tries: 5, first: Duration::from_millis(500), max: Duration::from_secs(8) }
    }
}

/// What a try said: done, try again (with why), or give up.
pub enum Try<T> {
    Ok(T),
    Again(String),
    Stop(anyhow::Error),
}

/// Run `f` until it succeeds, gives up, or the tries run out, sleeping between tries (in short
/// steps, so a cancel is quick). `waiting` hears each retry's reason.
pub fn retry<T>(b: Backoff, cancel: &Cancel, waiting: &mut dyn FnMut(&str), mut f: impl FnMut() -> Try<T>) -> Result<T> {
    let mut wait = b.first;
    let mut last = String::new();
    for n in 0..b.tries.max(1) {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        match f() {
            Try::Ok(v) => return Ok(v),
            Try::Stop(e) => return Err(e),
            Try::Again(why) => {
                last = why;
                if n + 1 == b.tries.max(1) {
                    break;
                }
                waiting(&last);
                let until = std::time::Instant::now() + wait;
                while std::time::Instant::now() < until {
                    if cancel.is_cancelled() {
                        return Err(Cancelled.into());
                    }
                    std::thread::sleep(Duration::from_millis(20).min(wait));
                }
                wait = (wait * 2).min(b.max);
            }
        }
    }
    Err(anyhow!("{last} (gave up after {} tries)", b.tries.max(1)))
}

/// Run (or resume) a job: prepare each pending photo, send them in batches, save the job after
/// every batch. Photos already done are skipped; failed ones are tried again.
pub fn run(p: &dyn Publisher, job: &mut Job, jobs: &Path, on: &mut dyn FnMut(&Progress), cancel: &Cancel) -> Report {
    run_with(p, job, jobs, &mut gather::Context::new(), on, cancel)
}

/// [`run`] reading the stores through `ctx` (tests give it their own cull cache).
pub fn run_with(
    p: &dyn Publisher,
    job: &mut Job,
    jobs: &Path,
    ctx: &mut gather::Context,
    on: &mut dyn FnMut(&Progress),
    cancel: &Cancel,
) -> Report {
    for i in job.items.iter_mut().filter(|i| i.state == State::Failed) {
        i.state = State::Pending;
        i.error = None;
    }
    let total = job.items.len() as u32;
    let mut prog = Progress { job: job.id.clone(), total, ..Default::default() };
    let finished = |j: &Job| (j.count(State::Done) + j.count(State::Failed)) as u32;
    let mut results: Vec<FileResult> = vec![];
    let mut problem = None;
    let mut cancelled = false;
    let scratch = std::env::temp_dir().join(format!("siftshot-publish-{}-{}", std::process::id(), job.id));
    let _ = save_job(jobs, job);
    let pending: Vec<usize> = (0..job.items.len()).filter(|&i| job.items[i].state == State::Pending).collect();
    'batches: for chunk in pending.chunks(p.batch_size().max(1)) {
        if cancel.is_cancelled() {
            cancelled = true;
            break;
        }
        // Prepare (hash, maybe render, read metadata).
        let mut batch: Vec<(usize, Prepared)> = vec![];
        for &i in chunk {
            if cancel.is_cancelled() {
                cancelled = true;
                break;
            }
            let photo = PathBuf::from(&job.items[i].photo);
            prog.stage = "Preparing".into();
            prog.current = Some(file_name(&photo));
            prog.bytes = 0.0;
            prog.file_bytes = 0.0;
            on(&prog);
            match ctx.prepare(&photo, job.send, &job.share, &job.watermarks, &scratch) {
                Ok(mut pr) => {
                    pr.metadata.bracket = job.items[i].bracket.clone();
                    pr.replaces = job.items[i].replaces.clone();
                    if pr.temporary {
                        job.items[i].note = Some("rendered as a JPEG".into());
                    }
                    batch.push((i, pr));
                }
                Err(e) => {
                    let it = &mut job.items[i];
                    it.state = State::Failed;
                    it.error = Some(format!("{e:#}"));
                    results.push(result_of(it));
                    prog.failed += 1;
                    prog.done = finished(job);
                    on(&prog);
                }
            }
        }
        if batch.is_empty() {
            let _ = save_job(jobs, job);
            if cancelled {
                break;
            }
            continue;
        }
        let items: Vec<Prepared> = batch.iter().map(|(_, pr)| pr.clone()).collect();
        prog.stage = "Uploading".into();
        let base = prog.clone();
        let mut onb = |name: &str, sent: u64, size: u64| {
            let mut q = base.clone();
            q.stage = "Uploading".into();
            q.current = Some(name.to_string());
            q.bytes = sent as f64;
            q.file_bytes = size as f64;
            on(&q);
        };
        let out = p.send(&job.destination, &items, &job.share, &mut onb, cancel);
        for (_, pr) in &batch {
            if pr.temporary {
                let _ = std::fs::remove_file(&pr.file);
            }
        }
        match out {
            Ok(outs) => {
                for ((i, _), o) in batch.iter().zip(outs.into_iter().map(Some).chain(std::iter::repeat(None))) {
                    let it = &mut job.items[*i];
                    match o {
                        Some(Outcome::Done { remote_id, duplicate, replaced }) => {
                            it.state = State::Done;
                            it.remote_id = remote_id;
                            it.duplicate = duplicate;
                            it.replaced = replaced;
                            it.error = None;
                        }
                        Some(Outcome::Failed(e)) => {
                            it.state = State::Failed;
                            it.error = Some(e);
                        }
                        None => {
                            it.state = State::Failed;
                            it.error = Some("the destination didn't answer for this photo".into());
                        }
                    }
                    results.push(result_of(it));
                }
                // Remember which destination photo each local photo became (for replacing later).
                let done: Vec<records::Record> = batch
                    .iter()
                    .filter_map(|(i, pr)| {
                        let it = &job.items[*i];
                        let remote = it.remote_id.clone().filter(|_| it.state == State::Done)?;
                        Some(records::Record::new(&job.server, &job.destination.id, &it.photo, &remote, &pr.content_hash, &pr.file_name))
                    })
                    .collect();
                if let Err(e) = records::remember(&records::path_beside(jobs), done) {
                    tracing::warn!("publish records: {e:#}");
                }
            }
            Err(e) if e.is::<Cancelled>() => {
                cancelled = true;
                let _ = save_job(jobs, job);
                break 'batches;
            }
            Err(e) if e.is::<Fatal>() => {
                problem = Some(e.to_string());
                let _ = save_job(jobs, job);
                break 'batches;
            }
            Err(e) => {
                for (i, _) in &batch {
                    let it = &mut job.items[*i];
                    it.state = State::Failed;
                    it.error = Some(format!("{e:#}"));
                    results.push(result_of(it));
                }
            }
        }
        prog.failed = job.count(State::Failed) as u32;
        prog.done = finished(job);
        prog.stage = String::new();
        prog.current = None;
        on(&prog);
        let _ = save_job(jobs, job);
        if cancelled {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    if cancel.is_cancelled() {
        cancelled = true;
    }
    // A job with nothing left to try is forgotten; one with failures or pending photos stays to resume.
    if job.finished() && job.count(State::Failed) == 0 && job.held.is_empty() {
        forget_job(jobs, &job.id);
    }
    let sent = results.iter().filter(|r| r.ok && !r.duplicate && !r.replaced).count() as u32;
    let replaced = results.iter().filter(|r| r.ok && r.replaced).count() as u32;
    let duplicates = results.iter().filter(|r| r.ok && r.duplicate).count() as u32;
    Report {
        job: job.id.clone(),
        sent,
        replaced,
        duplicates,
        failed: results.iter().filter(|r| !r.ok).count() as u32,
        pending: job.count(State::Pending) as u32,
        cancelled,
        problem,
        results,
        url: job.destination.url.clone(),
    }
}

fn result_of(it: &ItemState) -> FileResult {
    FileResult {
        photo: it.photo.clone(),
        ok: it.state == State::Done,
        duplicate: it.duplicate,
        replaced: it.replaced,
        remote_id: it.remote_id.clone(),
        error: it.error.clone(),
        note: it.note.clone(),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The name a sign-in is listed under at the destination: "Siftshot on <computer>".
pub fn client_name() -> String {
    let host = crate::config::Settings::load().sync.device_name;
    let host = host.trim();
    if host.is_empty() { "Siftshot".into() } else { format!("Siftshot on {host}") }
}

/// The publisher for `id` at `server`, keeping secrets in `store`; `poll` checks a sign-in for
/// approval this often instead of at the destination's interval (UI tests).
pub fn publisher(id: &str, server: &str, store: Box<dyn SecretStore>, poll: Option<Duration>) -> Result<Box<dyn Publisher>> {
    match id {
        "nexxara" => {
            let n = nexxara::Nexxara::new(server, store);
            Ok(Box::new(match poll {
                Some(p) => n.with_poll(p),
                None => n,
            }))
        }
        _ => Err(anyhow!("Siftshot can't publish to {id:?} (known: nexxara)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_backs_off_then_gives_up_or_succeeds() {
        let c = Cancel::new();
        let b = Backoff { tries: 4, first: Duration::from_millis(1), max: Duration::from_millis(4) };
        let mut n = 0;
        let mut waits = vec![];
        let r: Result<u32> = retry(b, &c, &mut |w| waits.push(w.to_string()), || {
            n += 1;
            if n < 3 { Try::Again(format!("busy {n}")) } else { Try::Ok(n) }
        });
        assert_eq!(r.unwrap(), 3);
        assert_eq!(waits, ["busy 1", "busy 2"]);
        let r: Result<u32> = retry(b, &c, &mut |_| {}, || Try::Again("down".into()));
        assert!(r.unwrap_err().to_string().contains("gave up after 4 tries"));
        let r: Result<u32> = retry(b, &c, &mut |_| {}, || Try::Stop(anyhow!("no")));
        assert_eq!(r.unwrap_err().to_string(), "no");
        c.cancel();
        let r: Result<u32> = retry(b, &c, &mut |_| {}, || Try::Ok(1));
        assert!(r.unwrap_err().is::<Cancelled>());
    }

    #[test]
    fn jobs_round_trip_and_only_unfinished_are_listed() {
        let d = tempfile::tempdir().unwrap();
        let dest = Destination {
            id: "e".into(),
            name: "Day 1".into(),
            group: "Co".into(),
            subgroup: "Ev".into(),
            date: None,
            url: None,
            admin_url: None,
            protected: false,
        };
        let mut j = Job::new(
            "nexxara",
            "http://x",
            dest,
            SendAs::Original,
            Share::default(),
            &[PathBuf::from("/a.jpg"), PathBuf::from("/a.jpg"), PathBuf::from("/b.jpg")],
        );
        assert_eq!(j.items.len(), 2, "a photo is listed once");
        save_job(d.path(), &j).unwrap();
        assert_eq!(unfinished_jobs(d.path()).len(), 1);
        for i in &mut j.items {
            i.state = State::Done;
        }
        save_job(d.path(), &j).unwrap();
        assert!(unfinished_jobs(d.path()).is_empty());
        j.items[0].state = State::Failed;
        save_job(d.path(), &j).unwrap();
        assert_eq!(unfinished_jobs(d.path()).len(), 1, "a failure can be tried again");
        assert_eq!(load_job(d.path(), &j.id).unwrap().id, j.id);
        assert!(load_job(d.path(), "../x").is_err());
    }
}
