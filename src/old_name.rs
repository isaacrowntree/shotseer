//! The product was called Siftshot until 2026-12-05 (renamed from Siftshot to Shotseer: an App Store app
//! already had the name). What the old name left on disk moves once, so no library data is lost (ADR 0001's
//! exception; ADR 0031):
//!
//! * **a library**: `<library>/.siftshot` → `<library>/.shotseer` (one atomic rename, only when `.shotseer`
//!   doesn't exist; both there is reported, never merged), then every XMP sidecar in it that carries the old
//!   namespace (`siftshot:Edit`, `siftshot:Pick`… under `http://siftshot.github.io/ns/1.0/`) is rewritten to the
//!   new one through the byte-preserving document and the atomic sidecar write (ADR 0005): only those
//!   properties' prefix and the namespace URI change, every other byte stays, so Lightroom sees the same file.
//!   A marker (`.shotseer/name-migration-pending`, written before the rename) makes an interrupted pass resume.
//!   Runs when a library is opened ([`ensure_library`]: `library::root_of`, `library_id`, `Library::open`), for
//!   the libraries in Settings at every start, and by `shotseer migrate-name` (hidden).
//! * **this computer** ([`at_start`], the app's and the CLI's first lines): the settings, data, cache, state and
//!   log folders named `siftshot` (`Siftshot` for the Mac's logs) move to the new name when the new one doesn't
//!   exist (settings, catalogs, watermarks, looks, publish jobs and records, phone pairing and its certificate,
//!   components, models and caches all move with them); paths inside their JSON files that pointed into the old
//!   folders are pointed at the new ones; uv's tool installs and Python (absolute paths baked in) are removed
//!   and reinstalled when next needed; the keychain's secrets kept under "Siftshot" (publish sign-ins, the phone
//!   library's install key, forget keys) move to "Shotseer". The phone library's tunnel token is left: the
//!   broker hands out a new one for the new name.
//!
//! Never in a debug build, a test instance (`SHOTSEER_TEST_INSTANCE`) or with `SHOTSEER_CONFIG` set, so tests
//! and `cargo run` never move the owner's real folders; `shotseer migrate-name` does it on request.
//!
//! This file names the old paths on purpose: `scripts/rename-to-shotseer.py` leaves it alone.

use crate::publish::secrets::{FileStore, Keychain, SecretStore};
use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The library's state folder under the old name.
pub const STATE_DIR: &str = ".siftshot";
/// The old XMP namespace of Siftshot's own properties.
pub const NS: &str = "http://siftshot.github.io/ns/1.0/";
/// The prefix the old name bound it to.
const PREFIX: &str = "siftshot";
/// The prefix the new name binds `xmp::NS_SIFT` to.
const NEW_PREFIX: &str = "shotseer";
/// The settings, data, cache and state folders' old name.
const DIR: &str = "siftshot";
const NEW_DIR: &str = "shotseer";
/// The Mac's logs folder and the log files' old name.
const LOGS: &str = "Siftshot";
const NEW_LOGS: &str = "Shotseer";
/// The keychain's old service name.
const KEYCHAIN: &str = "Siftshot";
/// Inside the library's state folder while its sidecars are still to rewrite.
pub const PENDING: &str = "name-migration-pending";
/// Beside the settings once this computer's keychain entries have moved.
const DONE: &str = "renamed-from-siftshot";

// ======================= a library =======================

