//! Publishing (`publish nexxara signin|signout|status|destinations|create-edition|edition-watermark|
//! upload|match|jobs|live`, ADR 0021 §3; Nexxara contract v1.2 in docs/publish/nexxara.md).

use crate::*;
use siftshot::publish::{
    self, Bracket, Cancel, Company, CreatedEdition, EditionWatermark, Job, NewEdition, Progress, Publisher, Report, SendAs, Share,
    WatermarkSet,
};
use std::collections::HashMap;
use std::path::Path;

/// Which Nexxara: `--server`, else `SIFTSHOT_NEXXARA_URL`, else Settings (production by default).
fn server(given: Option<String>) -> String {
    given
        .or_else(|| std::env::var("SIFTSHOT_NEXXARA_URL").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| Settings::load().publish.nexxara_url)
}

fn nexxara(server_url: &str) -> Result<Box<dyn Publisher>> {
    publish::publisher("nexxara", server_url, publish::secrets::default_store(), None)
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(url).status();
    if r.is_err() {
        eprintln!("Open this address in your browser: {url}");
    }
}

pub fn signin(server_url: Option<String>, no_browser: bool) -> Result<()> {
    let json = out::json();
    let s = server(server_url);
    let p = nexxara(&s)?;
    let code = p.begin_sign_in(&publish::client_name())?;
    if json {
        out::event(
            "code",
            &serde_json::json!({ "userCode": code.user_code, "verificationUri": code.verification_uri, "verificationUriComplete": code.verification_uri_complete, "expiresIn": code.expires_in }),
        );
    } else {
        println!("To let Siftshot upload to {}, approve this code there while signed in:", s);
        println!();
        println!("    {}", code.user_code);
        println!();
        println!("{}", code.verification_uri_complete);
    }
    if !no_browser {
        open_browser(&code.verification_uri_complete);
    }
    let cancel = Cancel::new();
    let c2 = cancel.clone();
    cli::tools::ctrlc_like(move || c2.cancel());
    let acc = p.finish_sign_in(&code, &cancel)?;
    if json {
        out::event("signed_in", &serde_json::json!({ "account": acc }));
    } else {
        println!(
            "Signed in as {} ({}). The token is in {}.",
            acc.name.as_deref().unwrap_or(&acc.email),
            acc.email,
            if acc.stored == publish::Stored::Keychain { "the keychain" } else { "a private file (no keychain here)" }
        );
    }
    Ok(())
}

pub fn signout(server_url: Option<String>) -> Result<()> {
    let s = server(server_url);
    nexxara(&s)?.sign_out()?;
    say!("Signed out here. To revoke the sign-in itself, use Connected apps in your Nexxara profile.");
    if out::json() {
        out::emit("publish nexxara signout", &serde_json::json!({ "server": s, "signed_out": true }))?;
    }
    Ok(())
}

pub fn status(server_url: Option<String>) -> Result<()> {
    let s = server(server_url);
    let acc = nexxara(&s)?.account()?;
    if out::json() {
        out::emit("publish nexxara status", &serde_json::json!({ "server": s, "account": acc }))?;
    } else {
        match acc {
            Some(a) => println!("Signed in to {s} as {} ({}).", a.name.as_deref().unwrap_or(&a.email), a.email),
            None => println!("Not signed in to {s}: siftshot publish nexxara signin"),
        }
    }
    Ok(())
}

pub fn destinations(server_url: Option<String>) -> Result<()> {
    let p = nexxara(&server(server_url))?;
    let d = p.destinations()?;
    let companies = p.companies().unwrap_or_default();
    if out::json() {
        return out::emit("publish nexxara destinations", &serde_json::json!({ "destinations": d, "companies": companies }));
    }
    if d.is_empty() {
        println!("There's no gallery you can upload to.");
    }
    if !companies.is_empty() {
        let names: Vec<&str> = companies.iter().map(|c| c.name.as_str()).collect();
        println!("You can create galleries in: {} (siftshot publish nexxara create-edition)", names.join(", "));
    }
    for x in &d {
        println!(
            "{:<38} {} › {} › {}{}{}",
            x.id,
            x.group,
            x.subgroup,
            x.name,
            x.date.as_deref().map(|d| format!(" ({d})")).unwrap_or_default(),
            if x.protected { " [password]" } else { "" }
        );
    }
    Ok(())
}

