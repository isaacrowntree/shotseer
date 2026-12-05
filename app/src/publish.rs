//! Publish to Nexxara (ADR 0021 §3): sign-in by device code (the browser opens Nexxara's approval
//! page; the token goes to the OS keychain), the galleries the user may upload to, and a publish
//! run in the background with progress, per-photo results, cancel and resume. The work is
//! `shotseer::publish`.
//!
//! Under `SHOTSEER_TEST_INSTANCE` nothing reaches the real keychain or the browser: secrets go to
//! `SHOTSEER_TEST_KEYCHAIN` (or a scratch file beside the test settings), the server is
//! `SHOTSEER_TEST_NEXXARA` (the UI test's fake on loopback), a sign-in is checked every 200 ms, and
//! the address that would open is written to `publish-opened` beside the settings.
//!
//! Live publishing (stream LIVEPUB, `shotseer::publish::live`): while tethering, with it switched on
//! for a gallery, a session follows the tether receiver: the frames you pick
//! go through one resumable job with the Publish sheet's choices; Pause pauses it; switching
//! tethering off finishes what's queued and leaves anything unsent for Resume.

use crate::prelude::*;
use shotseer::publish::{self, Account, Cancel, Destination, DeviceCode, Job, Report, SendAs, Share};

macro_rules! publish_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            publish::publish_status,
            publish::publish_sign_in,
            publish::publish_sign_in_cancel,
            publish::publish_sign_out,
            publish::publish_destinations,
            publish::publish_plan,
            publish::publish_start,
            publish::publish_resume,
            publish::publish_cancel,
            publish::publish_forget,
            publish::publish_open,
            publish::publish_live_status,
            publish::publish_live_set,
            publish::publish_live_retry,
        ] $($rest)*)
    };
}
pub(crate) use publish_commands;

/// An unfinished publish, for "Resume".
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct PublishJobInfo {
    pub id: String,
    pub destination: Destination,
    pub left: u32,
    pub total: u32,
}

/// What the Publish sheet opens with.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct PublishStatus {
    pub server: String,
    pub account: Option<Account>,
    /// A publish is running now.
    pub running: bool,
    pub jobs: Vec<PublishJobInfo>,
    pub send: SendAs,
    pub share: Share,
    pub last_destination: Option<String>,
    /// Brackets sent to each gallery (edition id → names, the last used first).
    pub brackets: std::collections::BTreeMap<String, Vec<String>>,
    /// Your watermarks (Settings › Watermarks): the sheet's "watermarks" tick lays those that are on.
    pub watermarks: Vec<shotseer::develop::export::watermark::SavedWatermark>,
}

/// How a sign-in ended.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct SignInDone {
    pub account: Option<Account>,
    pub error: Option<String>,
    pub cancelled: bool,
}

static SIGN_IN: Mutex<Option<Cancel>> = Mutex::new(None);
static RUNNING: Mutex<Option<Cancel>> = Mutex::new(None);

fn testing() -> bool {
    std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some()
}

fn server() -> String {
    if testing()
        && let Ok(u) = std::env::var("SHOTSEER_TEST_NEXXARA")
    {
        return u;
    }
    Settings::load().publish.nexxara_url
}

pub(crate) fn store() -> Box<dyn shotseer::publish::SecretStore> {
    if testing() && std::env::var_os("SHOTSEER_TEST_KEYCHAIN").is_none() {
        return Box::new(publish::secrets::FileStore::new(Settings::path().with_file_name("test-secrets.json")));
    }
    publish::secrets::default_store()
}

fn nexxara(server: &str) -> Res<Box<dyn publish::Publisher>> {
    let poll = testing().then(|| Duration::from_millis(200));
    publish::publisher("nexxara", server, store(), poll).map_err(err)
}

fn open_url(app: &AppHandle, url: &str) -> Res<()> {
    if testing() {
        let _ = std::fs::write(Settings::path().with_file_name("publish-opened"), url);
        return Ok(());
    }
    app.opener().open_url(url, None::<&str>).map_err(err)
}

