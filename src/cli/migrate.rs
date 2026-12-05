//! `migrate-name` (hidden): what the product's old name left on disk, moved once (`old_name`).

use crate::cli::out::{self, say};
use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::old_name::{self, LibraryMigration, UserMigration};
use std::path::PathBuf;

/// `migrate-name --json`.
#[derive(Serialize, JsonSchema)]
pub struct MigrateNameOut {
    /// This computer (only without LIBRARY).
    pub computer: Option<UserMigration>,
    /// Each library named (or, without one, the libraries in Settings: in `computer`).
    pub libraries: Vec<LibraryMigration>,
    pub dry_run: bool,
}

pub fn migrate_name(libraries: Vec<PathBuf>, dry_run: bool) -> Result<()> {
    let mut o = MigrateNameOut { computer: None, libraries: vec![], dry_run };
    if libraries.is_empty() {
        if ["SHOTSEER_TEST_INSTANCE", "SHOTSEER_CONFIG"].iter().any(|v| std::env::var_os(v).is_some()) {
            bail!("a test instance never moves this computer's folders; name a LIBRARY");
        }
        let m = old_name::user_data(&old_name::Places::this_computer(), dry_run);
        for mv in &m.moved {
            say!("{} → {}", mv.from.display(), mv.to.display());
        }
        for mv in &m.left {
            say!("left: {} (the new {} exists already)", mv.from.display(), mv.to.display());
        }
        for f in &m.reinstall {
            say!("removed, reinstalled when next needed: {}", f.display());
        }
        if m.paths_repointed > 0 {
            say!("{} path(s) in settings and records pointed at the new folders", m.paths_repointed);
        }
        for k in &m.keychain {
            say!("keychain: {k}");
        }
        m.libraries.iter().for_each(tell);
        if !m.changed() && m.left.is_empty() {
            say!("nothing to move on this computer");
        }
        o.computer = Some(m);
    }
    for l in libraries {
        let m = old_name::library(&l, dry_run, true);
        tell(&m);
        if !m.changed() && m.conflict.is_none() && m.failed.is_empty() {
            say!("{}: nothing to move", l.display());
        }
        o.libraries.push(m);
    }
    if out::json() {
        out::emit("migrate-name", &o)?;
    }
    let failed =
        o.libraries.iter().chain(o.computer.iter().flat_map(|c| c.libraries.iter())).any(|l| l.conflict.is_some() || !l.failed.is_empty())
            || o.computer.as_ref().is_some_and(|c| !c.failed.is_empty());
    if failed {
        bail!("some of it couldn't be moved (see above)");
    }
    Ok(())
}

fn tell(m: &LibraryMigration) {
    let dry = if m.dry_run { " (dry run)" } else { "" };
    if m.state_moved {
        say!("{}: state folder moved to .shotseer{dry}", m.library.display());
    }
    for f in &m.sidecars {
        say!("  sidecar{dry}: {}", f.display());
    }
    if let Some(c) = &m.conflict {
        say!("{c}");
    }
    for f in &m.failed {
        say!("  couldn't: {}: {}", f.path.display(), f.error);
    }
}