/// Picked photos under `dir` (a day, a segment or a whole library).
pub fn picks_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let root = if dir.join(siftshot::library::STATE_DIR).is_dir() {
        dir.to_path_buf()
    } else {
        siftshot::library::root_of(&dir.join("x")).ok_or_else(|| anyhow::anyhow!("{} isn't in a siftshot library", dir.display()))?
    };
    let mut v: Vec<PathBuf> = siftshot::library::load_flags(&root)
        .into_iter()
        .filter(|(_, f)| f == "pick")
        .filter_map(|(rel, _)| siftshot::relpath::RelPath::parse(&rel).ok().map(|r| r.to_abs(&root)))
        .filter(|p| p.starts_with(dir) && p.is_file())
        .collect();
    v.sort();
    Ok(v)
}

/// `--watermark`: your watermarks that are on, or a usage error when none is.
fn saved_watermark(tick: bool) -> Result<Vec<siftshot::develop::export::Watermark>> {
    if !tick {
        return Ok(vec![]);
    }
    let marks = siftshot::develop::export::watermark::active(&siftshot::config::Settings::load().watermarks)
        .map_err(|e| fail(Code::Usage, format!("--watermark: {e:#}")))?;
    if marks.is_empty() {
        return Err(fail_hint(
            Code::Usage,
            "--watermark: no watermark is on",
            "siftshot watermark add logo.png (or Settings › Watermarks)",
        ));
    }
    Ok(marks)
}

/// `--bracket` (every photo) and `--brackets <manifest.json>` (per photo): each photo's bracket.
/// The manifest maps a file (relative to the manifest's folder, or absolute) to a bracket name, or
/// to `{ "name", "key"?, "order"? }`; its files are uploaded too. A file in the manifest wins over
/// `--bracket`.
pub fn brackets_for(photos: &mut Vec<PathBuf>, all: Option<&str>, manifest: Option<&Path>) -> Result<HashMap<PathBuf, Bracket>> {
    let named = |name: &str, what: &str| {
        Bracket::named(name).ok_or_else(|| {
            fail(Code::Usage, format!("{what}: {name:?} isn't a usable bracket name (1 to 200 characters, some letters or digits)"))
        })
    };
    let mut out = HashMap::new();
    if let Some(m) = manifest {
        let text = std::fs::read_to_string(m).map_err(|e| fail(Code::NotFound, format!("--brackets {}: {e}", m.display())))?;
        let v: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| fail(Code::Usage, format!("--brackets {}: not JSON ({e})", m.display())))?;
        let Some(map) = v.as_object() else {
            return Err(fail(Code::Usage, "--brackets: the manifest is a JSON object of file → bracket name"));
        };
        let base = m.parent().map(Path::to_path_buf).unwrap_or_default();
        for (file, b) in map {
            let path = if Path::new(file).is_absolute() { PathBuf::from(file) } else { base.join(file) };
            let path = path.canonicalize().map_err(|e| fail(Code::NotFound, format!("--brackets: {file}: {e}")))?;
            let bracket = match b {
                serde_json::Value::String(n) => named(n, file)?,
                serde_json::Value::Object(o) => {
                    let name = o.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    let mut br = named(name, file)?;
                    if let Some(k) = o.get("key").and_then(|k| k.as_str()) {
                        let key = publish::bracket_key(k);
                        if key.is_empty() {
                            return Err(fail(Code::Usage, format!("--brackets: {file}: key {k:?} has no letters or digits")));
                        }
                        br.key = key;
                    }
                    if let Some(n) = o.get("order") {
                        br.order = Some(n.as_u64().filter(|n| *n <= 100_000).ok_or_else(|| {
                            fail(Code::Usage, format!("--brackets: {file}: order must be a whole number from 0 to 100000"))
                        })? as u32);
                    }
                    br
                }
                _ => return Err(fail(Code::Usage, format!("--brackets: {file}: give a bracket name or {{\"name\": …}}"))),
            };
            if !photos.contains(&path) {
                photos.push(path.clone());
            }
            out.insert(path, bracket);
        }
    }
    if let Some(name) = all {
        let b = named(name, "--bracket")?;
        for p in photos.iter() {
            out.entry(p.clone()).or_insert_with(|| b.clone());
        }
    }
    Ok(out)
}

/// What `publish nexxara upload` was asked.
pub struct UploadArgs {
    pub edition: Option<String>,
    pub picks: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub send: String,
    pub share: Share,
    pub watermark: bool,
    pub resume: Option<String>,
    pub bracket: Option<String>,
    pub brackets: Option<PathBuf>,
    pub replace: bool,
    pub dry_run: bool,
}

