//! The phone library's certificate: Let's Encrypt for exactly `<install-id>.lan.<zone>`, proven
//! with a DNS-01 challenge (a TXT record at `_acme-challenge.<host>` made through the owner's
//! Cloudflare token, removed afterwards), renewed when a third of its life or 30 days is left,
//! whichever comes first. No wildcard; the certificate's key is made here and never leaves this
//! computer (only a signing request goes to Let's Encrypt).
//!
//! Files, in the phone library's folder beside the settings ([`super::state_dir`]), private to
//! this user: `acme-<production|staging>.json` (the ACME account), `cert.pem` (the chain),
//! `key.pem` (its key).
//!
//! Let's Encrypt's checks happen on its side against Cloudflare's name servers, so nothing here
//! can be tested end to end without a real zone. The tests cover the parts that don't need one:
//! the files, renewal timing and that the challenge record is always cleaned up (with a fake
//! issuer standing in for Let's Encrypt).

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Which Let's Encrypt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AcmeServer {
    /// Real certificates phones trust.
    #[default]
    Production,
    /// Let's Encrypt's staging server: generous limits, certificates no phone trusts (trying out).
    Staging,
}

impl AcmeServer {
    pub fn directory(self) -> &'static str {
        match self {
            AcmeServer::Production => instant_acme::LetsEncrypt::Production.url(),
            AcmeServer::Staging => instant_acme::LetsEncrypt::Staging.url(),
        }
    }
    fn file_name(self) -> &'static str {
        match self {
            AcmeServer::Production => "acme-production.json",
            AcmeServer::Staging => "acme-staging.json",
        }
    }
}

/// What the certificate on disk is for and until when.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileCert")]
pub struct CertInfo {
    /// The one name it covers.
    pub host: String,
    /// Valid from / until (milliseconds since 1970).
    pub from_ms: f64,
    pub until_ms: f64,
    /// Who issued it ("R11", "(STAGING) …").
    pub issuer: String,
}

/// A chain and its key, as PEM.
#[derive(Clone)]
pub struct CertPem {
    pub chain: String,
    pub key: String,
}

impl std::fmt::Debug for CertPem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CertPem { … }") // never the key
    }
}

/// What the leaf certificate of `chain_pem` says about itself.
pub fn info(chain_pem: &str) -> Result<CertInfo> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(chain_pem.as_bytes()).map_err(|e| anyhow::anyhow!("not a certificate: {e}"))?;
    let cert = pem.parse_x509().map_err(|e| anyhow::anyhow!("not a certificate: {e}"))?;
    let v = cert.validity();
    let host = cert
        .subject_alternative_name()
        .ok()
        .flatten()
        .and_then(|s| {
            s.value.general_names.iter().find_map(|g| match g {
                x509_parser::extensions::GeneralName::DNSName(n) => Some(n.to_string()),
                _ => None,
            })
        })
        .unwrap_or_default();
    let issuer = cert.issuer().iter_common_name().next().and_then(|c| c.as_str().ok()).unwrap_or("").to_string();
    Ok(CertInfo { host, from_ms: v.not_before.timestamp() as f64 * 1000.0, until_ms: v.not_after.timestamp() as f64 * 1000.0, issuer })
}

/// Should a certificate for `host` be (re)issued? None on disk, another name, or within its
/// renewal window: 30 days before it runs out, or the last third of its life for short-lived
/// certificates (Let's Encrypt is moving to 45 days).
pub fn needs_issue(have: Option<&CertInfo>, host: &str, now_ms: f64) -> bool {
    let Some(c) = have else { return true };
    if !c.host.eq_ignore_ascii_case(host) {
        return true;
    }
    let life = (c.until_ms - c.from_ms).max(0.0);
    let window = (30.0 * 86_400_000.0f64).min(life / 3.0);
    now_ms >= c.until_ms - window
}

/// The certificate files in `dir`.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Store {
        Store { dir: dir.to_path_buf() }
    }
    pub fn load(&self) -> Option<(CertPem, CertInfo)> {
        let chain = std::fs::read_to_string(self.dir.join("cert.pem")).ok()?;
        let key = std::fs::read_to_string(self.dir.join("key.pem")).ok()?;
        let i = info(&chain).ok()?;
        Some((CertPem { chain, key }, i))
    }
    pub fn save(&self, c: &CertPem) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        crate::tether::phone::write_private(&self.dir.join("key.pem"), c.key.as_bytes())?;
        crate::tether::phone::write_private(&self.dir.join("cert.pem"), c.chain.as_bytes())?;
        Ok(())
    }
    /// Forget the certificate (another zone chosen, or turned off for good).
    pub fn clear(&self) {
        for f in ["cert.pem", "key.pem"] {
            let _ = std::fs::remove_file(self.dir.join(f));
        }
    }
    fn account_file(&self, server: AcmeServer) -> PathBuf {
        self.dir.join(server.file_name())
    }
}

