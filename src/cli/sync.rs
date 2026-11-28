//! Main library ⇄ travel machine (`sync …`).

use crate::*;

pub fn sync_cmd(cmd: SyncCmd) -> Result<()> {
    use siftshot::config::{Keep, Role};
    use siftshot::sync;
    match cmd {
        SyncCmd::Status => {
            let s = Settings::load();
            println!("This computer: {} ({:?}), id {}", s.sync.device_name, s.sync.role, siftshot::config::device_id());
            for p in &s.sync.peers {
                println!("  paired: {} {}", p.name, p.addr.as_deref().unwrap_or(""));
            }
            println!("Main libraries on the network:");
            for f in sync::discover(3) {
                println!("  {} at {}", f.name, f.addr);
            }
        }
        SyncCmd::Role { role } => {
            let mut s = Settings::load();
            s.sync.role = match role.as_str() {
                "main" => Role::Main,
                "travel" => Role::Travel,
                "none" | "standalone" => Role::Standalone,
                r => bail!("role is main, travel or none (not {r})"),
            };
            s.save()?;
            if s.sync.role == Role::Main {
                sync::mark_main_libraries(&s)?;
            }
            println!("This computer is now {:?}.", s.sync.role);
        }
        SyncCmd::Serve => {
            let s = Settings::load();
            if s.sync.role != Role::Main {
                bail!("make this computer the main library first: siftshot sync role main");
            }
            let pair = std::sync::Arc::new(std::sync::Mutex::new(sync::PairWindow::default()));
            let code = siftshot::util::lock(&pair).open();
            let mdns = std::sync::Mutex::new(None);
            sync::serve(pair, std::sync::Arc::new(|e| println!("{}", serde_json::to_string(&e).unwrap_or_default())), || {
                // Advertise only once the port is ours.
                *siftshot::util::lock(&mdns) = sync::advertise(&s).ok();
                println!("Main library \"{}\" listening on port {}. Pairing code (10 min): {code}", s.sync.device_name, sync::port());
            })?;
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
                    [] => bail!("no main library found on the network; give its address"),
                    many => bail!("several main libraries found, give one address: {:?}", many.iter().map(|f| &f.addr).collect::<Vec<_>>()),
                },
            };
            let p = sync::pair(&addr, &code)?;
            println!("Paired with {} ({addr}). This computer is now a travel machine.", p.name);
        }
        SyncCmd::Push { then } => {
            let s = Settings::load();
            let peer = s
                .sync
                .peers
                .first()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("not paired with a main library: siftshot sync pair <code>"))?;
            let addr = sync::locate(&peer).ok_or_else(|| anyhow::anyhow!("{} isn't on this network right now", peer.name))?;
            println!("Sending to {} at {addr}…", peer.name);
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let mut last = std::time::Instant::now();
            let rep = sync::push(
                &addr,
                &peer,
                &s,
                &mut |i, n, b, bt, what| {
                    if last.elapsed().as_millis() > 300 || i == n {
                        last = std::time::Instant::now();
                        print!("\r  {i}/{n} files  {} / {}  {:<50.50}", human_bytes(b), human_bytes(bt), what);
                        std::io::stdout().flush().ok();
                    }
                },
                &cancel,
            )?;
            let new = rep.sent.iter().filter(|x| !x.existed).count();
            let _ = sync::save_last(&rep);
            if rep.complete() {
                println!("\n{} now has all {} files ({new} sent, {}).", rep.main, rep.sent.len(), human_bytes(rep.bytes_sent));
            } else {
                println!(
                    "\n{}: {} of {} files are on {} ({new} sent, {}); {} failed, {} not tried yet.",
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
                println!("  {} values were changed more recently on {}: kept its.", rep.kept_main.len(), rep.main);
            }
            for (f, e) in &rep.failed {
                eprintln!("  FAILED {f}: {e}");
            }
            let keep = match then.as_str() {
                "free" => Some(Keep::Free),
                "recent" => Some(Keep::Recent),
                "keep" | "all" => Some(Keep::All),
                _ => {
                    if rep.sent.is_empty() {
                        None
                    } else if ask(&format!(
                        "Free {} on this computer ({} files the main library has verified)?",
                        human_bytes(rep.freeable()),
                        rep.sent.len()
                    )) {
                        Some(Keep::Free)
                    } else {
                        None
                    }
                }
            };
            if let Some(k) = keep {
                let f = sync::free(&addr, &peer, &rep, k, s.sync.keep_days)?;
                println!("Freed {} ({} files).", human_bytes(f.bytes), f.files);
                if f.changed_here + f.not_on_main > 0 {
                    println!(
                        "  Kept {} files: {} changed here since sending (send again first), {} not confirmed by {}.",
                        f.changed_here + f.not_on_main,
                        f.changed_here,
                        f.not_on_main,
                        rep.main
                    );
                }
                let left = sync::after_free(&rep);
                if left.sent.is_empty() {
                    sync::clear_last()
                } else {
                    let _ = sync::save_last(&left);
                }
            }
        }
    }
    Ok(())
}