/// Your photos matched to a gallery's (contract v1.2): each one new, replace (its file changed
/// since it went: a new edit) or skip (that file is there already), how it was matched, and the
/// counts. `upload --replace|--dry-run`'s `plan` line, and `publish nexxara match`'s answer.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct PublishPlan {
    pub server: String,
    pub edition: String,
    /// Changed photos go as replacements (`--replace`; `match` plans as if).
    pub replace: bool,
    pub counts: publish::replace::Counts,
    /// Photos in the gallery now.
    pub gallery_photos: u32,
    pub items: Vec<publish::replace::Item>,
    /// Matches remembered for `upload --replace` (`match` without --dry-run, and `upload` for the
    /// photos it skips).
    pub recorded: u32,
    pub dry_run: bool,
}

/// Read the gallery's photos and plan `photos` against them (keys computed without rendering).
fn plan_for(
    p: &dyn Publisher,
    server_url: &str,
    edition: &str,
    photos: &[PathBuf],
    send: SendAs,
    marks: &[siftshot::develop::export::Watermark],
    replace: bool,
) -> Result<(Vec<publish::replace::Item>, Vec<publish::RemotePhoto>)> {
    let remote = p.edition_photos(edition).map_err(|e| fail(Code::Failed, format!("reading the gallery's photos: {e:#}")))?;
    if !out::json() {
        eprintln!("Reading {} photos (the gallery has {})…", photos.len(), remote.len());
    }
    let mut locals = vec![];
    for photo in photos {
        let (as_is, content_hash, _) =
            publish::gather::content_key(photo, send, marks).map_err(|e| fail(Code::Failed, format!("{}: {e:#}", photo.display())))?;
        let file_name = publish::gather::sent_name(photo, as_is.as_deref());
        locals.push(publish::replace::Local { photo: photo.clone(), content_hash, file_name });
    }
    let records = publish::records::for_edition(&publish::records::default_path(), server_url, edition);
    Ok((publish::replace::plan(&locals, &remote, &records, replace), remote))
}

/// Remember the matches of `items` whose gallery photo is known (its key as the gallery has it).
fn record_matches(
    server_url: &str,
    edition: &str,
    items: &[publish::replace::Item],
    remote: &[publish::RemotePhoto],
    only_skips: bool,
) -> u32 {
    let recs: Vec<publish::records::Record> = items
        .iter()
        .filter(|i| !only_skips || i.action == publish::replace::Action::Skip)
        .filter_map(|i| {
            let r = remote.iter().find(|r| Some(&r.id) == i.remote_id.as_ref())?;
            let hash = r.content_hash.clone().unwrap_or_else(|| i.content_hash.clone());
            Some(publish::records::Record::new(server_url, edition, &i.photo, &r.id, &hash, &r.file_name))
        })
        .collect();
    let n = recs.len() as u32;
    match publish::records::remember(&publish::records::default_path(), recs) {
        Ok(()) => n,
        Err(e) => {
            eprintln!("Couldn't remember the matches: {e:#}");
            0
        }
    }
}

fn print_plan(plan: &PublishPlan) {
    for i in &plan.items {
        let name = Path::new(&i.photo).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let what = match i.action {
            publish::replace::Action::New => "new    ",
            publish::replace::Action::Replace => "replace",
            publish::replace::Action::Skip => "skip   ",
        };
        let by = match (&i.remote_id, i.matched_by) {
            (Some(id), Some(b)) => format!(" → {id} (by {})", format!("{b:?}").to_lowercase()),
            _ => String::new(),
        };
        println!("{what} {name}{by}{}", i.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default());
    }
    let c = plan.counts;
    println!(
        "{} new, {} to replace, {} to skip (the gallery has {} photos{}).",
        c.new,
        c.replace,
        c.skip,
        plan.gallery_photos,
        if plan.replace { "" } else { "; --replace would replace changed ones" }
    );
}