/// Where the DNS-01 challenge record goes (Cloudflare in the app; a fake in tests).
pub trait Txt {
    /// Put up `value` at `name`; returns an id to take it down by.
    fn add(&self, name: &str, value: &str) -> Result<String>;
    fn remove(&self, id: &str) -> Result<()>;
}

/// Something that issues certificates through a [`Txt`] (Let's Encrypt, or a fake in tests).
pub trait Issuer {
    fn issue(&self, host: &str, txt: &dyn Txt) -> Result<CertPem>;
}

/// Let's Encrypt over ACME (instant-acme, rustls with ring), DNS-01.
pub struct LetsEncrypt {
    pub server: AcmeServer,
    pub store: Store,
    /// How long to let Cloudflare's name servers pick up the TXT record before asking Let's
    /// Encrypt to look (they're usually there within seconds).
    pub settle: Duration,
}

impl Issuer for LetsEncrypt {
    fn issue(&self, host: &str, txt: &dyn Txt) -> Result<CertPem> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        // Every record put up is taken down again, whatever happens.
        let made: std::cell::RefCell<Vec<String>> = Default::default();
        let out = rt.block_on(self.order(host, txt, &made));
        for id in made.borrow().iter() {
            if let Err(e) = txt.remove(id) {
                tracing::warn!("shotseer: phone library: couldn't remove the challenge record: {e:#}");
            }
        }
        out
    }
}

impl LetsEncrypt {
    async fn account(&self) -> Result<instant_acme::Account> {
        use instant_acme::{Account, AccountCredentials, NewAccount};
        let file = self.store.account_file(self.server);
        if let Some(creds) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<AccountCredentials>(&b).ok()) {
            return Ok(Account::builder()?.from_credentials(creds).await?);
        }
        let (acct, creds) = Account::builder()?
            .create(
                &NewAccount { contact: &[], terms_of_service_agreed: true, only_return_existing: false },
                self.server.directory().into(),
                None,
            )
            .await
            .context("creating a Let's Encrypt account")?;
        std::fs::create_dir_all(&self.store.dir)?;
        crate::tether::phone::write_private(&file, &serde_json::to_vec(&creds)?)?;
        Ok(acct)
    }

    async fn order(&self, host: &str, txt: &dyn Txt, made: &std::cell::RefCell<Vec<String>>) -> Result<CertPem> {
        use instant_acme::{AuthorizationStatus, ChallengeType, Identifier, NewOrder, OrderStatus, RetryPolicy};
        let acct = self.account().await?;
        let ids = [Identifier::Dns(host.to_string())];
        let mut order = acct.new_order(&NewOrder::new(&ids)).await.context("asking Let's Encrypt for a certificate")?;
        let mut auths = order.authorizations();
        while let Some(a) = auths.next().await {
            let mut a = a?;
            match a.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                s => bail!("Let's Encrypt's check for {host} is {s:?}"),
            }
            let mut ch = a.challenge(ChallengeType::Dns01).context("Let's Encrypt offered no DNS check")?;
            let name = format!("_acme-challenge.{}", ch.identifier());
            made.borrow_mut().push(txt.add(&name, &ch.key_authorization().dns_value())?);
            tokio::time::sleep(self.settle).await;
            ch.set_ready().await?;
        }
        let policy = RetryPolicy::new().initial_delay(Duration::from_secs(2)).timeout(Duration::from_secs(180));
        let status = order.poll_ready(&policy).await?;
        if status != OrderStatus::Ready {
            bail!("Let's Encrypt couldn't confirm the DNS record ({status:?})");
        }
        // instant-acme makes the key (rcgen, ECDSA P-256) here and sends only the signing request.
        let key = order.finalize().await?;
        let chain = order.poll_certificate(&policy).await?;
        Ok(CertPem { chain, key })
    }
}