/// What happened to one library (`shotseer migrate-name --json`).
#[derive(Debug, Default, Clone, Serialize, JsonSchema)]
pub struct LibraryMigration {
    pub library: PathBuf,
    /// `.siftshot` was renamed `.shotseer` (or would be, in a dry run).
    pub state_moved: bool,
    /// Both `.siftshot` and `.shotseer` exist: nothing was moved or merged; what to do.
    pub conflict: Option<String>,
    /// Sidecars whose Siftshot properties were moved to the new namespace (or would be).
    pub sidecars: Vec<PathBuf>,
    /// What couldn't be done, each with its reason.
    pub failed: Vec<Failed>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Failed {
    pub path: PathBuf,
    pub error: String,
}

impl LibraryMigration {
    pub fn changed(&self) -> bool {
        self.state_moved || !self.sidecars.is_empty()
    }
}

/// Migrate `root` from the old name if it has anything under it. `all_sidecars`: look at every sidecar even
/// when no move is pending (the explicit command does; opening a library doesn't).
pub fn library(root: &Path, dry_run: bool, all_sidecars: bool) -> LibraryMigration {
    let mut m = LibraryMigration { library: root.to_path_buf(), dry_run, ..Default::default() };
    let old = root.join(STATE_DIR);
    let new = root.join(crate::library::STATE_DIR);
    if old.is_dir() {
        if new.exists() {
            m.conflict = Some(format!(
                "Both {} and {} exist. Shotseer uses {}; nothing was moved or merged. Keep the one you want (move the other out of the library), then open the library again.",
                old.display(),
                new.display(),
                new.display()
            ));
            return m;
        }
        m.state_moved = true;
        if !dry_run {
            // The marker first, inside the old folder, so the one rename carries it.
            let moved = std::fs::write(old.join(PENDING), b"").and_then(|_| std::fs::rename(&old, &new));
            if let Err(e) = moved {
                // Another process (the app and the CLI at once) may have just done it.
                if !(new.is_dir() && !old.exists()) {
                    let _ = std::fs::remove_file(old.join(PENDING));
                    m.state_moved = false;
                    m.failed.push(Failed { path: old, error: format!("couldn't rename it to {}: {e}", crate::library::STATE_DIR) });
                    return m;
                }
            }
        }
    }
    let pending = new.join(PENDING).exists() || (dry_run && m.state_moved);
    if pending || all_sidecars {
        for f in sidecars(root) {
            let Ok(bytes) = std::fs::read(&f) else { continue };
            if !contains(&bytes, NS.as_bytes()) {
                continue;
            }
            let rewritten = std::str::from_utf8(&bytes).context("not UTF-8").and_then(rewrite_sidecar);
            match rewritten {
                Ok(Some(xml)) => {
                    if !dry_run && let Err(e) = crate::xmp::write_atomic(&f, xml.as_bytes()) {
                        m.failed.push(Failed { path: f, error: format!("{e:#}") });
                        continue;
                    }
                    m.sidecars.push(f);
                }
                Ok(None) => {}
                Err(e) => m.failed.push(Failed { path: f, error: format!("{e:#}") }),
            }
        }
        if !dry_run {
            let _ = std::fs::remove_file(new.join(PENDING));
        }
    }
    m
}

/// Before a library is used: migrate it if the old name's folder is there (one `stat` when it isn't). Each
/// library once per process, so a conflict is said once.
pub fn ensure_library(root: &Path) {
    if !root.join(STATE_DIR).is_dir() && !root.join(crate::library::STATE_DIR).join(PENDING).is_file() {
        return;
    }
    static SEEN: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
    {
        let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
        if !seen.get_or_insert_with(HashSet::new).insert(root.to_path_buf()) {
            return;
        }
    }
    log_library(&library(root, false, false));
}

fn log_library(m: &LibraryMigration) {
    if let Some(c) = &m.conflict {
        tracing::warn!("{c}");
    }
    if m.state_moved {
        tracing::info!(
            "{}: moved .siftshot to .shotseer (renamed from Siftshot); {} sidecar(s) moved to the new namespace",
            m.library.display(),
            m.sidecars.len()
        );
    }
    for f in &m.failed {
        tracing::warn!("renaming from Siftshot: {}: {}", f.path.display(), f.error);
    }
}

/// Every XMP sidecar in the library (not in its state folder, an app library or a nested library).
fn sidecars(root: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("xmp")))
        .map(|e| e.into_path())
        .collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The sidecar with the old namespace's properties under the new one, every other byte as it was. `None`:
