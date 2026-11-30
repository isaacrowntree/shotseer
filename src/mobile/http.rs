//! A small HTTP/1.1 reader and writer over any stream (the TLS session in the server, a byte
//! buffer in tests): request line and headers (at most [`MAX_HEAD`]), a `Content-Length` body (no
//! chunked uploads: nothing the phone sends needs one), keep-alive, and answers with a known
//! length, ranges for clips, and the same security headers on every one.

use std::collections::HashMap;
use std::io::{BufRead, Read, Write};

/// Request line and headers, at most.
pub const MAX_HEAD: usize = 16 << 10;
/// A request body, at most (the API takes small JSON only).
pub const MAX_BODY: u64 = 16 << 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// The path without its query, percent-decoded.
    pub path: String,
    pub query: HashMap<String, String>,
    /// Header names in lower case.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// The client wants the connection kept open after this one.
    pub keep_alive: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
    pub fn q(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }
    /// The bearer token, if sent.
    pub fn bearer(&self) -> Option<&str> {
        let v = self.header("authorization")?;
        let (scheme, t) = v.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then_some(t.trim())
    }
}

/// Why a request couldn't be read: the status to answer with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bad(pub u16, pub &'static str);

/// Read one request. `Ok(None)`: the client closed the connection between requests.
pub fn read_request(r: &mut impl BufRead) -> Result<Option<Request>, Bad> {
    let mut lines: Vec<String> = vec![];
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        let n = r.by_ref().take(MAX_HEAD as u64).read_until(b'\n', &mut line).map_err(|_| Bad(400, "connection closed"))?;
        if n == 0 {
            return if lines.is_empty() { Ok(None) } else { Err(Bad(400, "connection closed mid-request")) };
        }
        total += n;
        if !line.ends_with(b"\n") || total > MAX_HEAD {
            return Err(Bad(431, "request headers too long"));
        }
        let line = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if line.is_empty() {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        lines.push(line);
    }
    let mut first = lines[0].split(' ');
    let (Some(method), Some(target), Some(version)) = (first.next(), first.next(), first.next()) else {
        return Err(Bad(400, "bad request line"));
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") || !target.starts_with('/') {
        return Err(Bad(400, "bad request line"));
    }
    let mut headers = HashMap::new();
    for l in &lines[1..] {
        let (k, v) = l.split_once(':').ok_or(Bad(400, "bad header"))?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    if headers.contains_key("transfer-encoding") {
        return Err(Bad(411, "send a Content-Length"));
    }
    let len: u64 = match headers.get("content-length") {
        Some(v) => v.parse().map_err(|_| Bad(400, "bad Content-Length"))?,
        None => 0,
    };
    if len > MAX_BODY {
        return Err(Bad(413, "request too large"));
    }
    let mut body = vec![0; len as usize];
    r.read_exact(&mut body).map_err(|_| Bad(400, "connection closed mid-body"))?;
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    let path = percent_decode(raw_path);
    let query = raw_query
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect();
    let conn = headers.get("connection").map(|c| c.to_ascii_lowercase()).unwrap_or_default();
    let keep_alive = if version == "HTTP/1.0" { conn == "keep-alive" } else { conn != "close" };
    Ok(Some(Request { method: method.to_string(), path, query, headers, body, keep_alive }))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What an answer's body is.
pub enum Body {
    Bytes(Vec<u8>),
    /// A shared buffer (a cached picture).
    Shared(std::sync::Arc<Vec<u8>>),
    /// A file, whole or a byte range of it.
    File {
        file: std::fs::File,
        start: u64,
        len: u64,
    },
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: Vec<u8>) -> Response {
        Response { status, headers: vec![("Content-Type", content_type.into())], body: Body::Bytes(body) }
    }
    pub fn json<T: serde::Serialize>(v: &T) -> Response {
        Response::new(200, "application/json", serde_json::to_vec(v).unwrap_or_default()).no_store()
    }
    pub fn error(status: u16, msg: &str) -> Response {
        Response::new(status, "application/json", serde_json::to_vec(&serde_json::json!({ "error": msg })).unwrap_or_default()).no_store()
    }
    pub fn header(mut self, k: &'static str, v: impl Into<String>) -> Response {
        self.headers.push((k, v.into()));
        self
    }
    pub fn no_store(self) -> Response {
        self.header("Cache-Control", "no-store")
    }
    fn len(&self) -> u64 {
        match &self.body {
            Body::Bytes(b) => b.len() as u64,
            Body::Shared(b) => b.len() as u64,
            Body::File { len, .. } => *len,
        }
    }
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        206 => "Partial Content",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        410 => "Gone",
        411 => "Length Required",
        413 => "Payload Too Large",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

/// Headers every answer carries: HTTPS only from now on, no sniffing, no referrer, never framed,
/// no powerful features the library never uses (camera, microphone, location, payments, USB…;
/// sharing stays), its own browsing context group (no other site's window keeps a handle on it),
/// and no CORS headers at all (so no other site's page can read an answer).
pub const SECURITY: [(&str, &str); 7] = [
    ("Strict-Transport-Security", "max-age=31536000"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Frame-Options", "DENY"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("Permissions-Policy", "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=(), hid=()"),
];

/// Write `r` (without its body for HEAD).
pub fn write_response(w: &mut impl Write, r: Response, head_only: bool, keep_alive: bool) -> std::io::Result<()> {
    let mut h = format!("HTTP/1.1 {} {}\r\nContent-Length: {}\r\n", r.status, reason(r.status), r.len());
    for (k, v) in SECURITY {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    for (k, v) in &r.headers {
        // A header value never carries a line break (it would start a header of its own).
        let v: String = v.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str(if keep_alive { "Connection: keep-alive\r\n\r\n" } else { "Connection: close\r\n\r\n" });
    w.write_all(h.as_bytes())?;
    if !head_only {
        match r.body {
            Body::Bytes(b) => w.write_all(&b)?,
            Body::Shared(b) => w.write_all(&b)?,
            Body::File { mut file, start, len } => {
                use std::io::Seek;
                file.seek(std::io::SeekFrom::Start(start))?;
                // Large reads and writes: a clip or a full-size original through the tunnel goes
                // out in 256 KiB steps, not io::copy's 8 KiB.
                let mut src = file.take(len);
                let mut buf = vec![0u8; 256 << 10];
                loop {
                    let n = src.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    w.write_all(&buf[..n])?;
                }
            }
        }
    }
    w.flush()
}

/// A `Range: bytes=a-b` header against a file of `size` bytes: `(start, len)`, `Err` when it can't be
/// satisfied, `Ok(None)` without one (or with several ranges: the whole file is sent).
pub(crate) fn range(header: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Ok(None) };
    if spec.contains(',') {
        return Ok(None);
    }
    let (a, b) = spec.split_once('-').ok_or(())?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().map_err(|_| ())?;
            if n == 0 {
                return Err(());
            }
            (size.saturating_sub(n), size.saturating_sub(1))
        }
        (s, "") => (s.parse().map_err(|_| ())?, size.saturating_sub(1)),
        (s, e) => (s.parse().map_err(|_| ())?, e.parse::<u64>().map_err(|_| ())?.min(size.saturating_sub(1))),
    };
    if size == 0 || start >= size || end < start {
        return Err(());
    }
    Ok(Some((start, end - start + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Result<Option<Request>, Bad> {
        read_request(&mut std::io::BufReader::new(s.as_bytes()))
    }

    #[test]
    fn reads_a_request() {
        let r = read("GET /api/day?id=p.MjAyNg%3D%3D&x=1 HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer abc\r\n\r\n").unwrap().unwrap();
        assert_eq!(r.path, "/api/day");
        assert_eq!(r.q("id"), Some("p.MjAyNg=="));
        assert_eq!(r.bearer(), Some("abc"));
        assert!(r.keep_alive);
        let r = read("POST /api/pair HTTP/1.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap().unwrap();
        assert_eq!(r.body, b"{}");
        assert!(!r.keep_alive);
        assert_eq!(read("").unwrap(), None);
    }

    #[test]
    fn refuses_bad_requests() {
        assert_eq!(read("GET http://x/ HTTP/1.1\r\n\r\n").unwrap_err().0, 400);
        assert_eq!(read("GET / HTTP/2\r\n\r\n").unwrap_err().0, 400);
        assert_eq!(read("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap_err().0, 411);
        assert_eq!(read("POST / HTTP/1.1\r\nContent-Length: 999999\r\n\r\n").unwrap_err().0, 413);
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD));
        assert_eq!(read(&long).unwrap_err().0, 431);
    }

    #[test]
    fn ranges() {
        assert_eq!(range(None, 100), Ok(None));
        assert_eq!(range(Some("bytes=0-9"), 100), Ok(Some((0, 10))));
        assert_eq!(range(Some("bytes=90-"), 100), Ok(Some((90, 10))));
        assert_eq!(range(Some("bytes=-5"), 100), Ok(Some((95, 5))));
        assert_eq!(range(Some("bytes=0-999"), 100), Ok(Some((0, 100))));
        assert_eq!(range(Some("bytes=100-"), 100), Err(()));
        assert_eq!(range(Some("bytes=0-1,5-6"), 100), Ok(None));
    }

    #[test]
    fn answers_carry_security_headers_and_no_cors() {
        let mut out = vec![];
        write_response(&mut out, Response::error(401, "pair first").header("X-Evil", "a\r\nSet-Cookie: x"), false, true).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("HTTP/1.1 401 Unauthorized\r\n"));
        assert!(s.contains("Strict-Transport-Security"));
        assert!(s.contains("Cross-Origin-Opener-Policy: same-origin\r\n"));
        assert!(s.contains("Permissions-Policy: camera=()"));
        assert!(!s.contains("web-share"), "sharing is the app's job: never switched off");
        assert!(!s.to_ascii_lowercase().contains("access-control-allow"));
        assert!(!s.contains("\r\nSet-Cookie"));
    }
}
