//! Importing cards and folders, and waiting for cards (`import`, `organize`, `watch`), and the
//! settings (`config`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

/// `import` / `organize` under `--json`: the plan, and (unless a dry run) what happened.
#[derive(Serialize, JsonSchema)]
pub struct ImportOut {
    pub source: PathBuf,
    /// "copy" (import) or "move" (organize).
    pub mode: String,
    pub dry_run: bool,
    /// Per stream ("photos", "videos"): where it goes and how much is new.
    pub streams: Vec<StreamOut>,
    /// Every file that would be (dry run) or was planned to be copied/moved.
    pub copies: Vec<CopyOut>,
    /// Files left alone and why: already_imported, duplicate, companion_off, stream_off, not_selected, gone.
    pub skipped: Vec<SkipOut>,
    /// Whether --save stored --photos/--videos/switches as the app's settings.
    pub saved_settings: bool,
    /// After a real run: what was done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<ImportResult>,
}

#[derive(Serialize, JsonSchema)]
pub struct StreamOut {
    pub stream: String,
    pub dest: Option<PathBuf>,
    pub found: usize,
    pub new_files: usize,
    pub new_bytes: u64,
    pub skipped: usize,
    pub free_bytes: Option<u64>,
    /// Day folders that receive files (relative to dest).
    pub days: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CopyOut {
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct SkipOut {
    pub file: PathBuf,
    pub why: String,
    /// For duplicates: the library file with the same content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_as: Option<PathBuf>,
}

#[derive(Serialize, JsonSchema)]
pub struct ImportResult {
    pub copied: usize,
    pub bytes: u64,
    pub verified: usize,
    pub backed_up: usize,
    pub failed: Vec<FailedOut>,
    pub cancelled: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct FailedOut {
    pub file: PathBuf,
    pub error: String,
}

fn skip_word(s: &plan::Skip) -> &'static str {
    match s {
        plan::Skip::AlreadyImported => "already_imported",
        plan::Skip::Duplicate(_) => "duplicate",
        plan::Skip::CompanionOff => "companion_off",
        plan::Skip::StreamOff => "stream_off",
        plan::Skip::NotSelected => "not_selected",
        plan::Skip::Gone => "gone",
    }
}

/// The destination a run needs: given, set, or (on a terminal only) asked for this run. Without a
/// terminal a missing one is a usage error (J14-02): never "photos off" from an empty answer.
fn need_dest(what: &str, flag: &str, dest: &mut Option<PathBuf>) -> Result<()> {
    if dest.is_some() {
        return Ok(());
    }
    if let Some(answer) = out::ask_line(&format!("Where should {what} go for this import? (folder; blank = stop)")) {
        *dest = Some(PathBuf::from(answer));
        return Ok(());
    }
    Err(fail_hint(
        Code::NoLibrary,
        format!("No {what} library set, and the source has {what}."),
        format!("Pass {flag} DIR (add --save to keep it), skip them with --no-{what}, or choose it in Shotseer ▸ Settings."),
    ))
}

pub fn run_import(source: Option<PathBuf>, o: Overrides, dry_run: bool, yes: bool, mode: Mode, recursive: bool) -> Result<ImportOut> {
    let source = match source {
        Some(s) => s,
        None => match card::find_cards().as_slice() {
            [one] => one.clone(),
            [] => return Err(fail_hint(Code::NoCard, "No camera card found.", "Insert one, or pass a folder.")),
            many => return Err(fail_hint(Code::NoCard, format!("Several cards found: {many:?}."), "Name the one to import.")),
        },
    };
    anyhow::ensure!(source.exists(), out::Fail { code: Code::NotFound, message: format!("{} isn't there", source.display()), hint: None });
    // The saved settings, with this run's switches on top (saved only with --save, J14-03).
    let mut settings = Settings::load();
    o.apply(&mut settings);
    let items = card::scan_with(&source, recursive);
    let has = |video: bool| items.iter().any(|i| i.kind.is_video() == video);
    if has(false) && settings.photos.enabled && !o.no_photos {
        need_dest("photos", "--photos", &mut settings.photos.dest)?;
    }
    if has(true) && settings.videos.enabled && !o.no_videos {
        need_dest("videos", "--videos", &mut settings.videos.dest)?;
    }
    let mut opts = PlanOptions::from_settings(&settings);
    opts.mode = mode;
    o.one_off(&mut opts);
    say!("Scanning {} …", source.display());
    let plan = plan::build_from_items(&source, items, &opts)?;
    say!("{}", plan.describe());
    let mut report = ImportOut {
        source: source.clone(),
        mode: if mode == Mode::Move { "move" } else { "copy" }.into(),
        dry_run,
        streams: plan
            .summary
            .iter()
            .map(|(st, s)| StreamOut {
                stream: format!("{st:?}").to_lowercase(),
                dest: s.dest.clone(),
                found: s.found,
                new_files: s.new_files,
                new_bytes: s.new_bytes,
                skipped: s.skipped,
                free_bytes: s.free_bytes,
                days: s.days.clone(),
            })
            .collect(),
        copies: plan.copies.iter().map(|c| CopyOut { from: c.item.path.clone(), to: c.target.clone(), bytes: c.item.size }).collect(),
        skipped: plan
            .skipped
            .iter()
            .map(|(i, s)| SkipOut {
                file: i.path.clone(),
                why: skip_word(s).into(),
                same_as: if let plan::Skip::Duplicate(p) = s { Some(p.clone()) } else { None },
            })
            .collect(),
        saved_settings: false,
        result: None,
    };
    if dry_run {
        if !out::json() {
            for c in plan.copies.iter().take(20) {
                println!("  {} → {}", c.item.path.display(), c.target.display());
            }
            if plan.copies.len() > 20 {
                println!("  … and {} more (--json lists every one)", plan.copies.len() - 20);
            }
        }
        let dups = plan.skipped.iter().filter(|(_, s)| matches!(s, plan::Skip::Duplicate(_))).count();
        say!("(dry run — nothing changed; {dups} duplicates already in library)");
        if out::json() {
            out::emit(if mode == Mode::Move { "organize" } else { "import" }, &report)?;
        }
        return Ok(report);
    }
    if o.save {
        settings.save()?;
        report.saved_settings = true;
        say!("Saved as the app's settings: {}", Settings::path().display());
    }
    let command = if mode == Mode::Move { "organize" } else { "import" };
    if plan.copies.is_empty() {
        say!("Nothing new to import.");
        report.result = Some(ImportResult { copied: 0, bytes: 0, verified: 0, backed_up: 0, failed: vec![], cancelled: false });
        if out::json() {
            out::emit(command, &report)?;
        }
        return Ok(report);
    }
    if !plan.fits() {
        return Err(fail(Code::NoSpace, "Not enough free space (see the plan above)."));
    }
    let verb = if mode == Mode::Move { "Move" } else { "Import" };
    if settings.confirm {
        out::confirm(&format!("{verb} {} files?", plan.copies.len()), yes)?;
    }
    let progress = std::sync::Arc::new(Progress::default());
    let p2 = progress.clone();
    let worker = std::thread::spawn(move || plan::execute(plan, &p2));
    while !worker.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        out::progress(&format!(
            "  {}/{} files, {} / {}",
            progress.files_done.load(Ordering::Relaxed),
            progress.files_total.load(Ordering::Relaxed),
            human_bytes(progress.bytes_done.load(Ordering::Relaxed)),
            human_bytes(progress.bytes_total.load(Ordering::Relaxed)),
        ));
    }
    out::end_progress();
    let Ok(done) = worker.join() else { bail!("the import stopped with an internal error (see above)") };
    say!("Done: {} files, {}.", done.copied, human_bytes(done.bytes));
    for (p, e) in &done.errors {
        eprintln!("  FAILED {}: {e}", p.display());
    }
    let failed = done.errors.len();
    report.result = Some(ImportResult {
        copied: done.copied,
        bytes: done.bytes,
        verified: done.verified,
        backed_up: done.backed_up,
        failed: done.errors.iter().map(|(p, e)| FailedOut { file: p.clone(), error: e.clone() }).collect(),
        cancelled: done.cancelled,
    });
    if out::json() {
        out::emit(command, &report)?;
    }
    if done.cancelled {
        return Err(fail(Code::Cancelled, format!("Stopped after {} files; run it again for the rest.", done.copied)));
    }
    if failed > 0 {
        return Err(fail(Code::PartlyFailed, format!("{failed} files failed (re-run to retry just those)")));
    }
    Ok(report)
}

/// One line of `watch --json`.
#[derive(Serialize, JsonSchema)]
pub struct WatchEvent {
    /// "waiting", "card", "imported" or "error".
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copied: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn watch(yes: bool) -> Result<()> {
    let ev = |event: &str, card: Option<&PathBuf>, copied: Option<usize>, error: Option<String>| {
        if out::json() {
            out::event(event, &WatchEvent { event: event.into(), card: card.cloned(), copied, error });
        }
    };
    say!("Waiting for a camera card… (Ctrl+C to stop)");
    ev("waiting", None, None, None);
    let mut seen: Vec<PathBuf> = card::find_cards();
    if !seen.is_empty() {
        say!("Already inserted: {seen:?} — re-insert, or run `shotseer import`.");
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let now = card::find_cards();
        for c in now.iter().filter(|c| !seen.contains(c)) {
            say!("\nCard at {}", c.display());
            ev("card", Some(c), None, None);
            let json = out::json();
            // The import's own JSON document would break the line stream: it reports as one event.
            out::set_json(false);
            let r = run_import(Some(c.clone()), Overrides::default(), false, yes, Mode::Copy, true);
            out::set_json(json);
            match r {
                Ok(rep) => ev("imported", Some(c), Some(rep.result.map(|r| r.copied).unwrap_or(0)), None),
                Err(e) => {
                    eprintln!("error: {e:#}");
                    ev("error", Some(c), None, Some(format!("{e:#}")));
                }
            }
            say!("\nWaiting for a camera card…");
        }
        seen = now;
    }
}

/// `config`: the settings file and its contents, with secrets left out (J14-12).
#[derive(Serialize, JsonSchema)]
pub struct ConfigOut {
    pub path: PathBuf,
    /// The settings as saved, minus the tether password and sync keys ("(hidden)").
    #[schemars(with = "serde_json::Value")]
    pub settings: serde_json::Value,
}

/// Settings as JSON with every secret replaced by "(hidden)".
pub fn redacted(s: &Settings) -> Result<serde_json::Value> {
    let mut v = serde_json::to_value(s)?;
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    let secret = matches!(k.as_str(), "password" | "token" | "secret" | "key") && x.as_str().is_some_and(|s| !s.is_empty());
                    if secret {
                        *x = "(hidden)".into();
                    } else {
                        walk(x);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    Ok(v)
}

pub fn config() -> Result<()> {
    let o = ConfigOut { path: Settings::path(), settings: redacted(&Settings::load())? };
    if out::json() {
        return out::emit("config", &o);
    }
    println!("{}\n{}", o.path.display(), serde_json::to_string_pretty(&o.settings)?);
    Ok(())
}