pub fn upload(server_url: Option<String>, a: UploadArgs) -> Result<()> {
    let json = out::json();
    let jobs = publish::jobs_dir();
    let UploadArgs { edition, picks, files, send, share, watermark, resume, bracket, brackets, replace, dry_run } = a;
    let mut unchanged = 0u32;
    let mut job = match resume {
        Some(_) if bracket.is_some() || brackets.is_some() => {
            return Err(fail(Code::Usage, "--resume keeps the brackets the upload started with: drop --bracket/--brackets"));
        }
        Some(id) => publish::load_job(&jobs, &id)?,
        None => {
            let s = server(server_url.clone());
            let p = nexxara(&s)?;
            let Some(ed) = edition else {
                return Err(fail(Code::Usage, "say which gallery: --edition <id> (siftshot publish nexxara destinations)"));
            };
            let send = SendAs::parse(&send).ok_or_else(|| anyhow::anyhow!("--send takes original, full or web"))?;
            let mut photos: Vec<PathBuf> = files.iter().map(|f| f.canonicalize().unwrap_or_else(|_| f.clone())).collect();
            if let Some(d) = picks {
                photos.extend(picks_in(&d.canonicalize().unwrap_or(d))?);
            }
            let brackets = brackets_for(&mut photos, bracket.as_deref(), brackets.as_deref())?;
            if photos.is_empty() {
                return Err(fail(Code::Usage, "nothing to publish: name photos, or --picks <folder>"));
            }
            let dest = p.destinations()?.into_iter().find(|d| d.id == ed).ok_or_else(|| {
                anyhow::anyhow!("you can't upload to a gallery {ed:?} (siftshot publish nexxara destinations lists the ones you can)")
            })?;
            let marks = saved_watermark(watermark)?;
            let mut replaces = HashMap::new();
            if replace || dry_run {
                let (items, remote) = plan_for(p.as_ref(), &s, &ed, &photos, send, &marks, replace)?;
                let recorded = if dry_run { 0 } else { record_matches(&s, &ed, &items, &remote, true) };
                let plan = PublishPlan {
                    server: s.clone(),
                    edition: ed.clone(),
                    replace,
                    counts: publish::replace::counts(&items),
                    gallery_photos: remote.len() as u32,
                    items,
                    recorded,
                    dry_run,
                };
                if json {
                    out::event("plan", &serde_json::json!({ "plan": plan }));
                } else {
                    print_plan(&plan);
                }
                if dry_run {
                    say!("Dry run: nothing sent.");
                    return Ok(());
                }
                unchanged = plan.counts.skip;
                // Skipped photos don't go at all; the rest go as planned.
                let going: std::collections::HashSet<&str> =
                    plan.items.iter().filter(|i| i.action != publish::replace::Action::Skip).map(|i| i.photo.as_str()).collect();
                photos.retain(|ph| going.contains(ph.display().to_string().as_str()));
                for i in plan.items.iter().filter(|i| i.action == publish::replace::Action::Replace) {
                    if let Some(id) = &i.remote_id {
                        replaces.insert(PathBuf::from(&i.photo), id.clone());
                    }
                }
                if photos.is_empty() {
                    say!("Nothing to send: every photo is in the gallery as it is now.");
                    return Ok(());
                }
            }
            Job::new("nexxara", &s, dest, send, share, &photos).with_watermarks(marks).with_brackets(&brackets).with_replacements(&replaces)
        }
    };
    let p = publish::publisher(&job.publisher, &job.server, publish::secrets::default_store(), None)?;
    let cancel = Cancel::new();
    let c2 = cancel.clone();
    cli::tools::ctrlc_like(move || c2.cancel());
    let mut last = String::new();
    let rep = publish::run(
        p.as_ref(),
        &mut job,
        &jobs,
        &mut |pr: &Progress| {
            if json {
                let line = serde_json::json!({ "progress": pr }).to_string();
                if line != last {
                    out::event("progress", &serde_json::json!({ "progress": pr }));
                    last = line;
                }
            } else if pr.stage.is_empty() {
                eprintln!(
                    "{} of {} done{}",
                    pr.done,
                    pr.total,
                    if pr.failed > 0 { format!(" ({} failed)", pr.failed) } else { String::new() }
                );
            }
        },
        &cancel,
    );
    print_report(&rep, unchanged, json)?;
    if rep.cancelled {
        return Err(fail_hint(Code::Cancelled, "Stopped.", format!("Resume with: siftshot publish nexxara upload --resume {}", rep.job)));
    }
    if let Some(p) = &rep.problem {
        return Err(fail(Code::NotSignedIn, format!("Nexxara ended the upload: {p}")));
    }
    if rep.failed > 0 {
        return Err(fail(Code::PartlyFailed, format!("{} photos failed (resume to retry them)", rep.failed)));
    }
    Ok(())
}