fn jobs_info() -> Vec<PublishJobInfo> {
    publish::unfinished_jobs(&publish::jobs_dir())
        .into_iter()
        .map(|j| PublishJobInfo {
            left: (j.count(publish::State::Pending) + j.count(publish::State::Failed)) as u32,
            total: j.items.len() as u32,
            id: j.id,
            destination: j.destination,
        })
        .collect()
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn publish_status() -> Res<PublishStatus> {
    tauri::async_runtime::spawn_blocking(|| {
        let s = server();
        let account = nexxara(&s)?.account().map_err(err)?;
        let all = Settings::load();
        let p = all.publish;
        Ok(PublishStatus {
            server: s,
            account,
            running: RUNNING.lock().unwrap_or_else(|p| p.into_inner()).is_some(),
            jobs: jobs_info(),
            send: p.send,
            share: p.share,
            last_destination: p.last_destination,
            brackets: p.brackets,
            watermarks: all.watermarks,
        })
    })
    .await
    .map_err(err)?
}

/// Start signing in: returns the code to show (and opens Nexxara's page); `publish-sign-in` says
/// how it ended.
#[tauri::command]
#[specta::specta]
pub(crate) async fn publish_sign_in(app: AppHandle) -> Res<DeviceCode> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = server();
        let p = nexxara(&s)?;
        let code = p.begin_sign_in(&publish::client_name()).map_err(err)?;
        let cancel = Cancel::new();
        if let Some(old) = SIGN_IN.lock().unwrap_or_else(|p| p.into_inner()).replace(cancel.clone()) {
            old.cancel();
        }
        let c = code.clone();
        let app2 = app.clone();
        std::thread::spawn(move || {
            let r = p.finish_sign_in(&c, &cancel);
            let cancelled = cancel.is_cancelled();
            let done = match r {
                Ok(a) => SignInDone { account: Some(a), error: None, cancelled: false },
                Err(e) => SignInDone { account: None, error: (!cancelled).then(|| err(e).to_string()), cancelled },
            };
            let _ = PublishSignInEvent(done).emit(&app2);
        });
        let _ = open_url(&app, &code.verification_uri_complete);
        Ok(code)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) fn publish_sign_in_cancel() {
    if let Some(c) = SIGN_IN.lock().unwrap_or_else(|p| p.into_inner()).take() {
        c.cancel();
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn publish_sign_out() -> Res<()> {
    tauri::async_runtime::spawn_blocking(|| nexxara(&server())?.sign_out().map_err(err)).await.map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn publish_destinations() -> Res<Vec<Destination>> {
    tauri::async_runtime::spawn_blocking(|| nexxara(&server())?.destinations().map_err(err)).await.map_err(err)?
}

fn launch(app: AppHandle, mut job: Job) -> Res<()> {
    let p = publish::publisher(&job.publisher, &job.server, store(), None).map_err(err)?;
    let cancel = {
        let mut r = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        if r.is_some() {
            return Err("Shotseer is already publishing.".into());
        }
        let c = Cancel::new();
        *r = Some(c.clone());
        c
    };
    std::thread::spawn(move || {
        let mut last = std::time::Instant::now() - Duration::from_secs(1);
        let rep: Report = publish::run(
            p.as_ref(),
            &mut job,
            &publish::jobs_dir(),
            &mut |pr| {
                // Byte progress at most ~10 times a second; stage changes always.
                if pr.stage == "Uploading" && last.elapsed() < Duration::from_millis(100) {
                    return;
                }
                last = std::time::Instant::now();
                let _ = PublishProgressEvent(pr.clone()).emit(&app);
            },
            &cancel,
        );
        *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let _ = PublishDoneEvent(rep).emit(&app);
    });
    Ok(())
}

/// Publish photos (the shots' main files) to `destination` in the background:
/// `publish-progress` as it goes, `publish-done` with each photo's result. The choices are kept
/// for next time. Returns the job's id (to resume it).
/// The photos to send, read from the sheet's list.
fn files_of(photos: &[String]) -> Res<Vec<PathBuf>> {
    let files: Vec<PathBuf> = photos.iter().filter_map(|p| local_path(p)).collect();
    if files.is_empty() {
        return Err("No photos to publish.".into());
    }
    Ok(files)
}

fn marks_for(watermark: bool) -> Res<Vec<shotseer::develop::export::Watermark>> {
    let s = Settings::load();
    let mark = if watermark { shotseer::develop::export::watermark::active(&s.watermarks).map_err(err)? } else { vec![] };
    if watermark && mark.is_empty() {
        return Err("No watermark is on: add yours in Settings › Watermarks.".into());
    }
    Ok(mark)
}

/// The Publish sheet's summary before sending (stream UICLUB, `upload --dry-run`'s plan): how many
/// photos go as new, how many replace the gallery's photo they were sent as (changed since), how
/// many are there as they are (not sent), and whether the gallery already has photos from Shotseer
/// (then "Replace changed photos" starts on).
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct PublishPlanView {
    pub new: u32,
    pub replace: u32,
    pub unchanged: u32,
    /// Matched but changed photos that go as new ones because replacing is off.
    pub changed: u32,
    pub gallery_photos: u32,
    pub from_shotseer: bool,
}

fn plan_view(items: &[publish::replace::Item], remote: &[publish::RemotePhoto], from_shotseer: bool) -> PublishPlanView {
    let c = publish::replace::counts(items);
    let changed = items.iter().filter(|i| i.action == publish::replace::Action::New && i.remote_id.is_some()).count() as u32;
    PublishPlanView { new: c.new, replace: c.replace, unchanged: c.skip, changed, gallery_photos: remote.len() as u32, from_shotseer }
}

/// Plan sending `photos` to gallery `edition` (reads the gallery's photos; keys without rendering).
#[tauri::command]
#[specta::specta]
pub(crate) async fn publish_plan(
    edition: String,
    photos: Vec<String>,
    send: SendAs,
    watermark: bool,
    replace: bool,
) -> Res<PublishPlanView> {
    tauri::async_runtime::spawn_blocking(move || {
        let files = files_of(&photos)?;
        let marks = marks_for(watermark)?;
        let s = server();
        let p = nexxara(&s)?;
        let (items, remote) = publish::replace::plan_against(p.as_ref(), &s, &edition, &files, send, &marks, replace).map_err(err)?;
        let from = publish::replace::has_shotseer_photos(&s, &edition, &remote);
        Ok(plan_view(&items, &remote, from))
    })
    .await
    .map_err(err)?
}

/// What [`publish_start`] began.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct PublishStarted {
    /// The job's id (to resume it); None when nothing needed sending.
    pub job: Option<String>,
    pub plan: PublishPlanView,
}

#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments, reason = "one per choice of the sheet")]
pub(crate) async fn publish_start(
    app: AppHandle,
    destination: Destination,
    photos: Vec<String>,
    send: SendAs,
    share: Share,
    watermark: bool,
    bracket: Option<String>,
    replace: bool,
) -> Res<PublishStarted> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut files = files_of(&photos)?;
        let mark = marks_for(watermark)?;
        let bracket = bracket.map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
        let named = match &bracket {
            Some(b) => Some(publish::Bracket::named(b).ok_or("That bracket name has no letters or digits.")?),
            None => None,
        };
        // The gallery's photos first (contract v1.2): unchanged ones don't go; changed ones replace
        // the photo they were sent as when replacing is on.
        let s = server();
        let p = nexxara(&s)?;
        // The gallery unreadable now (offline, a hiccup): everything goes as planned new; the job
        // retries and resumes as before, and what's already there comes back as a duplicate.
        let (items, remote) = match publish::replace::plan_against(p.as_ref(), &s, &destination.id, &files, send, &mark, replace) {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("publish: couldn't read the gallery first, sending every photo: {e:#}");
                let all = files
                    .iter()
                    .map(|f| publish::replace::Item {
                        photo: f.display().to_string(),
                        action: publish::replace::Action::New,
                        remote_id: None,
                        matched_by: None,
                        content_hash: String::new(),
                        file_name: String::new(),
                        note: None,
                    })
                    .collect();
                (all, vec![])
            }
        };
        let _ = publish::replace::remember_matches(&s, &destination.id, &items, &remote, true);
        let plan = plan_view(&items, &remote, publish::replace::has_shotseer_photos(&s, &destination.id, &remote));
        let going: std::collections::HashSet<&str> =
            items.iter().filter(|i| i.action != publish::replace::Action::Skip).map(|i| i.photo.as_str()).collect();
        files.retain(|f| going.contains(f.display().to_string().as_str()));
        let replaces: HashMap<PathBuf, String> = items
            .iter()
            .filter(|i| i.action == publish::replace::Action::Replace)
            .filter_map(|i| Some((PathBuf::from(&i.photo), i.remote_id.clone()?)))
            .collect();
        let mut st = Settings::load();
        st.publish.send = send;
        st.publish.share = share;
        st.publish.last_destination = Some(destination.id.clone());
        if let Some(b) = &bracket {
            st.publish.remember_bracket(&destination.id, b);
        }
        let _ = st.save();
        if files.is_empty() {
            return Ok(PublishStarted { job: None, plan });
        }
        let brackets: HashMap<PathBuf, publish::Bracket> = match named {
            Some(b) => files.iter().map(|f| (f.clone(), b.clone())).collect(),
            None => HashMap::new(),
        };
        let job = Job::new("nexxara", &s, destination, send, share, &files)
            .with_watermarks(mark)
            .with_brackets(&brackets)
            .with_replacements(&replaces);
        let id = job.id.clone();
        launch(app, job)?;
        Ok(PublishStarted { job: Some(id), plan })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) fn publish_resume(app: AppHandle, job: String) -> Res<()> {
    let j = publish::load_job(&publish::jobs_dir(), &job).map_err(err)?;
    launch(app, j)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn publish_cancel() {
    if let Some(c) = RUNNING.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        c.cancel();
    }
}