/// nothing of the old namespace in it.
pub fn rewrite_sidecar(xml: &str) -> Result<Option<String>> {
    use crate::xmp::doc::{Doc, Node, Scope};
    let mut d = Doc::parse(xml)?;
    let mut changed = false;
    fn walk(nodes: &mut [Node], scope: &Scope, changed: &mut bool) {
        for n in nodes {
            let Node::Elem(e) = n else { continue };
            let sc = scope.with(e);
            let old = |qname: &str| -> bool {
                match qname.split_once(':') {
                    Some(("xmlns", _)) => false,
                    Some((p, _)) => p == PREFIX && sc.resolve(qname).0 == NS,
                    None => false,
                }
            };
            let renamed = |qname: &str| format!("{NEW_PREFIX}:{}", qname.split_once(':').map_or(qname, |(_, l)| l));
            if old(&e.name) {
                e.rename(&renamed(&e.name));
                *changed = true;
            }
            // Namespace declarations: `xmlns:siftshot="old"` → `xmlns:shotseer="new"` (dropped when the
            // element declares the new one already); another prefix bound to the old URI keeps its name.
            let mut i = 0;
            while i < e.attrs.len() {
                let a = &e.attrs[i];
                let name = a.name.clone();
                if (name == "xmlns" || name.starts_with("xmlns:")) && a.value() == NS {
                    let target = if name == format!("xmlns:{PREFIX}") { format!("xmlns:{NEW_PREFIX}") } else { name.clone() };
                    let has = e.attrs.iter().enumerate().any(|(j, b)| j != i && b.name == target);
                    if has {
                        e.remove_attr(i);
                        *changed = true;
                        continue;
                    }
                    e.rename_attr(i, &target);
                    e.set_attr_value(i, crate::xmp::NS_SIFT);
                    *changed = true;
                } else if old(&name) {
                    let target = renamed(&name);
                    // The new name written already (by a Shotseer before this ran): the newer one stays.
                    if e.attrs.iter().any(|b| b.name == target) {
                        e.remove_attr(i);
                        *changed = true;
                        continue;
                    }
                    e.rename_attr(i, &target);
                    *changed = true;
                }
                i += 1;
            }
            walk(&mut e.children, &sc, changed);
        }
    }
    walk(&mut d.nodes, &Scope::default(), &mut changed);
    if !changed {
        return Ok(None);
    }
    let out = d.write();
    // What we write must read back as XMP, and keep nothing of the old namespace.
    Doc::parse(&out).context("the rewritten sidecar doesn't read back")?;
    anyhow::ensure!(!out.contains(NS), "the old namespace is still bound in an unexpected place; left alone");
    Ok(Some(out))
}

// ======================= this computer =======================

/// Where this computer keeps what the old name made.
#[derive(Debug, Clone)]
pub struct Places {
    /// (old, new) folders: settings, data, caches, state, logs.
    pub folders: Vec<(PathBuf, PathBuf)>,
    /// The settings file after the move.
    pub settings: PathBuf,
    /// Move the keychain's entries (never in tests: the OS keychain is the owner's).
    pub keychain: bool,
}

impl Places {
    /// The folders `dirs` gives on this OS (macOS: Application Support, Caches, Logs; Windows: Roaming and
    /// Local AppData; Linux: XDG config, data, cache and state).
    pub fn this_computer() -> Places {
        let mut folders: Vec<(PathBuf, PathBuf)> = vec![];
        for base in
            [dirs::config_dir(), dirs::data_dir(), dirs::data_local_dir(), dirs::cache_dir(), dirs::state_dir()].into_iter().flatten()
        {
            let pair = (base.join(DIR), base.join(NEW_DIR));
            if !folders.contains(&pair) {
                folders.push(pair);
            }
        }
        if cfg!(target_os = "macos")
            && let Some(h) = dirs::home_dir()
        {
            folders.push((h.join("Library/Logs").join(LOGS), h.join("Library/Logs").join(NEW_LOGS)));
        }
        Places { folders, settings: crate::config::Settings::path(), keychain: true }
    }
}

/// What moved on this computer (`shotseer migrate-name --json`).
#[derive(Debug, Default, Clone, Serialize, JsonSchema)]
pub struct UserMigration {
    /// Folders moved to the new name (or that would be).
    pub moved: Vec<Moved>,
    /// Old folders left where they are because the new one exists already.
    pub left: Vec<Moved>,
    /// Paths inside JSON files (settings, watermarks, jobs…) pointed into the new folders.
    pub paths_repointed: usize,
    /// Removed to be reinstalled when next needed (uv's tools and Python keep absolute paths).
    pub reinstall: Vec<PathBuf>,
    /// Keychain entries moved from "Siftshot" to "Shotseer".
    pub keychain: Vec<String>,
    /// The libraries in Settings.
    pub libraries: Vec<LibraryMigration>,
    pub failed: Vec<Failed>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
}

impl UserMigration {
    pub fn changed(&self) -> bool {
        !self.moved.is_empty() || !self.keychain.is_empty() || self.libraries.iter().any(LibraryMigration::changed)
    }
}

