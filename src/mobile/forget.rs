//! **Forget this computer** (ADR 0025 addendum): the phone library switched off and everything it
//! set up taken away, here and at Cloudflare, so the next time it starts from nothing under a new
//! name. In order:
//!
//! 1. Switch it off (the settings, then the caller's `stop`: the app's runner, or waiting for the
//!    app from the CLI): no listener, no cloudflared, and no tick still asking the broker.
//! 2. Ask the broker to forget the install (`DELETE /v1/install`: its tunnel, tunnel CNAME, A/AAAA,
//!    `_acme-challenge` TXT and its entry). When it can't be reached, the rest still happens: the
//!    install's signing key is kept under [`pending_key_name`] and the id in [`PENDING_FILE`], and
//!    [`finish_pending`] tries again when the app starts and every 10 minutes while it runs, until
//!    the broker says done (or no longer knows the install). Nothing else is kept.
//! 3. Revoke every paired phone (the devices file goes, with its media key and any pairing code).
//! 4. Delete the tunnel token and the install key from the keychain.
//! 5. Delete the certificate, its key, the ACME accounts and the runner's leftovers.
//! 6. Make a new install id for next time.
//! 7. Say what was done ([`Forgotten`]).
//!
//! Switching off alone (not forgetting) leaves everything at Cloudflare as it is: switching on again
//! resumes at once, at the same address, with the phones' home-screen apps still working. The
//! broker releases what an install no longer uses after [`super::STALE_DAYS`] without a heartbeat.

use super::{broker, devices, state_dir, tunnel};
use crate::config::Settings;
use crate::publish::SecretStore;
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The forgets whose Cloudflare part is still to do, beside the settings.
pub const PENDING_FILE: &str = "mobile-forget-pending.json";

/// The keychain entry keeping a forgotten install's signing key until the broker has forgotten it.
pub fn pending_key_name(id: &str) -> String {
    format!("phone library forget key {id}")
}

/// A forget whose Cloudflare cleanup hasn't gone through yet.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileForgetPending")]
pub struct Pending {
    /// The forgotten install id.
    pub id: String,
    /// When it was forgotten here (ms since 1970).
    pub since_ms: f64,
    /// Tries at the broker so far.
    pub tries: u32,
    /// Why the last one failed.
    pub last_error: String,
}

/// How the Cloudflare part went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", rename = "MobileCloudflareCleanup")]
pub enum CloudflareCleanup {
    /// The broker removed the tunnel, the names and its entry.
    Done,
    /// The broker couldn't be reached: retried when the app starts and while it runs.
    Pending,
    /// Nothing there: this computer never set up a name.
    Nothing,
    /// Not asked (a test instance without a broker, or the signing key was already gone): the
    /// broker releases it after 30 days without a heartbeat.
    Skipped,
}

/// What a forget did (`shotseer mobile forget --json`, Settings › Phone).
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileForgotten")]
pub struct Forgotten {
    /// The install id forgotten (None: there was none).
    pub old_id: Option<String>,
    /// The id the phone library will use next time it's switched on.
    pub new_id: String,
    /// It was on, and was switched off.
    pub was_on: bool,
    pub cloudflare: CloudflareCleanup,
    /// The Cloudflare part in words.
    pub cloudflare_message: String,
    /// The phones that were paired.
    pub phones_revoked: Vec<devices::Device>,
    /// Keychain entries deleted.
    pub keychain_removed: Vec<String>,
    /// Files deleted (beside the settings).
    pub files_removed: Vec<String>,
}

/// The broker's half, behind a trait so tests can stand in for it.
pub trait Cloudflare {
    /// Forget install `id`, signing with its key (PKCS#8). Ok also when there was nothing left.
    fn forget(&self, id: &str, pkcs8: &[u8]) -> Result<()>;
}

/// The broker this build uses.
pub struct ViaBroker {
    url: String,
}

impl ViaBroker {
    /// An error under a test instance without `SHOTSEER_TEST_DNS_BROKER` (no broker may be asked).
    pub fn new() -> Result<ViaBroker> {
        Ok(ViaBroker { url: broker::Broker::url()? })
    }
}

impl Cloudflare for ViaBroker {
    fn forget(&self, id: &str, pkcs8: &[u8]) -> Result<()> {
        match broker::Broker::new(&self.url, id, pkcs8)?.forget() {
            Err(e) if broker::unknown_install(&e) => Ok(()),
            r => r,
        }
    }
}

fn pending_file(config: &Path) -> PathBuf {
    config.with_file_name(PENDING_FILE)
}

