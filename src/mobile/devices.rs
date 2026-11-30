//! Paired phones, the pairing window and the key that signs media addresses, in one small file
//! beside the settings (`mobile-devices.json`, 0600), changed under an OS file lock and written whole,
//! like the tether phones' store (`tether::phone::Phones`). The app and the CLI share it: a phone
//! revoked from `siftshot mobile revoke` is refused by the running app on its next request.
//!
//! - **Pairing**: [`Devices::open_pairing`] makes a one-time code (10 Crockford base32 characters,
//!   50 bits) that works for [`PAIR_WINDOW`] and is burned after [`PAIR_TRIES`] wrong tries. The QR
//!   code carries it; it can also be typed (an installed home-screen app has its own storage, so it
//!   may need pairing on its own).
//! - **Tokens**: the right code gives the phone a long-lived token (32 random bytes). Only its keyed
//!   hash is stored, so a copy of this file lets nobody in; every check compares every hash in
//!   constant time.
//! - **Scopes**: a device is paired [`Scope::Read`] (browse and share). Writes (flags, stars) are a
//!   later step: they will need [`Scope::Write`], given only when the owner ticks it.

use anyhow::Result;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a pairing code works once shown.
pub const PAIR_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Wrong codes a pairing window takes before its code is burned.
pub const PAIR_TRIES: u32 = 5;
/// The file beside the settings.
const STORE_FILE: &str = "mobile-devices.json";
const TOKEN_CONTEXT: &str = "siftshot phone library device token v1";
/// Crockford's base32: no I, L, O or U, so a typed code can't be misread.
const CODE_LETTERS: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// What a paired device may do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Browse the library and share pictures from it.
    #[default]
    Read,
    /// Also flag, star and label (not offered yet: the API refuses every write).
    Write,
}

/// A paired phone as the app and the CLI show it (never its token).
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileDevice")]
pub struct Device {
    /// Stable id (for Revoke).
    pub id: String,
    /// The name it gave ("iPhone", "Anna's iPhone").
    pub name: String,
    pub scope: Scope,
    /// When it paired (milliseconds since 1970).
    pub paired_ms: f64,
    /// When it last asked for anything.
    pub last_ms: Option<f64>,
    /// The address it last came from.
    pub address: Option<String>,
}

/// The pairing code being shown, and until when (milliseconds since 1970).
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobilePairing")]
pub struct Pairing {
    pub code: String,
    pub until_ms: f64,
    /// Wrong codes tried so far (burned at [`PAIR_TRIES`]).
    pub wrong: u32,
}

/// Why a pairing attempt was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No code is being shown (or it timed out, or was used).
    Closed,
    /// A wrong code; `left` tries before it's burned.
    Wrong { left: u32 },
    /// That was the last try: the code no longer works.
    Burned,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Stored {
    id: String,
    name: String,
    token_hash: String,
    #[serde(default)]
    scope: Scope,
    paired_ms: f64,
    #[serde(default)]
    last_ms: Option<f64>,
    #[serde(default)]
    address: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct StoredPairing {
    code: String,
    until_ms: f64,
    #[serde(default)]
    wrong: u32,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Store {
    #[serde(default)]
    devices: Vec<Stored>,
    #[serde(default)]
    pairing: Option<StoredPairing>,
    /// Hex of 32 random bytes: signs media addresses (`/m/…`), see [`super::api`].
    #[serde(default)]
    media_key: String,
}

fn token_hash(token: &str) -> String {
    blake3::Hash::from(blake3::derive_key(TOKEN_CONTEXT, token.as_bytes())).to_hex().to_string()
}

pub(crate) fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// 32 bytes from the OS random source (two v4 UUIDs, 244 random bits, hashed together).
pub(crate) fn random32() -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(uuid::Uuid::new_v4().as_bytes());
    h.update(uuid::Uuid::new_v4().as_bytes());
    *h.finalize().as_bytes()
}

/// Constant-time equality.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// A new pairing code: 10 characters of Crockford base32 (50 random bits).
fn new_code() -> String {
    let r = random32();
    let mut v = u64::from_le_bytes([r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]]);
    (0..10)
        .map(|_| {
            let c = CODE_LETTERS[(v & 31) as usize] as char;
            v >>= 5;
            c
        })
        .collect()
}

