//! Where a destination's sign-in token is kept: the OS keychain (macOS Keychain, Windows Credential
//! Manager, the Secret Service on Linux) through the `keyring` crate. Nothing else in Shotseer
//! holds a secret that lets someone act as the user on a website, so this is the one place.
//!
//! A computer without a keychain (a Linux box with no Secret Service running) degrades to a file
//! only the user can read, beside the settings, and the sheet says so (`Stored::File`). Tests and the
//! UI test never touch the real keychain: they pass a [`FileStore`] (or set `SHOTSEER_TEST_KEYCHAIN`
//! to a file, read only at the app's and the CLI's edge by [`default_store`]).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// The keychain's service name for every Shotseer secret.
pub const SERVICE: &str = "Shotseer";

/// Where a secret ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase", rename = "SecretStored")]
pub enum Stored {
    /// The OS keychain.
    Keychain,
    /// A file only this user can read (no keychain on this computer, or a test).
    File,
}

/// A place to keep secrets by name ("nexxara https://nexxara.media").
pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>>;
    fn set(&self, name: &str, secret: &str) -> Result<Stored>;
    fn delete(&self, name: &str) -> Result<()>;
    /// Where it keeps them.
    fn kind(&self) -> Stored;
}

/// The OS keychain, falling back to `fallback` when there's none.
pub struct Keychain {
    service: &'static str,
    fallback: FileStore,
}

impl Keychain {
    pub fn new(fallback: FileStore) -> Keychain {
        Keychain { service: SERVICE, fallback }
    }
    /// The keychain under another service name (the old product name's entries, `old_name`).
    pub fn for_service(service: &'static str, fallback: FileStore) -> Keychain {
        Keychain { service, fallback }
    }
    fn entry(&self, name: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(self.service, name).ok()
    }
}

impl SecretStore for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>> {
        if let Some(e) = self.entry(name) {
            match e.get_password() {
                Ok(s) => return Ok(Some(s)),
                Err(keyring::Error::NoEntry) => {}
                Err(err) => tracing::warn!("keychain read failed ({err}); trying the fallback file"),
            }
        }
        self.fallback.get(name)
    }
    fn set(&self, name: &str, secret: &str) -> Result<Stored> {
        if let Some(e) = self.entry(name) {
            match e.set_password(secret) {
                Ok(()) => {
                    // A copy left in the fallback file from a time without a keychain goes now.
                    let _ = self.fallback.delete(name);
                    return Ok(Stored::Keychain);
                }
                Err(err) => tracing::warn!("no keychain to keep the sign-in in ({err}); using a private file"),
            }
        }
        self.fallback.set(name, secret)
    }
    fn delete(&self, name: &str) -> Result<()> {
        if let Some(e) = self.entry(name) {
            match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(err) => tracing::warn!("keychain delete failed: {err}"),
            }
        }
        self.fallback.delete(name)
    }
    fn kind(&self) -> Stored {
        if keyring::Entry::store_status().is_ok() { Stored::Keychain } else { Stored::File }
    }
}

/// Secrets in one JSON file, readable only by its owner (0600 on Unix; the user's own profile on
/// Windows).
pub struct FileStore {
    path: PathBuf,
    lock: Mutex<()>,
}

#[derive(Default, Serialize, Deserialize)]
struct FileData {
    secrets: BTreeMap<String, String>,
}

impl FileStore {
    pub fn new(path: PathBuf) -> FileStore {
        FileStore { path, lock: Mutex::new(()) }
    }
    fn read(&self) -> FileData {
        std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn write(&self, d: &FileData) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(d)?;
        let tmp = self.path.with_extension("tmp");
        {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp).with_context(|| format!("writing {}", tmp.display()))?;
            std::io::Write::write_all(&mut f, &bytes)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

impl SecretStore for FileStore {
    fn get(&self, name: &str) -> Result<Option<String>> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        Ok(self.read().secrets.get(name).cloned())
    }
    fn set(&self, name: &str, secret: &str) -> Result<Stored> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut d = self.read();
        d.secrets.insert(name.to_string(), secret.to_string());
        self.write(&d)?;
        Ok(Stored::File)
    }
    fn delete(&self, name: &str) -> Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut d = self.read();
        if d.secrets.remove(name).is_some() {
            self.write(&d)?;
        }
        Ok(())
    }
    fn kind(&self) -> Stored {
        Stored::File
    }
}

/// The store the app and the CLI use: `SHOTSEER_TEST_KEYCHAIN=<file>` (tests: never the real
/// keychain), else the OS keychain with a private file beside the settings as the fallback.
pub fn default_store() -> Box<dyn SecretStore> {
    if let Some(f) = std::env::var_os("SHOTSEER_TEST_KEYCHAIN") {
        return Box::new(FileStore::new(PathBuf::from(f)));
    }
    let fallback = crate::config::Settings::path().with_file_name("secrets.json");
    Box::new(Keychain::new(FileStore::new(fallback)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_store_round_trips_and_is_private() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore::new(d.path().join("s").join("secrets.json"));
        assert_eq!(s.get("a").unwrap(), None);
        assert_eq!(s.set("a", "one").unwrap(), Stored::File);
        s.set("b", "two").unwrap();
        assert_eq!(s.get("a").unwrap().as_deref(), Some("one"));
        s.delete("a").unwrap();
        assert_eq!(s.get("a").unwrap(), None);
        assert_eq!(s.get("b").unwrap().as_deref(), Some("two"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.path().join("s").join("secrets.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the owner can read it");
        }
    }
}
