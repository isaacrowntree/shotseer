//! Nexxara (the owner's event media platform): device sign-in, the editions the user may upload
//! to, and uploads through its presigned-URL and confirm endpoints with Shotseer's metadata.
//! The API is described in docs/publish/nexxara.md (both sides build to it).

use super::{
    Account, Backoff, Cancel, Cancelled, Company, CreatedEdition, Destination, DeviceCode, EditionWatermark, Fatal, NewEdition, Outcome,
    Prepared, Publisher, RemotePhoto, SecretStore, Share, Try, WatermarkSet, retry,
};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;

pub struct Nexxara {
    server: String,
    store: Box<dyn SecretStore>,
    agent: ureq::Agent,
    backoff: Backoff,
    poll: Option<Duration>,
}

/// What's kept in the keychain: the token and who it's for (shown while offline).
#[derive(Serialize, Deserialize)]
struct Saved {
    token: String,
    email: String,
    name: Option<String>,
    token_name: String,
}

impl Nexxara {
    pub fn new(server: &str, store: Box<dyn SecretStore>) -> Nexxara {
        let agent = ureq::Agent::config_builder()
            .timeout_global(None)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .build()
            .into();
        Nexxara { server: server.trim().trim_end_matches('/').to_string(), store, agent, backoff: Backoff::default(), poll: None }
    }

    /// Retry faster (tests).
    pub fn with_backoff(mut self, b: Backoff) -> Nexxara {
        self.backoff = b;
        self
    }

    /// Check for approval this often instead of at Nexxara's interval (tests).
    pub fn with_poll(mut self, every: Duration) -> Nexxara {
        self.poll = Some(every);
        self
    }

    fn secret_name(&self) -> String {
        format!("nexxara {}", self.server)
    }

    fn saved(&self) -> Result<Option<Saved>> {
        Ok(self.store.get(&self.secret_name())?.and_then(|s| serde_json::from_str(&s).ok()))
    }