/// A typed code as the store compares it: upper case, without spaces or dashes, with the letters
/// people mistake for digits read as those digits (Crockford's rule).
pub fn normalise_code(code: &str) -> String {
    code.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// A code shown in two groups of five, to read out or type ("7KQ2M-X9D4R").
pub fn spaced(code: &str) -> String {
    if code.len() == 10 { format!("{}-{}", &code[..5], &code[5..]) } else { code.to_string() }
}

/// A device's name as it gave it: no control characters, at most 64 characters.
fn clean_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let n = n.trim();
    if n.is_empty() { "Phone".into() } else { n.to_string() }
}

fn shown(d: &Stored) -> Device {
    Device {
        id: d.id.clone(),
        name: d.name.clone(),
        scope: d.scope,
        paired_ms: d.paired_ms,
        last_ms: d.last_ms,
        address: d.address.clone(),
    }
}

/// The paired devices and the pairing window (see the module's docs).
#[derive(Debug, Clone)]
pub struct Devices {
    path: PathBuf,
}

impl Devices {
    /// Beside the settings in use (`SIFTSHOT_CONFIG` under test).
    pub fn beside_settings() -> Devices {
        Devices::beside(&crate::config::Settings::path())
    }
    /// Beside the settings file `config`.
    pub fn beside(config: &Path) -> Devices {
        Devices { path: config.with_file_name(STORE_FILE) }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn load(&self) -> Store {
        std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn update<T>(&self, f: impl FnOnce(&mut Store) -> T) -> Result<T> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let lock = std::fs::File::create(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut s = self.load();
        let out = f(&mut s);
        let r = crate::tether::phone::write_private(&self.path, &serde_json::to_vec_pretty(&s)?);
        let _ = lock.unlock();
        r.map(|()| out)
    }

    /// Every paired device, in pairing order.
    pub fn list(&self) -> Vec<Device> {
        self.load().devices.iter().map(shown).collect()
    }

    /// The code being shown, if a window is open.
    pub fn pairing(&self) -> Option<Pairing> {
        self.load().pairing.filter(|p| p.until_ms > now_ms()).map(|p| Pairing { code: p.code, until_ms: p.until_ms, wrong: p.wrong })
    }

    /// Open a pairing window with a new code (a code shown before stops working).
    pub fn open_pairing(&self) -> Result<Pairing> {
        let code = new_code();
        let until_ms = now_ms() + PAIR_WINDOW.as_millis() as f64;
        self.update(|s| s.pairing = Some(StoredPairing { code: code.clone(), until_ms, wrong: 0 }))?;
        Ok(Pairing { code, until_ms, wrong: 0 })
    }

    /// Stop showing the code.
    pub fn close_pairing(&self) -> Result<()> {
        self.update(|s| s.pairing = None)
    }

    /// A pairing attempt. The right code pairs the device (once: the window closes) and returns its
    /// new token, which only that device ever sees.
    pub fn pair(&self, code: &str, name: &str, ip: IpAddr) -> Result<std::result::Result<(String, Device), Refusal>> {
        let code = normalise_code(code);
        self.update(|s| {
            let Some(p) = s.pairing.as_mut().filter(|p| p.until_ms > now_ms()) else {
                s.pairing = None;
                return Err(Refusal::Closed);
            };
            if !same(&code, &p.code) {
                p.wrong += 1;
                if p.wrong >= PAIR_TRIES {
                    s.pairing = None;
                    return Err(Refusal::Burned);
                }
                return Err(Refusal::Wrong { left: PAIR_TRIES - p.wrong });
            }
            s.pairing = None;
            let r = random32();
            let token = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, r);
            let d = Stored {
                id: blake3::hash(&r).to_hex()[..12].to_string(),
                name: clean_name(name),
                token_hash: token_hash(&token),
                scope: Scope::Read,
                paired_ms: now_ms(),
                last_ms: Some(now_ms()),
                address: Some(ip.to_string()),
            };
            let out = shown(&d);
            s.devices.push(d);
            Ok((token, out))
        })
    }

    /// The device this token belongs to (every stored hash is compared, so the time taken says
    /// nothing about which one matched).
    pub fn authorize(&self, token: &str) -> Option<Device> {
        if token.is_empty() || token.len() > 128 {
            return None;
        }
        let h = token_hash(token);
        let mut found = None;
        for d in &self.load().devices {
            if same(&d.token_hash, &h) {
                found = Some(shown(d));
            }
        }
        found
    }

    /// Is `id` still paired (media addresses carry the device's id, so a revoke stops them too)?
    pub fn is_paired(&self, id: &str) -> bool {
        self.load().devices.iter().any(|d| d.id == id)
    }

    /// Remember that `id` was just seen at `ip` (at most once a minute, to spare the disk).
    pub fn seen(&self, id: &str, ip: IpAddr) -> Result<()> {
        let fresh = self.load().devices.iter().any(|d| {
            d.id == id && d.address.as_deref() == Some(ip.to_string().as_str()) && d.last_ms.is_some_and(|t| now_ms() - t < 60_000.0)
        });
        if fresh {
            return Ok(());
        }
        self.update(|s| {
            if let Some(d) = s.devices.iter_mut().find(|d| d.id == id) {
                d.last_ms = Some(now_ms());
                d.address = Some(ip.to_string());
            }
        })
    }

    /// Revoke devices by id or name (`None`: every one). Returns those revoked.
    pub fn revoke(&self, which: Option<&str>) -> Result<Vec<Device>> {
        self.update(|s| {
            let (gone, kept): (Vec<_>, Vec<_>) = s.devices.drain(..).partition(|d| which.is_none_or(|w| d.id == w || d.name == w));
            s.devices = kept;
            gone.iter().map(shown).collect()
        })
    }

    /// The key that signs media addresses, made on first use.
    pub fn media_key(&self) -> Result<[u8; 32]> {
        let parse = |h: &str| -> Option<[u8; 32]> {
            let b: Vec<u8> = (0..h.len()).step_by(2).filter_map(|i| u8::from_str_radix(h.get(i..i + 2)?, 16).ok()).collect();
            b.try_into().ok()
        };
        if let Some(k) = parse(&self.load().media_key) {
            return Ok(k);
        }
        self.update(|s| {
            if parse(&s.media_key).is_none() {
                s.media_key = blake3::Hash::from(random32()).to_hex().to_string();
            }
            parse(&s.media_key).unwrap_or([0; 32])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip() -> IpAddr {
        "192.168.1.20".parse().unwrap()
    }

    #[test]
    fn a_code_pairs_once_and_its_token_authorizes() {
        let dir = tempfile::tempdir().unwrap();
        let d = Devices::beside(&dir.path().join("settings.json"));
        assert_eq!(d.pair("ABCDEFGHJK", "iPhone", ip()).unwrap(), Err(Refusal::Closed));
        let p = d.open_pairing().unwrap();
        assert_eq!(p.code.len(), 10);
        let (token, dev) = d.pair(&spaced(&p.code).to_lowercase(), "iPhone", ip()).unwrap().unwrap();
        assert_eq!(dev.scope, Scope::Read);
        assert_eq!(d.authorize(&token).unwrap().id, dev.id);
        assert!(d.authorize("not-a-token").is_none());
        assert!(d.authorize("").is_none());
        // Used: the window closed.
        assert_eq!(d.pair(&p.code, "Other", ip()).unwrap(), Err(Refusal::Closed));
        // Only the hash is kept.
        let raw = std::fs::read_to_string(d.path()).unwrap();
        assert!(!raw.contains(&token));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.path()).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn wrong_codes_burn_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let d = Devices::beside(&dir.path().join("settings.json"));
        let p = d.open_pairing().unwrap();
        for left in (1..PAIR_TRIES).rev() {
            assert_eq!(d.pair("0000000000", "x", ip()).unwrap(), Err(Refusal::Wrong { left }));
        }
        assert_eq!(d.pair("0000000000", "x", ip()).unwrap(), Err(Refusal::Burned));
        assert_eq!(d.pair(&p.code, "x", ip()).unwrap(), Err(Refusal::Closed));
    }

    #[test]
    fn revoke_stops_a_token_and_its_media() {
        let dir = tempfile::tempdir().unwrap();
        let d = Devices::beside(&dir.path().join("settings.json"));
        let p = d.open_pairing().unwrap();
        let (token, dev) = d.pair(&p.code, "iPhone", ip()).unwrap().unwrap();
        assert!(d.is_paired(&dev.id));
        assert_eq!(d.revoke(Some(&dev.id)).unwrap().len(), 1);
        assert!(d.authorize(&token).is_none());
        assert!(!d.is_paired(&dev.id));
    }

    #[test]
    fn codes_read_as_typed() {
        assert_eq!(normalise_code(" 7kq2m-x9d4r "), "7KQ2MX9D4R");
        assert_eq!(normalise_code("O1L"), "011");
        assert_eq!(spaced("7KQ2MX9D4R"), "7KQ2M-X9D4R");
    }

    #[test]
    fn media_key_is_stable() {
        let dir = tempfile::tempdir().unwrap();
        let d = Devices::beside(&dir.path().join("settings.json"));
        let k = d.media_key().unwrap();
        assert_ne!(k, [0; 32]);
        assert_eq!(d.media_key().unwrap(), k);
    }
}