/// `unchanged`: photos `--replace` left out because the gallery already has them exactly as they are
/// now (never sent, so they're not in the job's report, but they belong in its count).
fn print_report(rep: &Report, unchanged: u32, json: bool) -> Result<()> {
    if json {
        out::event("end", &serde_json::json!({ "report": rep, "unchanged": unchanged }));
        return Ok(());
    }
    for r in &rep.results {
        let name = Path::new(&r.photo).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let note = r.note.as_deref().map(|n| format!(" ({n})")).unwrap_or_default();
        match (&r.error, r.duplicate, r.replaced) {
            (Some(e), _, _) => println!("FAILED  {name}: {e}"),
            (None, true, _) => println!("there   {name} (already in the gallery)"),
            (None, false, true) => println!("replaced {name}{note}"),
            (None, false, false) => println!("sent    {name}{note}"),
        }
    }
    println!("{} sent, {} replaced, {} already there, {} failed.", rep.sent, rep.replaced, rep.duplicates + unchanged, rep.failed);
    if let Some(p) = &rep.problem {
        println!("Stopped: {p}");
    }
    if rep.cancelled || rep.problem.is_some() || rep.failed > 0 {
        println!("Resume with: siftshot publish nexxara upload --resume {}", rep.job);
    }
    if let Some(u) = &rep.url {
        println!("Open in Nexxara: {u}");
    }
    Ok(())
}

/// `publish nexxara match`: your photos matched to a gallery's, remembered unless `dry_run`.
pub fn match_photos(
    server_url: Option<String>,
    edition: String,
    picks: Option<PathBuf>,
    files: Vec<PathBuf>,
    send: &str,
    watermark: bool,
    dry_run: bool,
) -> Result<()> {
    let s = server(server_url);
    let p = nexxara(&s)?;
    let send = SendAs::parse(send).ok_or_else(|| fail(Code::Usage, "--send takes original, full or web"))?;
    let mut photos: Vec<PathBuf> = files.iter().map(|f| f.canonicalize().unwrap_or_else(|_| f.clone())).collect();
    if let Some(d) = picks {
        photos.extend(picks_in(&d.canonicalize().unwrap_or(d))?);
    }
    if photos.is_empty() {
        return Err(fail(Code::Usage, "nothing to match: name photos, or --picks <folder>"));
    }
    let marks = saved_watermark(watermark)?;
    let (items, remote) = plan_for(p.as_ref(), &s, &edition, &photos, send, &marks, true)?;
    let recorded = if dry_run { 0 } else { record_matches(&s, &edition, &items, &remote, false) };
    let plan = PublishPlan {
        server: s,
        edition,
        replace: true,
        counts: publish::replace::counts(&items),
        gallery_photos: remote.len() as u32,
        items,
        recorded,
        dry_run,
    };
    if out::json() {
        return out::emit("publish nexxara match", &plan);
    }
    print_plan(&plan);
    if dry_run {
        say!("Dry run: nothing remembered.");
    } else {
        println!("Remembered {} matches for upload --replace.", plan.recorded);
    }
    Ok(())
}

pub fn jobs() -> Result<()> {
    let v = publish::unfinished_jobs(&publish::jobs_dir());
    if out::json() {
        return out::emit("publish nexxara jobs", &serde_json::json!({ "jobs": v }));
    }
    if v.is_empty() {
        println!("No unfinished publishing.");
    }
    for j in v {
        println!(
            "{}  {} › {}: {} of {} left",
            j.id,
            j.destination.subgroup,
            j.destination.name,
            j.count(publish::State::Pending) + j.count(publish::State::Failed),
            j.items.len()
        );
    }
    Ok(())
}

/// One line of `publish nexxara live --json`, besides `tether`'s own lines (`ready`, `received`,
/// `filed`…): `plan` (the gallery, what's sent and shared; with `--dry-run` the only line),
/// `frame` (a frame's state changed: waiting, held, queued, sending, sent, failed, with why), `problem`
/// (sending stopped: signed out, no access, storage full), `stopped` (the job id to `upload --resume`).
#[derive(serde::Serialize, schemars::JsonSchema, Default)]
pub struct PublishLiveEvent {
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<siftshot::publish::live::Frame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
}