    fn token(&self) -> Result<String> {
        self.saved()?.map(|s| s.token).ok_or_else(|| Fatal("Not signed in to Nexxara: sign in first.".into()).into())
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server)
    }

    /// One JSON request, retried on network errors, 408, 429 and 5xx. Returns (status, body).
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        auth: bool,
        cancel: &Cancel,
        waiting: &mut dyn FnMut(&str),
    ) -> Result<(u16, Value)> {
        let token = if auth { Some(self.token()?) } else { None };
        retry(self.backoff, cancel, waiting, || {
            let url = self.url(path);
            let r = match (method, body) {
                ("GET", _) => {
                    let mut rb = self.agent.get(&url);
                    if let Some(t) = &token {
                        rb = rb.header("Authorization", &format!("Bearer {t}"));
                    }
                    rb.call()
                }
                (_, b) => {
                    let mut rb = self.agent.post(&url).header("Content-Type", "application/json");
                    if let Some(t) = &token {
                        rb = rb.header("Authorization", &format!("Bearer {t}"));
                    }
                    rb.send(serde_json::to_vec(b.unwrap_or(&json!({}))).unwrap_or_default().as_slice())
                }
            };
            match r {
                Err(e) => Try::Again(format!("Nexxara can't be reached ({e})")),
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let bytes = resp.body_mut().with_config().limit(16 << 20).read_to_vec().unwrap_or_default();
                    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    if status == 408 || status == 429 || status >= 500 {
                        Try::Again(format!("Nexxara answered {status}{}", message(&v).map(|m| format!(": {m}")).unwrap_or_default()))
                    } else {
                        Try::Ok((status, v))
                    }
                }
            }
        })
    }

    /// A JSON answer that must be 2xx; 401/403/413 end the job ([`Fatal`]).
    fn ok(&self, (status, v): (u16, Value)) -> Result<Value> {
        match status {
            200..=299 => Ok(v),
            401 => {
                let _ = self.store.delete(&self.secret_name());
                Err(Fatal("Nexxara no longer accepts this sign-in (it was revoked or expired): sign in again.".into()).into())
            }
            403 => Err(Fatal(message(&v).unwrap_or_else(|| "You don't have permission to upload to this gallery.".into())).into()),
            413 => Err(Fatal(message(&v).unwrap_or_else(|| "Your Nexxara storage is full.".into())).into()),
            _ => Err(anyhow!("{}", message(&v).unwrap_or_else(|| format!("Nexxara answered {status}")))),
        }
    }

    /// PUT `bytes` to one of Nexxara's own routes (Bearer, query parameters), retried like
    /// [`call`](Self::call). Returns (status, JSON body).
    fn put_bytes(&self, path: &str, query: &[(&str, String)], mime: &str, bytes: &[u8]) -> Result<(u16, Value)> {
        let token = self.token()?;
        retry(self.backoff, &Cancel::new(), &mut |_| {}, || {
            let mut rb = self.agent.put(self.url(path)).header("Authorization", &format!("Bearer {token}")).header("Content-Type", mime);
            for (k, v) in query {
                rb = rb.query(*k, v);
            }
            match rb.send(bytes) {
                Err(e) => Try::Again(format!("Nexxara can't be reached ({e})")),
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.body_mut().with_config().limit(1 << 20).read_to_vec().unwrap_or_default();
                    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    if status == 408 || status == 429 || status >= 500 {
                        Try::Again(format!("Nexxara answered {status}{}", message(&v).map(|m| format!(": {m}")).unwrap_or_default()))
                    } else {
                        Try::Ok((status, v))
                    }
                }
            }
        })
    }

    /// A 2xx answer, else the destination's own sentence (a refusal here ends nothing else).
    fn answer(&self, (status, v): (u16, Value)) -> Result<Value> {
        match status {
            200..=299 => Ok(v),
            401 => self.ok((status, v)),
            _ => Err(anyhow!("{}", message(&v).unwrap_or_else(|| format!("Nexxara answered {status}")))),
        }
    }

    /// PUT a file to a presigned URL: streamed, with progress, cancellable, retried.
    fn put(&self, url: &str, pr: &Prepared, on_bytes: &mut dyn FnMut(&str, u64, u64), cancel: &Cancel) -> Result<()> {
        retry(self.backoff, cancel, &mut |_| {}, || {
            let f = match std::fs::File::open(&pr.file) {
                Ok(f) => f,
                Err(e) => return Try::Stop(anyhow!("reading {}: {e}", pr.file.display())),
            };
            let mut reader = Watched { inner: f, sent: 0, size: pr.size, name: &pr.file_name, on: &mut *on_bytes, cancel };
            let r = self
                .agent
                .put(url)
                .header("Content-Type", &pr.mime)
                .header("Content-Length", &pr.size.to_string())
                .send(ureq::SendBody::from_reader(&mut reader));
            if cancel.is_cancelled() {
                return Try::Stop(Cancelled.into());
            }
            match r {
                Err(e) => Try::Again(format!("the upload was interrupted ({e})")),
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let _ = resp.body_mut().read_to_vec();
                    match status {
                        200..=299 => Try::Ok(()),
                        408 | 429 | 500..=599 => Try::Again(format!("storage answered {status}")),
                        _ => Try::Stop(anyhow!("storage refused the upload ({status})")),
                    }
                }
            }
        })
    }
}

/// The `error` (or `message`) of a JSON error answer.
fn message(v: &Value) -> Option<String> {
    v.get("message").or_else(|| v.get("error")).and_then(Value::as_str).map(str::to_string)
}

/// A file being sent: counts bytes for progress and stops when cancelled.
struct Watched<'a> {
    inner: std::fs::File,
    sent: u64,
    size: u64,
    name: &'a str,
    on: &'a mut dyn FnMut(&str, u64, u64),
    cancel: &'a Cancel,
}