/// Migrate this computer's folders, keychain and the libraries in Settings.
pub fn user_data(p: &Places, dry_run: bool) -> UserMigration {
    let mut m = UserMigration { dry_run, ..Default::default() };
    for (old, new) in &p.folders {
        if !old.is_dir() {
            continue;
        }
        let pair = Moved { from: old.clone(), to: new.clone() };
        if new.exists() {
            m.left.push(pair);
            continue;
        }
        if !dry_run {
            if let Some(parent) = new.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::rename(old, new) {
                m.failed.push(Failed { path: old.clone(), error: format!("couldn't rename it to {}: {e}", new.display()) });
                continue;
            }
        }
        m.moved.push(pair);
    }
    let pairs: Vec<(PathBuf, PathBuf)> = m.moved.iter().map(|x| (x.from.clone(), x.to.clone())).collect();
    for mv in m.moved.clone() {
        // In a dry run the files are still in the old folder.
        let here = if dry_run { &mv.from } else { &mv.to };
        m.paths_repointed += repoint_json(here, &pairs, dry_run, &mut m.failed);
        rename_logs(here, dry_run);
        let Ok(rd) = std::fs::read_dir(here.join("components")) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && (n.starts_with("tool-") || n == "uv-python") {
                if !dry_run {
                    let _ = std::fs::remove_dir_all(e.path());
                }
                m.reinstall.push(mv.to.join("components").join(&n));
            }
        }
    }
    if p.keychain && !p.settings.with_file_name(DONE).exists() {
        // Read the old entries without a fallback file (the new keychain's fallback file is the one that moved).
        let old = Keychain::for_service(KEYCHAIN, FileStore::new(p.settings.with_file_name("no-such-secrets-file.json")));
        let new = crate::publish::secrets::default_store();
        let s = crate::config::Settings::load_from(&p.settings);
        m.keychain = move_secrets(&old, &*new, &secret_names(&p.settings, &s), dry_run, &mut m.failed);
        if !dry_run
            && m.failed.is_empty()
            && let Some(d) = p.settings.parent()
        {
            let _ = std::fs::create_dir_all(d);
            let _ = std::fs::write(p.settings.with_file_name(DONE), b"");
        }
    }
    let s = crate::config::Settings::load_from(
        if dry_run { old_settings(p).unwrap_or(p.settings.clone()) } else { p.settings.clone() }.as_path(),
    );
    for root in [&s.photos.dest, &s.videos.dest, &s.photos.backup, &s.videos.backup].into_iter().flatten() {
        if root.is_dir() && !m.libraries.iter().any(|l| &l.library == root) {
            let l = library(root, dry_run, false);
            if l.changed() || l.conflict.is_some() || !l.failed.is_empty() {
                m.libraries.push(l);
            }
        }
    }
    m
}

/// In a dry run: the settings file where it still is.
fn old_settings(p: &Places) -> Option<PathBuf> {
    p.folders.iter().find_map(|(old, new)| p.settings.strip_prefix(new).ok().map(|rest| old.join(rest))).filter(|f| f.is_file())
}