/// `publish nexxara live`: tether, and publish each frame that qualifies as it's filed.
#[allow(clippy::too_many_arguments)]
pub fn live(
    server_url: Option<String>,
    edition: String,
    send: &str,
    share: Share,
    watermark: bool,
    source: Option<crate::SourceArg>,
    port: Option<u16>,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    use publish::live::{FrameState, Live, Options};
    let json = out::json();
    let mark = saved_watermark(watermark)?;
    let s = server(server_url);
    let p = nexxara(&s)?;
    let send = SendAs::parse(send).ok_or_else(|| fail(Code::Usage, "--send takes original, full or web"))?;
    let Some(acc) = p.account()? else {
        return Err(fail_hint(Code::NotSignedIn, format!("Not signed in to {s}."), "siftshot publish nexxara signin"));
    };
    let dest = p.destinations()?.into_iter().find(|d| d.id == edition).ok_or_else(|| {
        fail(
            Code::Usage,
            format!("you can't upload to a gallery {edition:?} (siftshot publish nexxara destinations lists the ones you can)"),
        )
    })?;
    let gallery = format!("{} › {} › {}", dest.group, dest.subgroup, dest.name);
    let plan = serde_json::json!({ "server": s, "account": acc.email, "destination": dest, "send": send, "share": share });
    if json {
        out::event("plan", &PublishLiveEvent { event: "plan".into(), plan: Some(plan), dry_run: Some(dry_run), ..Default::default() });
    } else {
        println!("Live publishing to {gallery} as {}: the frames you pick, sent as {}.", acc.email, send.id());
        println!("People's names: {}.", if share.names { "sent (--share-names)" } else { "not sent (--share-names sends them)" });
    }
    if dry_run {
        say!("Dry run: nothing received, nothing sent.");
        return Ok(());
    }
    out::confirm(&format!("Publish the frames you pick to {gallery} as you pick them?"), yes)?;
    let jobs = publish::jobs_dir();
    let job = Job::new("nexxara", &s, dest, send, share, &[]).with_watermarks(mark);
    let id = job.id.clone();
    let shown = std::sync::Mutex::new(std::collections::HashMap::<String, (FrameState, Option<String>)>::new());
    let problem = std::sync::Mutex::new(None::<String>);
    let opts = Options::default();
    let session = Live::start(p, job, jobs, opts, move |st| {
        if let Ok(mut pr) = problem.lock()
            && st.problem.is_some()
            && *pr != st.problem
        {
            pr.clone_from(&st.problem);
            let why = st.problem.clone().unwrap_or_default();
            eprintln!("  Publishing stopped: {why}");
            if out::json() {
                out::event("problem", &PublishLiveEvent { event: "problem".into(), problem: Some(why), ..Default::default() });
            }
        }
        let Ok(mut seen) = shown.lock() else { return };
        for f in st.frames.iter().rev() {
            let now = (f.state, f.why.clone());
            if seen.get(&f.photo) == Some(&now) {
                continue;
            }
            seen.insert(f.photo.clone(), now);
            if out::json() {
                out::event("frame", &PublishLiveEvent { event: "frame".into(), frame: Some(f.clone()), ..Default::default() });
            } else {
                let why = f.why.as_deref().map(|w| format!(": {w}")).unwrap_or_default();
                let state = match f.state {
                    FrameState::Waiting => "waiting",
                    FrameState::Held => "held",
                    FrameState::Queued => "queued",
                    FrameState::Sending => "sending",
                    FrameState::Sent if f.duplicate => "there",
                    FrameState::Sent => "sent",
                    FrameState::Failed => "FAILED",
                };
                eprintln!("  {state:<8} {}{why}", f.name);
            }
        }
    });
    let session = std::sync::Arc::new(std::sync::Mutex::new(Some(session)));
    let on_stop = session.clone();
    cli::tools::ctrlc_like(move || {
        // Stopped: what's queued stays in the job, resumable; frames not picked are let go.
        if let Some(l) = on_stop.lock().ok().and_then(|mut l| l.take()) {
            let _ = l.stop(false).join();
        }
        if out::json() {
            out::event("stopped", &PublishLiveEvent { event: "stopped".into(), job: Some(id.clone()), ..Default::default() });
        }
        if !publish::unfinished_jobs(&publish::jobs_dir()).iter().any(|j| j.id == id) {
            eprintln!("Stopped: everything picked was sent.");
        } else {
            eprintln!("Stopped. Send what's left with: siftshot publish nexxara upload --resume {id}");
        }
        std::process::exit(130);
    });
    let arrivals = session.clone();
    let on_batch: cli::tether::OnBatch = std::sync::Arc::new(move |b: &siftshot::tether::Batch| {
        let paths: Vec<PathBuf> = b.paths.iter().map(PathBuf::from).collect();
        if let Some(l) = arrivals.lock().ok().as_ref().and_then(|l| l.as_ref()) {
            l.arrived(&paths);
        }
    });
    say!("Pick frames in Siftshot (or `siftshot mark --flag pick FILE`) to send them.");
    cli::tether::run_with(port, source, false, Some(on_batch))
}