/// Drop an unfinished publish (what was sent stays on Nexxara).
#[tauri::command]
#[specta::specta]
pub(crate) fn publish_forget(job: String) {
    publish::forget_job(&publish::jobs_dir(), &job);
}

/// Open a Nexxara page (a gallery, the sign-in page) in the browser.
#[tauri::command]
#[specta::specta]
pub(crate) fn publish_open(app: AppHandle, url: String) -> Res<()> {
    // Only Nexxara's own pages (the webview never gets to open just any address).
    if !url.starts_with(&format!("{}/", server().trim_end_matches('/'))) {
        return Err("Not a Nexxara address.".into());
    }
    open_url(&app, &url)
}

// ---------- live publishing while tethering (stream LIVEPUB) ----------

use shotseer::publish::live::{self, Live, LiveSettings, LiveStatus};

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
/// The last status heard (a session that ended keeps showing its frames until the next one).
static LAST: Mutex<Option<LiveStatus>> = Mutex::new(None);

/// What the tether bar's Live control shows: the choice, and the session's state.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct LiveInfo {
    pub settings: LivePublishChoice,
    pub status: LiveStatus,
    /// What goes with each frame: the Publish sheet's choices (People's names only if ticked there).
    pub send: SendAs,
    pub share: Share,
}