/// The names Shotseer keeps secrets under.
fn secret_names(settings: &Path, s: &crate::config::Settings) -> Vec<String> {
    let mut names = vec![crate::mobile::broker::KEY_NAME.to_string()];
    for url in [crate::publish::NEXXARA_URL, s.publish.nexxara_url.as_str()] {
        let n = format!("nexxara {}", url.trim().trim_end_matches('/'));
        if !url.trim().is_empty() && !names.contains(&n) {
            names.push(n);
        }
    }
    let pending: Vec<crate::mobile::forget::Pending> = std::fs::read(settings.with_file_name(crate::mobile::forget::PENDING_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    names.extend(pending.iter().map(|p| crate::mobile::forget::pending_key_name(&p.id)));
    names
}

/// Each named secret from `old` into `new` (unless `new` has one already), then out of `old`.
pub fn move_secrets(
    old: &dyn SecretStore,
    new: &dyn SecretStore,
    names: &[String],
    dry_run: bool,
    failed: &mut Vec<Failed>,
) -> Vec<String> {
    let mut moved = vec![];
    for n in names {
        let Ok(Some(v)) = old.get(n) else { continue };
        if !dry_run {
            if !matches!(new.get(n), Ok(Some(_)))
                && let Err(e) = new.set(n, &v)
            {
                failed.push(Failed { path: PathBuf::from(n), error: format!("couldn't keep it under the new name: {e:#}") });
                continue;
            }
            let _ = old.delete(n);
        }
        moved.push(n.clone());
    }
    moved
}

/// Strings in the JSON files of `dir` (and one level down) that start with an old folder now start with
/// its new one. Returns how many.
fn repoint_json(dir: &Path, pairs: &[(PathBuf, PathBuf)], dry_run: bool, failed: &mut Vec<Failed>) -> usize {
    let mut n = 0;
    for e in walkdir::WalkDir::new(dir).max_depth(2).into_iter().flatten() {
        let f = e.path();
        if !e.file_type().is_file() || f.extension().is_none_or(|x| x != "json") || e.metadata().map_or(true, |m| m.len() > 8 << 20) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        if !pairs.iter().any(|(old, _)| text.contains(&*json_str(old))) {
            continue;
        }
        let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let c = repoint(&mut v, pairs);
        if c == 0 {
            continue;
        }
        n += c;
        if dry_run {
            continue;
        }
        let pretty = text.trim_start().starts_with('{') && text.contains('\n');
        let out = if pretty { serde_json::to_vec_pretty(&v) } else { serde_json::to_vec(&v) };
        if let Err(e) = out.map_err(anyhow::Error::from).and_then(|b| crate::xmp::write_atomic(f, &b)) {
            failed.push(Failed { path: f.to_path_buf(), error: format!("{e:#}") });
        }
    }
    n
}

/// A path as it appears inside a JSON string (backslashes doubled on Windows).
fn json_str(p: &Path) -> String {
    let s = serde_json::to_string(&p.to_string_lossy()).unwrap_or_default();
    s.trim_matches('"').to_string()
}

fn repoint(v: &mut serde_json::Value, pairs: &[(PathBuf, PathBuf)]) -> usize {
    use serde_json::Value;
    match v {
        Value::String(s) => {
            for (old, new) in pairs {
                let o = old.to_string_lossy();
                if let Some(rest) = s.strip_prefix(&*o)
                    && (rest.is_empty() || rest.starts_with(['/', '\\']))
                {
                    *s = format!("{}{rest}", new.to_string_lossy());
                    return 1;
                }
            }
            0
        }
        Value::Array(a) => a.iter_mut().map(|x| repoint(x, pairs)).sum(),
        Value::Object(o) => o.values_mut().map(|x| repoint(x, pairs)).sum(),
        _ => 0,
    }
}

/// `Siftshot.log`, `Siftshot.1.log` → `Shotseer.…` in a moved folder and its `logs`.
fn rename_logs(dir: &Path, dry_run: bool) {
    if dry_run {
        return;
    }
    for d in [dir.to_path_buf(), dir.join("logs")] {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(rest) = n.strip_prefix(&format!("{LOGS}.")) {
                let to = d.join(format!("{NEW_LOGS}.{rest}"));
                if !to.exists() {
                    let _ = std::fs::rename(e.path(), to);
                }
            }
        }
    }
}

/// Should this process move the computer's folders by itself? Not in a debug build (tests, `cargo run`), a
/// test instance, with `SHOTSEER_CONFIG` set, or with `SHOTSEER_NO_NAME_MIGRATION` set.
pub fn automatic() -> bool {
    !cfg!(debug_assertions)
        && ["SHOTSEER_TEST_INSTANCE", "SHOTSEER_CONFIG", "SHOTSEER_NO_NAME_MIGRATION"].iter().all(|v| std::env::var_os(v).is_none())
}

/// The app's and the CLI's first step: this computer's folders, keychain and libraries, when [`automatic`].
/// Cheap once done (a few `stat`s, one marker file).
pub fn at_start() -> Option<UserMigration> {
    automatic().then(|| user_data(&Places::this_computer(), false))
}

/// Say what [`at_start`] did, once logging is up.
pub fn log_user(m: &UserMigration) {
    for mv in &m.moved {
        tracing::info!("renamed from Siftshot: moved {} to {}", mv.from.display(), mv.to.display());
    }
    for mv in &m.left {
        tracing::warn!(
            "{} is still there beside {}: Shotseer uses the new one; move anything you need across, then delete the old folder",
            mv.from.display(),
            mv.to.display()
        );
    }
    if !m.keychain.is_empty() {
        tracing::info!("renamed from Siftshot: {} keychain entr(ies) moved", m.keychain.len());
    }
    for f in &m.failed {
        tracing::warn!("renaming from Siftshot: {}: {}", f.path.display(), f.error);
    }
    m.libraries.iter().for_each(log_library);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LR: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:siftshot="http://siftshot.github.io/ns/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
   xmp:Rating="3"
   crs:Exposure2012="+0.70"
   siftshot:Pick="1"
   siftshot:Edit="{&quot;exposure&quot;:0.7}">
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>siftshot|beach</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
   <siftshot:Keywords>siftshot|beach</siftshot:Keywords>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#;

    #[test]
    fn a_sidecar_keeps_every_byte_but_the_namespace() {
        let out = rewrite_sidecar(LR).unwrap().unwrap();
        let want = LR
            .replace(r#"xmlns:siftshot="http://siftshot.github.io/ns/1.0/""#, r#"xmlns:shotseer="http://shotseer.github.io/ns/1.0/""#)
            .replace("siftshot:Pick", "shotseer:Pick")
            .replace("siftshot:Edit", "shotseer:Edit")
            .replace("<siftshot:Keywords>", "<shotseer:Keywords>")
            .replace("</siftshot:Keywords>", "</shotseer:Keywords>");
        assert_eq!(out, want);
        assert!(out.contains("<rdf:li>siftshot|beach</rdf:li>"), "values are Lightroom's: untouched");
        assert_eq!(crate::xmp::NS_SIFT, "http://shotseer.github.io/ns/1.0/");
        // Shotseer reads it as its own.
        let carried = crate::xmp::carried(&out);
        assert!(carried.edit.is_some(), "the edit travels: {carried:?}");
        // Again: nothing left to do.
        assert!(rewrite_sidecar(&out).unwrap().is_none());
    }

    #[test]
    fn a_sidecar_with_both_namespaces_keeps_the_newer_values() {
        let both = LR.replace(
            "   siftshot:Pick=\"1\"\n",
            "   siftshot:Pick=\"1\"\n   shotseer:Pick=\"-1\"\n    xmlns:shotseer=\"http://shotseer.github.io/ns/1.0/\"\n",
        );
        let out = rewrite_sidecar(&both).unwrap().unwrap();
        assert!(out.contains("shotseer:Pick=\"-1\"") && !out.contains("Pick=\"1\""), "{out}");
        assert_eq!(out.matches("xmlns:shotseer=").count(), 1, "{out}");
        assert!(!out.contains("siftshot:"), "{out}");
        crate::xmp::doc::Doc::parse(&out).unwrap();
    }

    #[test]
    fn other_sidecars_are_left_alone() {
        let plain = LR.replace("    xmlns:siftshot=\"http://siftshot.github.io/ns/1.0/\"\n", "").replace("   siftshot:Pick=\"1\"\n", "");
        let plain = plain
            .replace("   siftshot:Edit=\"{&quot;exposure&quot;:0.7}\">", ">")
            .replace("   <siftshot:Keywords>siftshot|beach</siftshot:Keywords>\n", "");
        assert!(rewrite_sidecar(&plain).unwrap().is_none());
    }

    fn old_library() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join(STATE_DIR);
        std::fs::create_dir_all(old.join("thumbs")).unwrap();
        std::fs::write(old.join("flags.json"), r#"{"2026-11-08/DSC00001.ARW":"pick"}"#).unwrap();
        std::fs::write(old.join("library-id"), "abc").unwrap();
        let day = d.path().join("2026-11-08");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("DSC00001.ARW"), b"raw").unwrap();
        std::fs::write(day.join("DSC00001.xmp"), LR).unwrap();
        std::fs::write(day.join("DSC00002.xmp"), LR.replace("siftshot", "other")).unwrap();
        d
    }

    #[test]
    fn a_library_moves_once_and_its_sidecars_follow() {
        let d = old_library();
        let dry = library(d.path(), true, false);
        assert!(dry.state_moved && dry.sidecars.len() == 1, "{dry:?}");
        assert!(d.path().join(STATE_DIR).is_dir(), "a dry run changes nothing");
        assert!(std::fs::read_to_string(d.path().join("2026-11-08/DSC00001.xmp")).unwrap().contains("siftshot:Pick"));

        let m = library(d.path(), false, false);
        assert!(m.state_moved && m.conflict.is_none() && m.failed.is_empty(), "{m:?}");
        assert_eq!(m.sidecars, [d.path().join("2026-11-08/DSC00001.xmp")]);
        let new = d.path().join(crate::library::STATE_DIR);
        assert!(!d.path().join(STATE_DIR).exists() && !new.join(PENDING).exists());
        assert_eq!(crate::library::load_flags(d.path()).get("2026-11-08/DSC00001.ARW").map(String::as_str), Some("pick"));
        assert_eq!(crate::library::library_id(d.path()).unwrap(), "abc", "the library keeps its identity");
        let xmp = std::fs::read_to_string(d.path().join("2026-11-08/DSC00001.xmp")).unwrap();
        assert!(xmp.contains("shotseer:Pick=\"1\"") && !xmp.contains("siftshot:"), "{xmp}");
        assert_eq!(std::fs::read_to_string(d.path().join("2026-11-08/DSC00002.xmp")).unwrap(), LR.replace("siftshot", "other"));

        let again = library(d.path(), false, true);
        assert!(!again.changed() && again.failed.is_empty(), "{again:?}");
    }

    #[test]
    fn an_interrupted_move_finishes_its_sidecars() {
        let d = old_library();
        std::fs::rename(d.path().join(STATE_DIR), d.path().join(crate::library::STATE_DIR)).unwrap();
        std::fs::write(d.path().join(crate::library::STATE_DIR).join(PENDING), b"").unwrap();
        ensure_library(d.path());
        assert!(!d.path().join(crate::library::STATE_DIR).join(PENDING).exists());
        assert!(std::fs::read_to_string(d.path().join("2026-11-08/DSC00001.xmp")).unwrap().contains("shotseer:Pick"));
    }

    #[test]
    fn both_folders_are_reported_never_merged() {
        let d = old_library();
        std::fs::create_dir_all(d.path().join(crate::library::STATE_DIR)).unwrap();
        let m = library(d.path(), false, false);
        assert!(m.conflict.is_some() && !m.state_moved && m.sidecars.is_empty(), "{m:?}");
        assert!(d.path().join(STATE_DIR).join("flags.json").is_file());
        assert!(std::fs::read_to_string(d.path().join("2026-11-08/DSC00001.xmp")).unwrap().contains("siftshot:Pick"));
    }

    #[test]
    fn opening_a_library_migrates_it() {
        let d = old_library();
        let photo = d.path().join("2026-11-08/DSC00001.ARW");
        assert_eq!(crate::library::root_of(&photo).as_deref(), Some(d.path()));
        assert!(d.path().join(crate::library::STATE_DIR).join("flags.json").is_file());
        assert!(!d.path().join(STATE_DIR).exists());
    }

    #[test]
    fn an_old_library_is_never_walked_as_photos() {
        // A nested library still under the old name is skipped like a new one, its state folder too.
        let d = tempfile::tempdir().unwrap();
        let inner = d.path().join("travel");
        std::fs::create_dir_all(inner.join(STATE_DIR).join("thumbs")).unwrap();
        std::fs::write(inner.join(STATE_DIR).join("thumbs").join("x.jpg"), b"jpg").unwrap();
        let seen: Vec<_> = walkdir::WalkDir::new(d.path()).into_iter().filter_entry(|e| !crate::library::skip_dir(e)).flatten().collect();
        assert!(seen.iter().all(|e| !e.path().starts_with(&inner)), "{seen:?}");
    }

    #[test]
    fn this_computers_folders_move_and_their_paths_follow() {
        let home = tempfile::tempdir().unwrap();
        let (config, cache, logs) = (home.path().join("Application Support"), home.path().join("Caches"), home.path().join("Logs"));
        let old = config.join(DIR);
        std::fs::create_dir_all(old.join("components/tool-clean-backdrop/abc")).unwrap();
        std::fs::create_dir_all(old.join("components/uv-python")).unwrap();
        std::fs::create_dir_all(old.join("components/ffmpeg")).unwrap();
        std::fs::create_dir_all(old.join("libraries")).unwrap();
        std::fs::write(old.join("libraries/abc.json"), "{}").unwrap();
        let lib = old_library();
        let wm = old.join("watermarks/ab.png");
        let settings = serde_json::json!({
            "photos": {"dest": lib.path()},
            "saved_pictures": [{"picture": wm, "name": "Logo"}],
            "elsewhere": "/Users/ana/Pictures/Siftshot",
        });
        std::fs::write(old.join("settings.json"), serde_json::to_vec_pretty(&settings).unwrap()).unwrap();
        std::fs::create_dir_all(cache.join(DIR).join("thumbs")).unwrap();
        std::fs::create_dir_all(logs.join(LOGS)).unwrap();
        std::fs::write(logs.join(LOGS).join("Siftshot.log"), "a line\n").unwrap();
        // A new cache folder already made: the old one stays and is said.
        std::fs::create_dir_all(cache.join(NEW_DIR)).unwrap();
        let p = Places {
            folders: vec![
                (old.clone(), config.join(NEW_DIR)),
                (cache.join(DIR), cache.join(NEW_DIR)),
                (logs.join(LOGS), logs.join(NEW_LOGS)),
            ],
            settings: config.join(NEW_DIR).join("settings.json"),
            keychain: false,
        };

        let dry = user_data(&p, true);
        assert_eq!(dry.moved.len(), 2, "{dry:?}");
        assert_eq!(dry.paths_repointed, 1, "{dry:?}");
        assert_eq!(dry.libraries.len(), 1, "{dry:?}");
        assert!(old.is_dir() && lib.path().join(STATE_DIR).is_dir(), "a dry run changes nothing");

        let m = user_data(&p, false);
        assert!(m.failed.is_empty(), "{m:?}");
        assert_eq!(m.moved.len(), 2);
        assert_eq!(m.left.len(), 1, "the cache: both there");
        assert!(!old.exists() && config.join(NEW_DIR).join("libraries/abc.json").is_file());
        assert!(config.join(NEW_DIR).join("components/ffmpeg").is_dir(), "components move");
        assert!(!config.join(NEW_DIR).join("components/tool-clean-backdrop").exists(), "uv's installs are made again");
        assert!(!config.join(NEW_DIR).join("components/uv-python").exists());
        assert_eq!(m.reinstall.len(), 2);
        let s: serde_json::Value = serde_json::from_slice(&std::fs::read(&p.settings).unwrap()).unwrap();
        assert_eq!(s["saved_pictures"][0]["picture"], serde_json::json!(config.join(NEW_DIR).join("watermarks/ab.png")));
        assert_eq!(s["elsewhere"], "/Users/ana/Pictures/Siftshot", "the owner's own folders are never renamed");
        assert_eq!(s["photos"]["dest"], serde_json::json!(lib.path()));
        assert!(logs.join(NEW_LOGS).join("Shotseer.log").is_file());
        assert_eq!(m.libraries.len(), 1);
        assert!(lib.path().join(crate::library::STATE_DIR).is_dir() && !lib.path().join(STATE_DIR).exists());

        let again = user_data(&p, false);
        assert!(!again.changed() && again.failed.is_empty(), "{again:?}");
    }

    #[test]
    fn secrets_move_to_the_new_service() {
        let d = tempfile::tempdir().unwrap();
        let (old, new) = (FileStore::new(d.path().join("old.json")), FileStore::new(d.path().join("new.json")));
        old.set("phone library install key", "k").unwrap();
        old.set("nexxara https://nexxara.media", "t").unwrap();
        old.set("unrelated", "u").unwrap();
        new.set("nexxara https://nexxara.media", "newer").unwrap();
        let names: Vec<String> =
            ["phone library install key", "nexxara https://nexxara.media", "phone library forget key x"].map(String::from).into();
        let mut failed = vec![];
        let moved = move_secrets(&old, &new, &names, false, &mut failed);
        assert!(failed.is_empty());
        assert_eq!(moved, ["phone library install key", "nexxara https://nexxara.media"]);
        assert_eq!(new.get("phone library install key").unwrap().as_deref(), Some("k"));
        assert_eq!(new.get("nexxara https://nexxara.media").unwrap().as_deref(), Some("newer"), "a newer sign-in stays");
        assert_eq!(old.get("phone library install key").unwrap(), None);
        assert_eq!(old.get("unrelated").unwrap().as_deref(), Some("u"), "only Shotseer's names");
    }
}