/// `publish nexxara create-edition --json`: the gallery (created, or the existing one with the same
/// company, event and gallery names), or with `--dry-run` what would be asked for and whether it
/// already exists.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct PublishCreateEditionOut {
    pub server: String,
    pub company: Company,
    pub request: NewEdition,
    /// The gallery (null with --dry-run).
    pub edition: Option<CreatedEdition>,
    /// A gallery you can already upload to with these names (`destinations`' shape), if any.
    pub existing: Option<serde_json::Value>,
    /// The gallery's page, when it's among your destinations.
    pub url: Option<String>,
    pub dry_run: bool,
}

/// `publish nexxara edition-watermark --json`: what was sent (an SVG goes as a PNG drawn from it)
/// and, unless `--dry-run`, the watermark as Nexxara stored it.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct PublishEditionWatermarkOut {
    pub server: String,
    pub edition: String,
    pub file: String,
    pub content_type: String,
    pub bytes: u64,
    /// The file was an SVG, drawn as a PNG (Nexxara's overlay doesn't draw SVG).
    pub rasterised: bool,
    pub position: String,
    pub opacity: f32,
    pub watermark: Option<WatermarkSet>,
    pub dry_run: bool,
}

fn same_name(a: &str, b: &str) -> bool {
    let n = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    n(a) == n(b)
}

/// `--company`: an id or a name from the companies you may create galleries in ("none" for an
/// event of your own); without it, your one company if you have exactly one.
fn pick_company(list: &[Company], given: Option<&str>) -> Result<Company> {
    let names = || list.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", ");
    match given.map(str::trim) {
        None => {
            let real: Vec<&Company> = list.iter().filter(|c| c.id.is_some()).collect();
            match real.as_slice() {
                [one] => Ok((*one).clone()),
                _ => Err(fail_hint(
                    Code::Usage,
                    "say which company: --company <id or name>",
                    format!("you can create galleries in: {}", names()),
                )),
            }
        }
        Some(g) if ["none", "no company", "personal"].contains(&g.to_lowercase().as_str()) => {
            Ok(Company { id: None, name: "No company".into() })
        }
        Some(g) => list.iter().find(|c| c.id.as_deref() == Some(g) || same_name(&c.name, g)).cloned().ok_or_else(|| {
            fail_hint(Code::NotFound, format!("you can't create galleries in a company {g:?}"), format!("you can in: {}", names()))
        }),
    }
}

#[derive(Default)]
pub struct CreateEditionArgs {
    pub company: Option<String>,
    pub event: Option<String>,
    pub event_id: Option<String>,
    pub edition: String,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub timezone: Option<String>,
    pub dry_run: bool,
    pub yes: bool,
}

/// `publish nexxara create-edition`: a gallery to upload to, made (with its event) if it isn't there.
pub fn create_edition(server_url: Option<String>, a: CreateEditionArgs) -> Result<()> {
    let s = server(server_url);
    let p = nexxara(&s)?;
    if p.account()?.is_none() {
        return Err(fail_hint(Code::NotSignedIn, format!("Not signed in to {s}."), "siftshot publish nexxara signin"));
    }
    if a.event.is_some() == a.event_id.is_some() {
        return Err(fail(Code::Usage, "name the event: --event \"…\" (or --event-id <id>)"));
    }
    if a.edition.trim().is_empty() {
        return Err(fail(Code::Usage, "--edition needs a name"));
    }
    let company = pick_company(&p.companies()?, a.company.as_deref())?;
    let request = NewEdition {
        company_id: company.id.clone(),
        event_name: a.event.as_ref().map(|e| e.trim().to_string()),
        event_id: a.event_id.clone(),
        edition_name: a.edition.trim().to_string(),
        starts_at: a.starts.clone(),
        ends_at: a.ends.clone(),
        timezone: a.timezone.clone(),
    };
    let dests = p.destinations()?;
    let existing = a.event.as_deref().and_then(|ev| {
        dests.iter().find(|d| same_name(&d.group, &company.name) && same_name(&d.subgroup, ev) && same_name(&d.name, &request.edition_name))
    });
    let label = format!("{} › {} › {}", company.name, a.event.as_deref().or(a.event_id.as_deref()).unwrap_or(""), request.edition_name);
    let mut o = PublishCreateEditionOut {
        server: s.clone(),
        company: company.clone(),
        request: request.clone(),
        edition: None,
        existing: existing.map(|d| serde_json::to_value(d).unwrap_or_default()),
        url: existing.and_then(|d| d.url.clone()),
        dry_run: a.dry_run,
    };
    if a.dry_run {
        if out::json() {
            return out::emit("publish nexxara create-edition", &o);
        }
        match existing {
            Some(d) => println!("{label} exists already ({}): nothing would be created.", d.id),
            None => println!("Would create {label} on {s}."),
        }
        say!("Dry run: nothing created.");
        return Ok(());
    }
    if existing.is_none() {
        out::confirm(&format!("Create the gallery {label} on {s}?"), a.yes)?;
    }
    let made = p.create_edition(&request).map_err(|e| fail(Code::Failed, format!("Nexxara didn't create the gallery: {e:#}")))?;
    o.url = p.destinations().ok().and_then(|d| d.into_iter().find(|d| d.id == made.id)).and_then(|d| d.url).or(o.url);
    if out::json() {
        o.edition = Some(made);
        return out::emit("publish nexxara create-edition", &o);
    }
    println!("{} {label}: {}", if made.created { "Created" } else { "Already there:" }, made.id);
    if let Some(u) = &o.url {
        println!("{u}");
    }
    println!("Upload to it with: siftshot publish nexxara upload --edition {} …", made.id);
    Ok(())
}

