//! The DNS broker's client (`services/dns-broker`, a Cloudflare Worker): the only thing that
//! holds a token for the zone. This install proves who it is with its own key and may only change
//! its own name, `<install-id>.siftshot.<zone>`, and that name's `_acme-challenge` TXT record; the
//! broker refuses public addresses.
//!
//! - **The install key**: ECDSA P-256, made once, kept in the OS keychain (`publish::secrets`, as
//!   PKCS#8). Its public half is bound to the install id the first time it registers (trust on
//!   first use); afterwards only that key moves the name.
//! - **Every request is signed**: `X-Siftshot-Id`, `-Time` (Unix seconds), `-Nonce` and `-Sig`, the
//!   signature (P1363, base64url) over `METHOD \n PATH \n id \n time \n nonce \n sha256(body) hex`.
//!   The broker checks it, the time (five minutes either way) and that the nonce is new.
//! - Registering could later also carry a Nexxara sign-in ([`Broker::register`]'s `proof`), so only
//!   Nexxara users get names; the broker ignores it today.

use anyhow::{Context, Result, bail};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use std::net::IpAddr;
use std::time::Duration;

/// The keychain entry for the install key.
pub const KEY_NAME: &str = "phone library install key";

/// May requests go to `url`? The broker in this build, or a loopback fake (tests).
pub fn allowed(url: &str) -> bool {
    if url == super::BROKER {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(h, _)| h);
    host == "127.0.0.1" || host == "localhost"
}

/// The broker, with this install's id and key.
pub struct Broker {
    url: String,
    id: String,
    key: EcdsaKeyPair,
    agent: ureq::Agent,
}

impl std::fmt::Debug for Broker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broker").field("url", &self.url).field("id", &self.id).finish_non_exhaustive()
    }
}

/// This install's key from `secrets`, made (and kept) now if there's none.
pub fn install_key(secrets: &dyn crate::publish::SecretStore) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    if let Some(k) = secrets.get(KEY_NAME)?.and_then(|s| b64.decode(s.trim()).ok())
        && EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &k, &SystemRandom::new()).is_ok()
    {
        return Ok(k);
    }
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
        .map_err(|_| anyhow::anyhow!("couldn't make the install key"))?;
    secrets.set(KEY_NAME, &b64.encode(pkcs8.as_ref()))?;
    Ok(pkcs8.as_ref().to_vec())
}

fn b64url(b: &[u8]) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, b)
}

/// What gets signed (the broker builds the same string).
pub fn signed_text(method: &str, path: &str, id: &str, time: u64, nonce: &str, body: &[u8]) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(body);
    let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
    format!("{method}\n{path}\n{id}\n{time}\n{nonce}\n{hex}")
}

