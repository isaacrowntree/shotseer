//! Publishing (`publish nexxara signin|signout|status|destinations|upload|jobs`, ADR 0021 §3).

use crate::*;
use siftshot::publish::{self, Cancel, Job, Progress, Publisher, Report, SendAs, Share};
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
    let d = nexxara(&server(server_url))?.destinations()?;
    if out::json() {
        return out::emit("publish nexxara destinations", &serde_json::json!({ "destinations": d }));
    }
    if d.is_empty() {
        println!("There's no gallery you can upload to.");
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

#[allow(clippy::too_many_arguments)]
pub fn upload(
    server_url: Option<String>,
    edition: Option<String>,
    picks: Option<PathBuf>,
    files: Vec<PathBuf>,
    send: String,
    share: Share,
    watermark: bool,
    resume: Option<String>,
) -> Result<()> {
    let json = out::json();
    let jobs = publish::jobs_dir();
    let mut job = match resume {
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
            if photos.is_empty() {
                return Err(fail(Code::Usage, "nothing to publish: name photos, or --picks <folder>"));
            }
            let dest = p.destinations()?.into_iter().find(|d| d.id == ed).ok_or_else(|| {
                anyhow::anyhow!("you can't upload to a gallery {ed:?} (siftshot publish nexxara destinations lists the ones you can)")
            })?;
            Job::new("nexxara", &s, dest, send, share, &photos).with_watermarks(saved_watermark(watermark)?)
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
    print_report(&rep, json)?;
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

fn print_report(rep: &Report, json: bool) -> Result<()> {
    if json {
        out::event("end", &serde_json::json!({ "report": rep }));
        return Ok(());
    }
    for r in &rep.results {
        let name = Path::new(&r.photo).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match (&r.error, r.duplicate) {
            (Some(e), _) => println!("FAILED  {name}: {e}"),
            (None, true) => println!("there   {name} (already in the gallery)"),
            (None, false) => println!("sent    {name}{}", r.note.as_deref().map(|n| format!(" ({n})")).unwrap_or_default()),
        }
    }
    println!("{} sent, {} already there, {} failed.", rep.sent, rep.duplicates, rep.failed);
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