/// The live-publish choice as the UI edits it.
#[derive(Clone, Serialize, serde::Deserialize, specta::Type)]
pub(crate) struct LivePublishChoice {
    pub on: bool,
    pub destination: Option<Destination>,
}

fn live_info() -> LiveInfo {
    let ls = LiveSettings::load();
    let status = match LIVE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        Some(l) => l.status(),
        // A session that ended (or is finishing its queue in the background) says so in its last report.
        None => LAST.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_default(),
    };
    let p = Settings::load().publish;
    LiveInfo { settings: LivePublishChoice { on: ls.on, destination: ls.destination }, status, send: p.send, share: p.share }
}

/// Follow tethering (called by `apply_tether`): a session runs while tethering is on and live
/// publishing is chosen for a gallery; it pauses with the tether bar's Pause; when tethering stops (or
/// the gallery changes) it ends, finishing what's queued in the background.
pub(crate) fn live_follow(app: &AppHandle, tethering: bool, paused: bool) {
    let mut ls = LiveSettings::load();
    let want = tethering && ls.on && ls.destination.is_some();
    let mut cur = LIVE.lock().unwrap_or_else(|p| p.into_inner());
    let same = |st: &LiveStatus| st.destination.as_ref().map(|d| &d.id) == ls.destination.as_ref().map(|d| &d.id) && !st.finishing;
    if cur.as_ref().is_some_and(|l| !want || !same(&l.status()))
        && let Some(l) = cur.take()
    {
        drop(l.stop(true)); // finishes in the background; its last reports still reach the bar
        ls.job = None;
        let _ = ls.save();
    }
    if want && cur.is_none() {
        let srv = server();
        let p = match nexxara(&srv) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("live publishing can't start: {e}");
                return;
            }
        };
        let Some(dest) = ls.destination.clone() else { return };
        let all = Settings::load();
        let choice = all.publish;
        let jobs = publish::jobs_dir();
        // Live frames carry your watermarks that are on (there's no tick in the tether bar); one that
        // can't be drawn any more leaves them all off rather than stopping the session.
        let mark = shotseer::develop::export::watermark::active(&all.watermarks).unwrap_or_else(|e| {
            tracing::warn!("live publishing goes without watermarks: {e:#}");
            vec![]
        });
        let job = live::session_job(ls.job.as_deref(), &jobs, "nexxara", &srv, dest, choice.send, choice.share).with_watermarks(mark);
        ls.job = Some(job.id.clone());
        let _ = ls.save();
        let opts = live::Options::default();
        let app2 = app.clone();
        *cur = Some(Live::start(p, job, jobs, opts, move |st| {
            *LAST.lock().unwrap_or_else(|p| p.into_inner()) = Some(st.clone());
            let _ = PublishLiveEvent(st.clone()).emit(&app2);
        }));
    }
    if let Some(l) = cur.as_ref() {
        l.pause(paused);
    }
}