/// Issue a certificate for `host` when [`needs_issue`] says so and save it. Returns the one in use.
pub fn ensure(store: &Store, host: &str, issuer: &dyn Issuer, txt: &dyn Txt, now_ms: f64) -> Result<(CertPem, CertInfo, bool)> {
    let have = store.load();
    if let Some((pem, i)) = &have
        && !needs_issue(Some(i), host, now_ms)
    {
        return Ok((pem.clone(), i.clone(), false));
    }
    match issuer.issue(host, txt) {
        Ok(pem) => {
            let i = info(&pem.chain)?;
            store.save(&pem)?;
            Ok((pem, i, true))
        }
        // A renewal that failed keeps the certificate that still works (tried again later).
        Err(e) => match have {
            Some((pem, i)) if i.host.eq_ignore_ascii_case(host) && now_ms < i.until_ms => {
                tracing::warn!("shotseer: phone library: renewing the certificate failed, keeping the current one: {e:#}");
                Ok((pem, i, false))
            }
            _ => Err(e),
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A certificate for `host` valid `days`, signed by a throwaway CA (tests only).
    pub(crate) fn test_cert(host: &str, days: i64) -> (CertPem, String) {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca.distinguished_name.push(rcgen::DnType::CommonName, "Test CA");
        let ca = rcgen::CertifiedIssuer::self_signed(ca, ca_key).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec![host.to_string()]).unwrap();
        let now = time::OffsetDateTime::now_utc();
        p.not_before = now - time::Duration::days(1);
        p.not_after = now + time::Duration::days(days);
        let leaf = p.signed_by(&key, &ca).unwrap();
        (CertPem { chain: leaf.pem(), key: key.serialize_pem() }, ca.as_ref().pem())
    }

    #[derive(Default)]
    pub(crate) struct FakeTxt {
        pub(crate) live: RefCell<Vec<(String, String, String)>>,
        pub(crate) ever: RefCell<usize>,
    }
    impl Txt for FakeTxt {
        fn add(&self, name: &str, value: &str) -> Result<String> {
            *self.ever.borrow_mut() += 1;
            let id = format!("r{}", self.ever.borrow());
            self.live.borrow_mut().push((id.clone(), name.into(), value.into()));
            Ok(id)
        }
        fn remove(&self, id: &str) -> Result<()> {
            self.live.borrow_mut().retain(|r| r.0 != id);
            Ok(())
        }
    }

    /// Stands in for Let's Encrypt: checks the TXT record is up, then signs, or fails.
    struct FakeIssuer {
        fail: bool,
        days: i64,
    }
    impl Issuer for FakeIssuer {
        fn issue(&self, host: &str, txt: &dyn Txt) -> Result<CertPem> {
            let id = txt.add(&format!("_acme-challenge.{host}"), "proof")?;
            let r = if self.fail { Err(anyhow::anyhow!("no")) } else { Ok(test_cert(host, self.days).0) };
            txt.remove(&id)?;
            r
        }
    }

    #[test]
    fn renewal_window() {
        let day = 86_400_000.0;
        let c = CertInfo { host: "a.lan.example.com".into(), from_ms: 0.0, until_ms: 90.0 * day, issuer: "R11".into() };
        assert!(!needs_issue(Some(&c), "a.lan.example.com", 59.0 * day));
        assert!(needs_issue(Some(&c), "a.lan.example.com", 60.0 * day));
        assert!(needs_issue(Some(&c), "b.lan.example.com", 1.0 * day));
        assert!(needs_issue(None, "a.lan.example.com", 0.0));
        // 45-day certificates renew with a third (15 days) left.
        let short = CertInfo { until_ms: 45.0 * day, ..c };
        assert!(!needs_issue(Some(&short), "a.lan.example.com", 29.0 * day));
        assert!(needs_issue(Some(&short), "a.lan.example.com", 30.5 * day));
    }

    #[test]
    fn issues_saves_privately_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let txt = FakeTxt::default();
        let host = "k3j9x2.lan.example.com";
        let (_, i, fresh) = ensure(&store, host, &FakeIssuer { fail: false, days: 90 }, &txt, super::super::devices::now_ms()).unwrap();
        assert!(fresh);
        assert_eq!(i.host, host);
        assert!(txt.live.borrow().is_empty(), "the challenge record was taken down");
        // Again: nothing to do.
        let (_, _, fresh) = ensure(&store, host, &FakeIssuer { fail: true, days: 90 }, &txt, super::super::devices::now_ms()).unwrap();
        assert!(!fresh);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.path().join("key.pem")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Due for renewal but the renewal fails: the working certificate stays.
        let (pem, _) = test_cert(host, 5);
        store.save(&pem).unwrap();
        let (_, i, fresh) = ensure(&store, host, &FakeIssuer { fail: true, days: 90 }, &txt, super::super::devices::now_ms()).unwrap();
        assert!(!fresh);
        assert!(i.until_ms > super::super::devices::now_ms());
        // Another name and a failure: an error, not a wrong certificate.
        assert!(ensure(&store, "other.lan.example.com", &FakeIssuer { fail: true, days: 90 }, &txt, 0.0).is_err());
    }
}