/// The forgets still waiting for the broker.
pub fn pending(config: &Path) -> Vec<Pending> {
    std::fs::read(pending_file(config)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Change the pending list under an OS lock (the app and the CLI share it).
fn update_pending<T>(config: &Path, f: impl FnOnce(&mut Vec<Pending>) -> T) -> Result<T> {
    let path = pending_file(config);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let lock = std::fs::File::create(path.with_extension("lock"))?;
    lock.lock()?;
    let mut v = pending(config);
    let out = f(&mut v);
    let r = if v.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    } else {
        crate::tether::phone::write_private(&path, &serde_json::to_vec_pretty(&v)?)
    };
    let _ = lock.unlock();
    if v.is_empty() {
        let _ = std::fs::remove_file(path.with_extension("lock"));
    }
    r.map(|()| out)
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// Try the Cloudflare part of every pending forget again. Returns those still pending.
pub fn finish_pending(config: &Path, secrets: &dyn SecretStore, cf: &dyn Cloudflare) -> Vec<Pending> {
    use base64::Engine as _;
    for p in pending(config) {
        let name = pending_key_name(&p.id);
        let key = secrets.get(&name).ok().flatten().and_then(|k| b64().decode(k.trim()).ok());
        let outcome = match &key {
            // The key is gone: it can't be asked; the broker releases it after STALE_DAYS.
            None => Ok(()),
            Some(k) => cf.forget(&p.id, k),
        };
        match outcome {
            Ok(()) => {
                let _ = update_pending(config, |v| v.retain(|x| x.id != p.id));
                let _ = secrets.delete(&name);
                tracing::info!("shotseer: phone library: Cloudflare forgot {}", p.id);
            }
            Err(e) => {
                let _ = update_pending(config, |v| {
                    if let Some(x) = v.iter_mut().find(|x| x.id == p.id) {
                        x.tries += 1;
                        x.last_error = format!("{e:#}");
                    }
                });
            }
        }
    }
    pending(config)
}

fn remove(path: &Path, removed: &mut Vec<String>) {
    if std::fs::remove_file(path).is_ok() {
        removed.push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    }
}

/// Forget this computer (see the module's docs). `cf`: None when no broker may be asked (a test
/// instance without one). `stop`: called once the settings say off; returns when nothing serves.
pub fn forget(config: &Path, secrets: &dyn SecretStore, cf: Option<&dyn Cloudflare>, stop: &mut dyn FnMut()) -> Result<Forgotten> {
    use base64::Engine as _;
    // 1. Off.
    let mut s = Settings::load_from(config);
    let was_on = s.mobile.on;
    let old_id = super::valid_label(&s.mobile.install_id).then(|| s.mobile.install_id.clone());
    s.mobile.on = false;
    s.save_to(config)?;
    stop();

    // 2. Cloudflare, through the broker.
    let key = secrets.get(broker::KEY_NAME).ok().flatten().and_then(|k| b64().decode(k.trim()).ok());
    let (cloudflare, cloudflare_message) = match (&old_id, &key, cf) {
        (None, _, _) => (CloudflareCleanup::Nothing, "Nothing to remove at Cloudflare: this computer never set up a name.".to_string()),
        (Some(_), None, _) => {
            (CloudflareCleanup::Nothing, "Nothing to remove at Cloudflare: this computer never registered its name.".to_string())
        }
        (Some(id), Some(_), None) => {
            (CloudflareCleanup::Skipped, format!("The DNS broker wasn't asked; it releases {id} after {} days.", super::STALE_DAYS))
        }
        (Some(id), Some(k), Some(cf)) => match cf.forget(id, k) {
            Ok(()) => (CloudflareCleanup::Done, format!("Removed {id}'s tunnel and names at Cloudflare.")),
            Err(e) => {
                let why = format!("{e:#}");
                let kept = secrets.set(&pending_key_name(id), &b64().encode(k)).is_ok()
                    && update_pending(config, |v| {
                        v.retain(|x| &x.id != id);
                        v.push(Pending { id: id.clone(), since_ms: devices::now_ms(), tries: 1, last_error: why.clone() });
                    })
                    .is_ok();
                if kept {
                    (
                        CloudflareCleanup::Pending,
                        format!(
                            "Couldn't reach the DNS broker ({why}). Shotseer removes {id}'s tunnel and names at Cloudflare when it can: next time it starts or comes online."
                        ),
                    )
                } else {
                    (
                        CloudflareCleanup::Skipped,
                        format!("Couldn't reach the DNS broker ({why}); the broker releases {id} after {} days.", super::STALE_DAYS),
                    )
                }
            }
        },
    };

    // 3. Every paired phone (the file goes whole: the media key and any pairing code with it).
    let devs = devices::Devices::beside(config);
    let phones_revoked = if devs.path().exists() { devs.revoke(None).unwrap_or_default() } else { vec![] };
    let mut files_removed = vec![];
    remove(devs.path(), &mut files_removed);
    let _ = std::fs::remove_file(devs.path().with_extension("lock"));

    // 4. The keychain.
    let mut keychain_removed = vec![];
    for name in [tunnel::TOKEN_NAME, broker::KEY_NAME] {
        if secrets.get(name).ok().flatten().is_some() && secrets.delete(name).is_ok() {
            keychain_removed.push(name.to_string());
        }
    }

    // 5. The certificate, the ACME accounts, the runner's leftovers.
    let dir = state_dir(config);
    for f in ["cert.pem", "key.pem", "acme-production.json", "acme-staging.json", "cloudflared.pid"] {
        remove(&dir.join(f), &mut files_removed);
    }
    let _ = std::fs::remove_dir(&dir); // only if nothing else is in it
    remove(&config.with_file_name("mobile-status.json"), &mut files_removed);

    // 6. A new name for next time.
    let mut s = Settings::load_from(config);
    let mut new_id = super::new_install_id();
    while Some(&new_id) == old_id.as_ref() {
        new_id = super::new_install_id();
    }
    s.mobile.on = false;
    s.mobile.install_id = new_id.clone();
    s.save_to(config)?;

    Ok(Forgotten { old_id, new_id, was_on, cloudflare, cloudflare_message, phones_revoked, keychain_removed, files_removed })
}

/// From outside the app (the CLI): wait until the running app, if any, has stopped serving (it
/// reads the settings every half minute and writes what it does to `mobile-status.json`), then
/// stop a cloudflared it left behind.
pub fn wait_for_app(config: &Path, since_ms: f64, timeout: Duration) {
    let until = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < until {
        match super::last_runtime(config) {
            // No app running it (or not for a while).
            None => break,
            Some(r) if r.step == super::Step::Off && r.at_ms >= since_ms => break,
            Some(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    tunnel::reap(&tunnel::pidfile(config));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The broker: up (records what it was asked, with which key), down, or no longer knowing it.
    #[derive(Default)]
    struct FakeBroker {
        down: Mutex<bool>,
        asked: Mutex<Vec<(String, Vec<u8>)>>,
    }
    impl Cloudflare for FakeBroker {
        fn forget(&self, id: &str, pkcs8: &[u8]) -> Result<()> {
            if *self.down.lock().unwrap() {
                anyhow::bail!("couldn't reach the DNS broker (connection refused)");
            }
            self.asked.lock().unwrap().push((id.to_string(), pkcs8.to_vec()));
            Ok(())
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        config: PathBuf,
        secrets: crate::publish::secrets::FileStore,
        key: Vec<u8>,
    }

    /// A computer with the phone library on, registered, a tunnel token, a certificate, ACME
    /// accounts, a paired phone and a pairing code showing.
    fn set_up() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("settings.json");
        let mut s = Settings::default();
        s.mobile.on = true;
        s.mobile.install_id = "k3j9x2qa".into();
        s.save_to(&config).unwrap();
        let secrets = crate::publish::secrets::FileStore::new(dir.path().join("secrets.json"));
        let key = broker::install_key(&secrets).unwrap();
        secrets.set(tunnel::TOKEN_NAME, "eyJ-tunnel-token").unwrap();
        secrets.set("nexxara token", "not the phone library's").unwrap();
        let st = state_dir(&config);
        std::fs::create_dir_all(&st).unwrap();
        for f in ["cert.pem", "key.pem", "acme-production.json", "acme-staging.json", "cloudflared.pid"] {
            std::fs::write(st.join(f), "x").unwrap();
        }
        let devs = devices::Devices::beside(&config);
        let code = devs.open_pairing().unwrap().code;
        devs.pair(&code, "Isaac's iPhone", "192.168.1.30".parse().unwrap()).unwrap().unwrap();
        devs.open_pairing().unwrap();
        Setup { _dir: dir, config, secrets, key }
    }

    fn assert_forgotten_here(t: &Setup, f: &Forgotten) {
        let s = Settings::load_from(&t.config).mobile;
        assert!(!s.on);
        assert_eq!(f.old_id.as_deref(), Some("k3j9x2qa"));
        assert_ne!(s.install_id, "k3j9x2qa", "a new id");
        assert_eq!(s.install_id, f.new_id);
        assert!(super::super::valid_label(&f.new_id) && f.new_id.len() == 8);
        assert!(f.was_on);
        assert_eq!(f.phones_revoked.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Isaac's iPhone"]);
        let devs = devices::Devices::beside(&t.config);
        assert!(devs.list().is_empty() && devs.pairing().is_none() && !devs.path().exists());
        assert_eq!(f.keychain_removed, [tunnel::TOKEN_NAME, broker::KEY_NAME]);
        assert_eq!(t.secrets.get(tunnel::TOKEN_NAME).unwrap(), None);
        assert_eq!(t.secrets.get(broker::KEY_NAME).unwrap(), None);
        assert!(t.secrets.get("nexxara token").unwrap().is_some(), "other secrets stay");
        assert!(!state_dir(&t.config).exists(), "the certificate, its key and the ACME accounts are gone");
        assert!(f.files_removed.contains(&"mobile-devices.json".to_string()));
        assert!(f.files_removed.contains(&"cert.pem".to_string()));
    }

    #[test]
    fn forgets_everything_here_and_asks_the_broker_with_the_old_key() {
        let t = set_up();
        let cf = FakeBroker::default();
        let mut stopped = 0;
        let f = forget(&t.config, &t.secrets, Some(&cf), &mut || {
            // Called once the settings say off.
            assert!(!Settings::load_from(&t.config).mobile.on);
            stopped += 1;
        })
        .unwrap();
        assert_eq!(stopped, 1);
        assert_eq!(f.cloudflare, CloudflareCleanup::Done);
        assert_eq!(*cf.asked.lock().unwrap(), [("k3j9x2qa".to_string(), t.key.clone())]);
        assert_forgotten_here(&t, &f);
        assert!(pending(&t.config).is_empty());
        assert_eq!(t.secrets.get(&pending_key_name("k3j9x2qa")).unwrap(), None);
    }

    #[test]
    fn broker_down_does_the_local_part_and_finishes_later() {
        let t = set_up();
        let cf = FakeBroker::default();
        *cf.down.lock().unwrap() = true;
        let f = forget(&t.config, &t.secrets, Some(&cf), &mut || {}).unwrap();
        assert_eq!(f.cloudflare, CloudflareCleanup::Pending);
        assert!(f.cloudflare_message.contains("when it can"), "{}", f.cloudflare_message);
        assert_forgotten_here(&t, &f);
        // The marker: the id, and its key kept apart from the (deleted) install key.
        let p = pending(&t.config);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].id.as_str(), p[0].tries), ("k3j9x2qa", 1));
        assert!(p[0].last_error.contains("connection refused"));
        assert!(t.secrets.get(&pending_key_name("k3j9x2qa")).unwrap().is_some());
        assert_eq!(super::super::status(&t.config, None).forget_pending, p);
        // Still down: kept, counted.
        assert_eq!(finish_pending(&t.config, &t.secrets, &cf)[0].tries, 2);
        // Back: done with the old key, and nothing left behind.
        *cf.down.lock().unwrap() = false;
        assert!(finish_pending(&t.config, &t.secrets, &cf).is_empty());
        assert_eq!(*cf.asked.lock().unwrap(), [("k3j9x2qa".to_string(), t.key.clone())]);
        assert!(pending(&t.config).is_empty());
        assert!(!pending_file(&t.config).exists());
        assert_eq!(t.secrets.get(&pending_key_name("k3j9x2qa")).unwrap(), None);
        // Again: nothing to do.
        assert!(finish_pending(&t.config, &t.secrets, &cf).is_empty());
        assert_eq!(cf.asked.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_computer_never_set_up_just_gets_a_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("settings.json");
        Settings::default().save_to(&config).unwrap();
        let secrets = crate::publish::secrets::FileStore::new(dir.path().join("secrets.json"));
        let cf = FakeBroker::default();
        let f = forget(&config, &secrets, Some(&cf), &mut || {}).unwrap();
        assert_eq!(f.cloudflare, CloudflareCleanup::Nothing);
        assert!(f.old_id.is_none() && !f.was_on && f.phones_revoked.is_empty() && f.keychain_removed.is_empty());
        assert!(cf.asked.lock().unwrap().is_empty());
        assert_eq!(Settings::load_from(&config).mobile.install_id, f.new_id);
        // No broker allowed (a test instance): the local part only, said so.
        let t = set_up();
        let f = forget(&t.config, &t.secrets, None, &mut || {}).unwrap();
        assert_eq!(f.cloudflare, CloudflareCleanup::Skipped);
        assert_forgotten_here(&t, &f);
        assert!(pending(&t.config).is_empty());
    }
}
