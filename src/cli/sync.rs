//! Main library ⇄ travel machine (`sync …`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Serialize, JsonSchema)]
pub struct StatusOut {
    pub device_name: String,
    pub device_id: String,
    /// "main", "travel" or "none".
    pub role: String,
    /// Paired computers (their keys are never shown).
    pub paired: Vec<PeerOut>,
    /// Main libraries answering on this network right now.
    pub on_network: Vec<PeerOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct PeerOut {
    pub name: String,
    pub addr: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RoleOut {
    pub role: String,
    pub was: String,
    pub dry_run: bool,
    /// Main only: library folders marked as the main library's (or that would be).
    pub marks_libraries: Vec<PathBuf>,
}

#[derive(Serialize, JsonSchema)]
pub struct PairOut {
    pub paired_with: String,
    pub addr: String,
}

/// `sync serve --json`, one per line: "listening" (with the pairing code), then the server's events.
#[derive(Serialize, JsonSchema)]
pub struct ServeEvent {
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The server's own event (pairing, receiving…), as the app gets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Value>")]
    pub detail: Option<serde_json::Value>,
}

#[derive(Serialize, JsonSchema)]
pub struct PushOut {
    pub main: String,
    pub total: usize,
    /// Files the main library now has (sent this time or already there).
    pub on_main: usize,
    pub sent: usize,
    pub bytes_sent: u64,
    pub failed: Vec<FailedFile>,
    /// Not tried because the send stopped.
    pub remaining: usize,
    pub stopped: Option<String>,
    /// Values the main library kept because its change was newer: (path, kind).
    pub kept_main: Vec<(String, String)>,
    /// What was freed here afterwards ("free", "recent", "keep" or null when nothing was chosen).
    pub then: Option<String>,
    pub freed: Option<FreedOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct FailedFile {
    pub file: String,
    pub error: String,
}

#[derive(Serialize, JsonSchema)]
pub struct FreedOut {
    pub files: usize,
    pub bytes: u64,
    pub changed_here: usize,
    pub not_on_main: usize,
}

fn role_word(r: shotseer::config::Role) -> &'static str {
    match r {
        shotseer::config::Role::Main => "main",
        shotseer::config::Role::Travel => "travel",
        shotseer::config::Role::Standalone => "none",
    }
}

pub fn sync_cmd(cmd: SyncCmd) -> Result<()> {
    use shotseer::config::{Keep, Role};
    use shotseer::sync;
    match cmd {
        SyncCmd::Status => {
            let s = Settings::load();
            say!("This computer: {} ({:?}), id {}", s.sync.device_name, s.sync.role, shotseer::config::device_id());
            for p in &s.sync.peers {
                say!("  paired: {} {}", p.name, p.addr.as_deref().unwrap_or(""));
            }
            say!("Main libraries on the network:");
            let found = sync::discover(3);
            for f in &found {
                say!("  {} at {}", f.name, f.addr);
            }
            if out::json() {
                out::emit(
                    "sync status",
                    &StatusOut {
                        device_name: s.sync.device_name.clone(),
                        device_id: shotseer::config::device_id(),
                        role: role_word(s.sync.role).into(),
                        paired: s.sync.peers.iter().map(|p| PeerOut { name: p.name.clone(), addr: p.addr.clone() }).collect(),
                        on_network: found.iter().map(|f| PeerOut { name: f.name.clone(), addr: Some(f.addr.clone()) }).collect(),
                    },
                )?;
            }
        }
        SyncCmd::Role { role, dry_run } => {
            let mut s = Settings::load();
            let was = role_word(s.sync.role).to_string();
            s.sync.role = match role {
                RoleArg::Main => Role::Main,
                RoleArg::Travel => Role::Travel,
                RoleArg::None => Role::Standalone,
            };
            let marks: Vec<PathBuf> =
                if s.sync.role == Role::Main { [&s.photos.dest, &s.videos.dest].into_iter().flatten().cloned().collect() } else { vec![] };
            if dry_run {
                say!("Would make this computer {:?} (dry run: nothing changed).", s.sync.role);
            } else {
                s.save()?;
                if s.sync.role == Role::Main {
                    sync::mark_main_libraries(&s)?;
                }
                say!("This computer is now {:?}.", s.sync.role);
            }
            if out::json() {
                out::emit("sync role", &RoleOut { role: role_word(s.sync.role).into(), was, dry_run, marks_libraries: marks })?;
            }
        }
        SyncCmd::Serve => {
            let s = Settings::load();
            if s.sync.role != Role::Main {
                return Err(fail_hint(Code::Usage, "This computer isn't the main library.", "shotseer sync role main"));
            }
            let pair = std::sync::Arc::new(std::sync::Mutex::new(sync::PairWindow::default()));
            let code = shotseer::util::lock(&pair).open();
            let mdns = std::sync::Mutex::new(None);
            let json = out::json();
            sync::serve(
                pair,
                std::sync::Arc::new(move |e| {
                    if json {
                        out::event(
                            "sync",
                            &ServeEvent { event: "sync".into(), port: None, code: None, detail: serde_json::to_value(&e).ok() },
                        );
                    } else {
                        println!("{}", serde_json::to_string(&e).unwrap_or_default());
                    }
                }),
                || {
                    // Advertise only once the port is ours.
                    *shotseer::util::lock(&mdns) = sync::advertise(&s).ok();
                    if json {
                        out::event(
                            "listening",
                            &ServeEvent { event: "listening".into(), port: Some(sync::port()), code: Some(code.clone()), detail: None },
                        );
                    } else {
                        println!(
                            "Main library \"{}\" listening on port {}. Pairing code (10 min): {code}",
                            s.sync.device_name,
                            sync::port()
                        );
                    }
                },
            )?;
        }
        SyncCmd::Pair { code, addr } => {
            let addr = match addr {
                Some(a) => {
                    if a.contains(':') {
                        a
                    } else {
                        format!("{a}:{}", sync::PORT)
                    }
                }
                None => match sync::discover(4).as_slice() {
                    [one] => one.addr.clone(),
                    [] => {
                        return Err(fail_hint(
                            Code::Unreachable,
                            "No main library found on the network.",
                            "Give its address: shotseer sync pair CODE HOST",
                        ));
                    }
                    many => {
                        return Err(fail(
                            Code::Usage,
                            format!(
                                "Several main libraries found, give one address: {:?}",
                                many.iter().map(|f| &f.addr).collect::<Vec<_>>()
                            ),
                        ));
                    }
                },
            };
            let p = sync::pair(&addr, &code)?;
            say!("Paired with {} ({addr}). This computer is now a travel machine.", p.name);
            if out::json() {
                out::emit("sync pair", &PairOut { paired_with: p.name.clone(), addr })?;
            }
        }
        SyncCmd::Push { then } => {
            let s = Settings::load();
            let peer = s
                .sync
                .peers
                .first()
                .cloned()
                .ok_or_else(|| fail_hint(Code::Usage, "Not paired with a main library.", "shotseer sync pair <code>"))?;
            let addr =
                sync::locate(&peer).ok_or_else(|| fail(Code::Unreachable, format!("{} isn't on this network right now", peer.name)))?;
            say!("Sending to {} at {addr}…", peer.name);
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let mut last = std::time::Instant::now();
            let rep = sync::push(
                &addr,
                &peer,
                &s,
                &mut |i, n, b, bt, what| {
                    if last.elapsed().as_millis() > 300 || i == n {
                        last = std::time::Instant::now();
                        out::progress(&format!("  {i}/{n} files  {} / {}  {:<50.50}", human_bytes(b), human_bytes(bt), what));
                    }
                },
                &cancel,
            )?;
            out::end_progress();
            let new = rep.sent.iter().filter(|x| !x.existed).count();
            let _ = sync::save_last(&rep);
            if rep.complete() {
                say!("{} now has all {} files ({new} sent, {}).", rep.main, rep.sent.len(), human_bytes(rep.bytes_sent));
            } else {
                say!(
                    "{}: {} of {} files are on {} ({new} sent, {}); {} failed, {} not tried yet.",
                    rep.stopped.as_deref().unwrap_or("Not everything went"),
                    rep.sent.len(),
                    rep.total,
                    rep.main,
                    human_bytes(rep.bytes_sent),
                    rep.failed.len(),
                    rep.remaining
                );
            }
            if !rep.kept_main.is_empty() {
                say!("  {} values were changed more recently on {}: kept its.", rep.kept_main.len(), rep.main);
            }
            for (f, e) in &rep.failed {
                eprintln!("  FAILED {f}: {e}");
            }
            let keep = match then {
                Some(ThenArg::Free) => Some(Keep::Free),
                Some(ThenArg::Recent) => Some(Keep::Recent),
                Some(ThenArg::Keep) => Some(Keep::All),
                // No choice given: a person at a terminal is asked; a script frees nothing.
                None if rep.sent.is_empty() || !out::can_ask() => None,
                None => out::confirm(
                    &format!(
                        "Free {} on this computer ({} files the main library has verified)?",
                        human_bytes(rep.freeable()),
                        rep.sent.len()
                    ),
                    false,
                )
                .ok()
                .map(|()| Keep::Free),
            };
            let mut o = PushOut {
                main: rep.main.clone(),
                total: rep.total,
                on_main: rep.sent.len(),
                sent: new,
                bytes_sent: rep.bytes_sent,
                failed: rep.failed.iter().map(|(f, e)| FailedFile { file: f.clone(), error: e.clone() }).collect(),
                remaining: rep.remaining,
                stopped: rep.stopped.clone(),
                kept_main: rep.kept_main.clone(),
                then: then
                    .map(|t| match t {
                        ThenArg::Free => "free",
                        ThenArg::Recent => "recent",
                        ThenArg::Keep => "keep",
                    })
                    .map(str::to_string),
                freed: None,
            };
            if let Some(k) = keep {
                let f = sync::free(&addr, &peer, &rep, k, s.sync.keep_days)?;
                say!("Freed {} ({} files).", human_bytes(f.bytes), f.files);
                if f.changed_here + f.not_on_main > 0 {
                    say!(
                        "  Kept {} files: {} changed here since sending (send again first), {} not confirmed by {}.",
                        f.changed_here + f.not_on_main,
                        f.changed_here,
                        f.not_on_main,
                        rep.main
                    );
                }
                o.freed = Some(FreedOut { files: f.files, bytes: f.bytes, changed_here: f.changed_here, not_on_main: f.not_on_main });
                let left = sync::after_free(&rep);
                if left.sent.is_empty() {
                    sync::clear_last()
                } else {
                    let _ = sync::save_last(&left);
                }
            }
            if out::json() {
                out::emit("sync push", &o)?;
            }
            // J14-04: files that didn't arrive are a failure even though the rest did.
            if !rep.failed.is_empty() || rep.remaining > 0 {
                return Err(fail(
                    Code::PartlyFailed,
                    format!("{} files failed and {} weren't tried; push again to send them", rep.failed.len(), rep.remaining),
                ));
            }
        }
    }
    Ok(())
}