/// The importer filed a batch while tethering.
pub(crate) fn live_arrived(paths: &[String]) {
    if let Some(l) = LIVE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        l.arrived(&paths.iter().map(PathBuf::from).collect::<Vec<_>>());
    }
}

/// A flag changed: frames waiting for a pick are looked at again.
pub(crate) fn live_recheck() {
    if let Some(l) = LIVE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        l.recheck();
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) fn publish_live_status() -> LiveInfo {
    live_info()
}

/// Switch live publishing (the frames you pick) on or off for a gallery. Applies at once while
/// tethering (a change of gallery starts a new session; the old one finishes its queue).
#[tauri::command]
#[specta::specta]
pub(crate) async fn publish_live_set(app: AppHandle, choice: LivePublishChoice) -> Res<LiveInfo> {
    if choice.on && choice.destination.is_none() {
        return Err("Choose a gallery first.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut ls = LiveSettings::load();
        ls.on = choice.on;
        ls.destination = choice.destination;
        ls.save().map_err(err)?;
        crate::tether::apply_tether(&app);
        Ok(live_info())
    })
    .await
    .map_err(err)?
}

/// Try failed frames now (back online).
#[tauri::command]
#[specta::specta]
pub(crate) fn publish_live_retry() {
    if let Some(l) = LIVE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        l.retry();
    }
}