impl Broker {
    /// The broker at `url` (this build's [`super::BROKER`], `SIFTSHOT_TEST_DNS_BROKER` under test).
    pub fn new(url: &str, id: &str, pkcs8: &[u8]) -> Result<Broker> {
        let url = url.trim_end_matches('/');
        if !allowed(url) {
            bail!("the DNS broker is {} (or a loopback fake in tests)", super::BROKER);
        }
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, &SystemRandom::new())
            .map_err(|_| anyhow::anyhow!("the install key can't be read"))?;
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(concat!("siftshot/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Ok(Broker { url: url.to_string(), id: id.to_string(), key, agent })
    }

    /// The broker this build uses (a test instance only ever a fake: `SIFTSHOT_TEST_DNS_BROKER`).
    pub fn url() -> Result<String> {
        match std::env::var("SIFTSHOT_TEST_DNS_BROKER") {
            Ok(u) => Ok(u),
            Err(_) if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() => bail!("a test instance doesn't use the DNS broker"),
            Err(_) => Ok(super::BROKER.to_string()),
        }
    }

    /// The public key (uncompressed P-256 point, base64url).
    pub fn public_key(&self) -> String {
        b64url(self.key.public_key().as_ref())
    }

    fn call(&self, method: &str, path: &str, body: serde_json::Value) -> Result<serde_json::Value> {
        let body = serde_json::to_vec(&body)?;
        let time = (super::devices::now_ms() / 1000.0) as u64;
        let nonce = b64url(&super::devices::random32()[..16]);
        let sig = self
            .key
            .sign(&SystemRandom::new(), signed_text(method, path, &self.id, time, &nonce, &body).as_bytes())
            .map_err(|_| anyhow::anyhow!("couldn't sign"))?;
        let url = format!("{}{path}", self.url);
        let rb = match method {
            "PUT" => self.agent.put(&url),
            "DELETE" => self.agent.delete(&url).force_send_body(),
            _ => self.agent.post(&url),
        };
        let mut resp = rb
            .header("Content-Type", "application/json")
            .header("X-Siftshot-Id", &self.id)
            .header("X-Siftshot-Time", time.to_string())
            .header("X-Siftshot-Nonce", &nonce)
            .header("X-Siftshot-Sig", b64url(sig.as_ref()))
            .send(&body[..])
            .with_context(|| format!("couldn't reach the DNS broker ({})", self.url))?;
        let status = resp.status().as_u16();
        let raw = resp.body_mut().with_config().limit(1 << 20).read_to_vec()?;
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap_or(serde_json::Value::Null);
        if !(200..300).contains(&status) {
            let msg = v["error"].as_str().map(String::from).unwrap_or_else(|| format!("HTTP {status}"));
            bail!("the DNS broker refused: {msg}");
        }
        Ok(v)
    }

    /// Bind this install's id to its key (the first time; afterwards a check). `proof`: a later
    /// sign-in (Nexxara) the broker may ask for; ignored today.
    pub fn register(&self, proof: Option<&str>) -> Result<String> {
        let v = self.call("POST", "/v1/register", serde_json::json!({ "id": self.id, "key": self.public_key(), "proof": proof }))?;
        Ok(v["host"].as_str().unwrap_or_default().to_string())
    }

    /// Point this install's name at `ips` (LAN addresses only: the broker refuses public ones).
    pub fn set_address(&self, ips: &[IpAddr]) -> Result<()> {
        self.call("PUT", "/v1/address", serde_json::json!({ "ips": ips.iter().map(IpAddr::to_string).collect::<Vec<_>>() }))?;
        Ok(())
    }

    /// Put up the DNS-01 challenge value.
    pub fn add_txt(&self, value: &str) -> Result<()> {
        self.call("PUT", "/v1/txt", serde_json::json!({ "value": value }))?;
        Ok(())
    }

    /// Take every challenge value down.
    pub fn clear_txt(&self) -> Result<()> {
        self.call("DELETE", "/v1/txt", serde_json::json!({}))?;
        Ok(())
    }
}

/// The DNS-01 record through the broker.
impl super::acme::Txt for Broker {
    fn add(&self, _name: &str, value: &str) -> Result<String> {
        self.add_txt(value)?;
        Ok(String::new())
    }
    fn remove(&self, _id: &str) -> Result<()> {
        self.clear_txt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_builds_broker_or_loopback() {
        assert!(allowed(super::super::BROKER));
        assert!(allowed("http://127.0.0.1:8787"));
        for bad in ["https://evil.example", "http://192.168.1.2:80", "https://127.0.0.1.evil.example"] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    #[test]
    fn the_key_is_made_once_and_signs() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::publish::secrets::FileStore::new(dir.path().join("s.json"));
        let k = install_key(&store).unwrap();
        assert_eq!(install_key(&store).unwrap(), k);
        let b = Broker::new("http://127.0.0.1:1", "k3j9x2qa", &k).unwrap();
        let pk = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, b.public_key()).unwrap();
        assert_eq!(pk.len(), 65);
        let msg = signed_text("PUT", "/v1/address", "k3j9x2qa", 1, "n", b"{}");
        let sig = b.key.sign(&SystemRandom::new(), msg.as_bytes()).unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &pk)
            .verify(msg.as_bytes(), sig.as_ref())
            .unwrap();
        assert!(msg.ends_with("44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"));
    }
}

/// A signature made here, for the broker's tests to verify (`services/dns-broker/test/`):
/// `cargo test --lib mobile::broker::vector -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn vector() {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::publish::secrets::FileStore::new(dir.path().join("s.json"));
    let b = Broker::new("http://127.0.0.1:1", "k3j9x2qa", &install_key(&store).unwrap()).unwrap();
    let body = br#"{"ips":["192.168.1.20"]}"#;
    let text = signed_text("PUT", "/v1/address", "k3j9x2qa", 1_790_000_000, "AAAAAAAAAAAAAAAAAAAAAA", body);
    let sig = b.key.sign(&SystemRandom::new(), text.as_bytes()).unwrap();
    println!("KEY={}\nSIG={}", b.public_key(), b64url(sig.as_ref()));
}