/// The longest edge an SVG gallery watermark is drawn at (the image worker scales it down).
const SVG_WATERMARK_WIDTH: u32 = 1600;
/// Nexxara takes gallery watermarks up to this size.
const MAX_GALLERY_WATERMARK: usize = 5 * 1024 * 1024;

/// What a picture file is, by its bytes.
fn picture_kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if String::from_utf8_lossy(&b[..b.len().min(1024)]).contains("<svg") {
        Some("image/svg+xml")
    } else {
        None
    }
}

/// `publish nexxara edition-watermark`: the gallery's own watermark (drawn by Nexxara on what it serves).
pub fn edition_watermark(
    server_url: Option<String>,
    edition: String,
    file: PathBuf,
    position: String,
    opacity: f32,
    dry_run: bool,
) -> Result<()> {
    let s = server(server_url);
    if !(0.0..=1.0).contains(&opacity) {
        return Err(fail(Code::Usage, "--opacity takes a number from 0 to 1"));
    }
    let raw = std::fs::read(&file).map_err(|e| fail(Code::NotFound, format!("{}: {e}", file.display())))?;
    let kind = picture_kind(&raw).ok_or_else(|| fail(Code::Usage, format!("{} isn't a PNG, JPEG, WebP or SVG", file.display())))?;
    let stem = file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "watermark".into());
    let (bytes, mime, file_name, rasterised) = if kind == "image/svg+xml" {
        let png = siftshot::develop::export::watermark::svg_to_png(&raw, SVG_WATERMARK_WIDTH)
            .map_err(|e| fail(Code::Usage, format!("{}: {e:#}", file.display())))?;
        (png, "image/png".to_string(), format!("{stem}.png"), true)
    } else {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| format!("{stem}.png"));
        (raw, kind.to_string(), name, false)
    };
    if bytes.len() > MAX_GALLERY_WATERMARK {
        return Err(fail(Code::Usage, format!("the watermark is {} MB; Nexxara takes up to 5 MB", bytes.len() / (1024 * 1024))));
    }
    let mut o = PublishEditionWatermarkOut {
        server: s.clone(),
        edition: edition.clone(),
        file: file.display().to_string(),
        content_type: mime.clone(),
        bytes: bytes.len() as u64,
        rasterised,
        position: position.clone(),
        opacity,
        watermark: None,
        dry_run,
    };
    if dry_run {
        if out::json() {
            return out::emit("publish nexxara edition-watermark", &o);
        }
        println!(
            "Would set {} ({}{}, {} KB) as gallery {edition}'s watermark, {position} at {opacity}.",
            file.display(),
            mime,
            if rasterised { ", drawn from the SVG" } else { "" },
            bytes.len() / 1024
        );
        say!("Dry run: nothing sent.");
        return Ok(());
    }
    let p = nexxara(&s)?;
    if p.account()?.is_none() {
        return Err(fail_hint(Code::NotSignedIn, format!("Not signed in to {s}."), "siftshot publish nexxara signin"));
    }
    let set = p
        .set_edition_watermark(&edition, &EditionWatermark { bytes, mime, file_name, position, opacity })
        .map_err(|e| fail(Code::Failed, format!("Nexxara didn't take the watermark: {e:#}")))?;
    if out::json() {
        o.watermark = Some(set);
        return out::emit("publish nexxara edition-watermark", &o);
    }
    println!("Gallery {edition} now carries {} ({}, {} at {}).", set.file_name, set.content_type, set.position, set.opacity);
    Ok(())
}