impl Read for Watched<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(std::io::Error::other("cancelled"));
        }
        let cap = buf.len().min(256 << 10);
        let n = self.inner.read(&mut buf[..cap])?;
        self.sent += n as u64;
        (self.on)(self.name, self.sent, self.size);
        Ok(n)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodeAnswer {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: Option<String>,
    expires_in: Option<u32>,
    interval: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenAnswer {
    access_token: String,
    name: Option<String>,
    user: TokenUser,
}

#[derive(Deserialize)]
struct TokenUser {
    email: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tree {
    companies: Vec<TreeCompany>,
    /// Contract v1.1: where the user may create galleries.
    #[serde(default)]
    creatable_companies: Vec<Company>,
}
#[derive(Deserialize)]
struct TreeCompany {
    name: String,
    #[serde(default)]
    events: Vec<Event>,
}
#[derive(Deserialize)]
struct Event {
    name: String,
    #[serde(default)]
    editions: Vec<Edition>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edition {
    id: String,
    name: String,
    start_date: Option<String>,
    #[serde(default)]
    password_protected: bool,
    url: Option<String>,
    admin_url: Option<String>,
}

impl Publisher for Nexxara {
    fn id(&self) -> &'static str {
        "nexxara"
    }
    fn name(&self) -> &'static str {
        "Nexxara"
    }
    fn server(&self) -> &str {
        &self.server
    }

    fn begin_sign_in(&self, client_name: &str) -> Result<DeviceCode> {
        let r = self.call("POST", "/api/device/code", Some(&json!({ "clientName": client_name })), false, &Cancel::new(), &mut |_| {})?;
        let a: CodeAnswer = serde_json::from_value(self.ok(r)?)?;
        Ok(DeviceCode {
            verification_uri_complete: a
                .verification_uri_complete
                .unwrap_or_else(|| format!("{}?code={}", a.verification_uri, a.user_code)),
            user_code: a.user_code,
            verification_uri: a.verification_uri,
            expires_in: a.expires_in.unwrap_or(900),
            interval: a.interval.unwrap_or(5).max(1),
            device_code: a.device_code,
        })
    }

    fn finish_sign_in(&self, code: &DeviceCode, cancel: &Cancel) -> Result<Account> {
        let deadline = std::time::Instant::now() + Duration::from_secs(code.expires_in.max(1) as u64);
        let mut interval = Duration::from_secs(code.interval.max(1) as u64);
        if let Some(p) = self.poll {
            interval = p;
        }
        loop {
            let until = std::time::Instant::now() + interval;
            while std::time::Instant::now() < until {
                if cancel.is_cancelled() {
                    return Err(Cancelled.into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if std::time::Instant::now() > deadline {
                bail!("The code expired before it was approved: sign in again.");
            }
            let (status, v) =
                self.call("POST", "/api/device/token", Some(&json!({ "deviceCode": code.device_code })), false, cancel, &mut |_| {})?;
            if (200..300).contains(&status) {
                let t: TokenAnswer = serde_json::from_value(v)?;
                let saved = Saved {
                    token: t.access_token,
                    email: t.user.email.unwrap_or_default(),
                    name: t.user.name,
                    token_name: t.name.unwrap_or_else(super::client_name),
                };
                let stored = self.store.set(&self.secret_name(), &serde_json::to_string(&saved)?)?;
                return Ok(Account {
                    publisher: "nexxara".into(),
                    server: self.server.clone(),
                    email: saved.email,
                    name: saved.name,
                    token_name: saved.token_name,
                    stored,
                });
            }
            match v.get("error").and_then(Value::as_str).unwrap_or("") {
                "authorization_pending" => {}
                "slow_down" => interval += Duration::from_secs(5),
                "access_denied" => bail!("Sign-in was refused on Nexxara."),
                "expired_token" => bail!("The code expired before it was approved: sign in again."),
                other => bail!("Nexxara refused the sign-in ({})", if other.is_empty() { status.to_string() } else { other.to_string() }),
            }
        }
    }

    fn account(&self) -> Result<Option<Account>> {
        let Some(s) = self.saved()? else { return Ok(None) };
        let stored = self.store.kind();
        let acc = |email: String, name: Option<String>, token_name: String| Account {
            publisher: "nexxara".into(),
            server: self.server.clone(),
            email,
            name,
            token_name,
            stored,
        };
        match self.call("GET", "/api/device/me", None, true, &Cancel::new(), &mut |_| {}) {
            Ok((200..=299, v)) => Ok(Some(acc(
                v["user"]["email"].as_str().map(str::to_string).unwrap_or(s.email),
                v["user"]["name"].as_str().map(str::to_string).or(s.name),
                v["token"]["name"].as_str().map(str::to_string).unwrap_or(s.token_name),
            ))),
            Ok((401, _)) => {
                self.store.delete(&self.secret_name())?;
                Ok(None)
            }
            // Offline or Nexxara having trouble: still signed in as far as we know.
            _ => Ok(Some(acc(s.email, s.name, s.token_name))),
        }
    }

    fn sign_out(&self) -> Result<()> {
        self.store.delete(&self.secret_name())
    }

    fn destinations(&self) -> Result<Vec<Destination>> {
        let r = self.call("GET", "/api/device/destinations", None, true, &Cancel::new(), &mut |_| {})?;
        let t: Tree = serde_json::from_value(self.ok(r)?)?;
        let mut out = vec![];
        for c in t.companies {
            for e in c.events {
                for ed in e.editions {
                    out.push(Destination {
                        id: ed.id,
                        name: ed.name,
                        group: c.name.clone(),
                        subgroup: e.name.clone(),
                        date: ed.start_date,
                        url: ed.url,
                        admin_url: ed.admin_url,
                        protected: ed.password_protected,
                    });
                }
            }
        }
        Ok(out)
    }

    fn companies(&self) -> Result<Vec<Company>> {
        let r = self.call("GET", "/api/device/destinations", None, true, &Cancel::new(), &mut |_| {})?;
        let t: Tree = serde_json::from_value(self.ok(r)?)?;
        Ok(t.creatable_companies)
    }

    fn create_edition(&self, new: &NewEdition) -> Result<CreatedEdition> {
        let body = serde_json::to_value(new)?;
        let r = self.call("POST", "/api/device/editions", Some(&body), true, &Cancel::new(), &mut |_| {})?;
        let v = self.answer(r)?;
        let e = &v["edition"];
        let s = |k: &str| e[k].as_str().map(str::to_string);
        Ok(CreatedEdition {
            id: s("id").ok_or_else(|| anyhow!("Nexxara's answer had no edition id"))?,
            name: s("name").unwrap_or_else(|| new.edition_name.clone()),
            event_id: s("eventId").unwrap_or_default(),
            company_id: s("companyId"),
            created: v["created"].as_bool().unwrap_or(false),
            event_created: v["eventCreated"].as_bool().unwrap_or(false),
        })
    }

    fn edition_photos(&self, edition: &str) -> Result<Vec<RemotePhoto>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            photos: Vec<Listed>,
            next: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Listed {
            id: String,
            file_name: String,
            content_hash: Option<String>,
            file_size: Option<u64>,
            created_at: Option<String>,
        }
        let mut out = vec![];
        let mut after: Option<String> = None;
        loop {
            let path = match &after {
                Some(a) => format!("/api/device/editions/{edition}/photos?limit=1000&after={a}"),
                None => format!("/api/device/editions/{edition}/photos?limit=1000"),
            };
            let r = self.call("GET", &path, None, true, &Cancel::new(), &mut |_| {})?;
            let page: Page = serde_json::from_value(self.answer(r)?)?;
            out.extend(page.photos.into_iter().map(|p| RemotePhoto {
                id: p.id,
                file_name: p.file_name,
                content_hash: p.content_hash,
                file_size: p.file_size,
                created_at: p.created_at,
            }));
            match page.next {
                Some(n) if after.as_ref() != Some(&n) => after = Some(n),
                _ => return Ok(out),
            }
        }
    }

    fn set_edition_watermark(&self, edition: &str, mark: &EditionWatermark) -> Result<WatermarkSet> {
        let path = format!("/api/device/editions/{edition}/watermark");
        let query = [
            ("position", mark.position.clone()),
            ("opacity", format!("{}", (mark.opacity.clamp(0.0, 1.0) * 1000.0).round() / 1000.0)),
            ("fileName", mark.file_name.clone()),
        ];
        let v = self.answer(self.put_bytes(&path, &query, &mark.mime, &mark.bytes)?)?;
        let w = &v["edition"]["watermark"];
        let s = |k: &str| w[k].as_str().map(str::to_string).unwrap_or_default();
        Ok(WatermarkSet {
            edition: edition.to_string(),
            key: s("key"),
            file_name: s("fileName"),
            content_type: s("contentType"),
            position: s("position"),
            opacity: w["opacity"].as_f64().unwrap_or(mark.opacity as f64) as f32,
        })
    }

    fn send(
        &self,
        dest: &Destination,
        batch: &[Prepared],
        share: &Share,
        on_bytes: &mut dyn FnMut(&str, u64, u64),
        cancel: &Cancel,
    ) -> Result<Vec<Outcome>> {
        let files: Vec<Value> = batch
            .iter()
            .map(|p| {
                let mut f = json!({ "fileName": p.file_name, "fileType": p.mime, "fileSize": p.size, "contentHash": p.content_hash });
                if let Some(id) = &p.replaces {
                    f["replacesPhotoId"] = json!(id);
                }
                f
            })
            .collect();
        let r = self.call(
            "POST",
            "/api/photos/presigned-url",
            Some(&json!({ "editionId": dest.id, "files": files })),
            true,
            cancel,
            &mut |_| {},
        )?;
        let v = self.ok(r)?;
        let slots = v["files"].as_array().cloned().unwrap_or_default();
        if slots.len() != batch.len() {
            bail!("Nexxara answered for {} photos of {}", slots.len(), batch.len());
        }
        let mut out: Vec<Option<Outcome>> = vec![None; batch.len()];
        let mut to_confirm: Vec<(usize, String)> = vec![];
        for (i, (pr, slot)) in batch.iter().zip(&slots).enumerate() {
            if let Some(id) = slot["existing"]["photoId"].as_str() {
                out[i] = Some(Outcome::Done { remote_id: Some(id.to_string()), duplicate: true, replaced: false });
                continue;
            }
            let (Some(url), Some(key)) = (slot["uploadUrl"].as_str(), slot["key"].as_str()) else {
                out[i] = Some(Outcome::Failed(message(slot).unwrap_or_else(|| "Nexxara gave no upload address".into())));
                continue;
            };
            match self.put(url, pr, on_bytes, cancel) {
                Ok(()) => to_confirm.push((i, key.to_string())),
                Err(e) if e.is::<Cancelled>() => return Err(e),
                Err(e) => out[i] = Some(Outcome::Failed(format!("{e:#}"))),
            }
        }
        if !to_confirm.is_empty() {
            if cancel.is_cancelled() {
                return Err(Cancelled.into());
            }
            let files: Vec<Value> = to_confirm
                .iter()
                .map(|(i, key)| {
                    let p = &batch[*i];
                    let mut f = json!({
                        "fileName": p.file_name, "fileSize": p.size, "fileType": p.mime, "key": key,
                        "contentHash": p.content_hash, "metadata": p.metadata,
                    });
                    if let Some(t) = &p.title {
                        f["title"] = json!(t);
                    }
                    if let Some(d) = &p.description {
                        f["description"] = json!(d);
                    }
                    if let Some(id) = &p.replaces {
                        f["replacesPhotoId"] = json!(id);
                    }
                    f
                })
                .collect();
            let body = json!({ "editionId": dest.id, "useAI": share.ai, "files": files });
            let r = self.call("POST", "/api/photos/confirm-upload", Some(&body), true, cancel, &mut |_| {})?;
            let v = self.ok(r)?;
            let results = v["results"].as_array().cloned().unwrap_or_default();
            for (n, (i, _)) in to_confirm.iter().enumerate() {
                let r = results.get(n);
                out[*i] = Some(match r {
                    Some(r) if r["status"] == "success" => Outcome::Done {
                        remote_id: r["photoId"].as_str().map(str::to_string),
                        duplicate: r["duplicate"].as_bool().unwrap_or(false) || r["unchanged"].as_bool().unwrap_or(false),
                        replaced: r["replaced"].as_bool().unwrap_or(false),
                    },
                    Some(r) => Outcome::Failed(message(r).unwrap_or_else(|| "Nexxara couldn't add it".into())),
                    None => Outcome::Failed("Nexxara didn't confirm it".into()),
                });
            }
        }
        Ok(out.into_iter().map(|o| o.unwrap_or_else(|| Outcome::Failed("not sent".into()))).collect())
    }
}
