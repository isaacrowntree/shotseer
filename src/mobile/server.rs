//! The HTTPS server: rustls (ring) with the certificate swapped in place when it's renewed, one
//! listener per LAN address (never every address: a VPN or a guest network this computer is also
//! on isn't served), a thread per connection with keep-alive, at most [`MAX_CONNECTIONS`] at once.
//! Connections from public addresses are dropped before TLS starts (the server is for this
//! network; port forwarding it to the internet doesn't work).
//!
//! Tunnel mode (ADR 0025 addendum) adds [`serve_plain`]: the same API over plain HTTP on a
//! loopback-only listener, for cloudflared alone. Cloudflare's edge holds the certificate and does
//! TLS with the phone; cloudflared carries it to the edge over its own encrypted connection; the
//! last hop never leaves this computer. So tunnel mode needs no certificate of ours, and doesn't
//! wait on Let's Encrypt.

use super::api::Api;
use super::http::{Response, read_request, write_response};
use anyhow::{Context, Result};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::io::BufReader;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Connections served at once (a phone opens about six); more are refused until one closes.
pub const MAX_CONNECTIONS: usize = 32;
/// A connection idle this long (between requests, or a stalled one) is closed.
pub const IDLE: Duration = Duration::from_secs(30);

/// The certificate in use, swapped when renewed (connections already open keep theirs).
#[derive(Debug, Default)]
pub struct Certs(RwLock<Option<Arc<CertifiedKey>>>);

impl Certs {
    pub fn set(&self, c: Arc<CertifiedKey>) {
        *self.0.write().unwrap_or_else(|p| p.into_inner()) = Some(c);
    }
    pub fn is_set(&self) -> bool {
        self.0.read().unwrap_or_else(|p| p.into_inner()).is_some()
    }
}

impl ResolvesServerCert for Certs {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.0.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// A PEM chain and key as rustls takes them.
pub fn certified(pem: &super::acme::CertPem) -> Result<Arc<CertifiedKey>> {
    let chain: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(pem.chain.as_bytes()).collect::<std::result::Result<_, _>>().context("reading the certificate")?;
    anyhow::ensure!(!chain.is_empty(), "the certificate file is empty");
    let key = PrivateKeyDer::from_pem_slice(pem.key.as_bytes()).context("reading the certificate's key")?;
    let signer = rustls::crypto::ring::sign::any_supported_type(&key).context("the certificate's key isn't one rustls signs with")?;
    Ok(Arc::new(CertifiedKey::new(chain, signer)))
}

/// TLS 1.2 and 1.3 (ring's suites), HTTP/1.1, the certificate from `certs`.
pub fn tls_config(certs: Arc<Certs>) -> Result<Arc<rustls::ServerConfig>> {
    let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(certs);
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(c))
}

/// May `ip` talk to the server? Addresses of this network only: private, link-local, unique-local
/// IPv6 and loopback; never a public address.
pub fn local_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return local_peer(IpAddr::V4(v4));
            }
            v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// One listener's switch.
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);
impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Bind `addr` (reports a taken port at once).
pub fn bind(addr: SocketAddr) -> Result<TcpListener> {
    crate::tether::bind(addr)
}

/// Serve on `listener` until `stop`; returns once it has (its port is then free).
pub fn serve(listener: TcpListener, tls: Arc<rustls::ServerConfig>, api: Arc<Api>, stop: Stop) -> Result<()> {
    accept_loop(listener, Some(tls), api, stop, local_peer)
}

/// Serve plain HTTP on a loopback `listener` until `stop`: only for cloudflared, whose tunnel's
/// ingress is this port. Anyone else connecting is dropped (only loopback peers are answered).
pub fn serve_plain(listener: TcpListener, api: Arc<Api>, stop: Stop) -> Result<()> {
    anyhow::ensure!(listener.local_addr()?.ip().is_loopback(), "the tunnel's listener must be on loopback");
    accept_loop(listener, None, api, stop, |ip| ip.is_loopback() || ip.to_canonical().is_loopback())
}

fn accept_loop(
    listener: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    api: Arc<Api>,
    stop: Stop,
    allowed: fn(IpAddr) -> bool,
) -> Result<()> {
    listener.set_nonblocking(true)?;
    let active = Arc::new(AtomicUsize::new(0));
    struct Slot(Arc<AtomicUsize>);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    while !stop.stopped() {
        match listener.accept() {
            Ok((stream, peer)) => {
                if !allowed(peer.ip()) || active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue; // dropped: closed without a word
                }
                if stream.set_nonblocking(false).is_err()
                    || stream.set_read_timeout(Some(IDLE)).is_err()
                    || stream.set_write_timeout(Some(IDLE)).is_err()
                {
                    continue;
                }
                let _ = stream.set_nodelay(true);
                active.fetch_add(1, Ordering::SeqCst);
                let (slot, tls, api, stop) = (Slot(active.clone()), tls.clone(), api.clone(), stop.clone());
                let _ = std::thread::Builder::new().name("phone-lib-conn".into()).spawn(move || {
                    let _slot = slot;
                    // A panic while answering costs this connection, never the server.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match tls {
                        Some(tls) => tls_connection(stream, peer.ip(), tls, &api, &stop),
                        None => {
                            let mut r = BufReader::new(stream);
                            exchange(&mut r, peer.ip(), &api, &stop);
                        }
                    }));
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                tracing::warn!("siftshot: phone library: accept: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Ok(())
}

fn tls_connection(tcp: TcpStream, peer: IpAddr, tls: Arc<rustls::ServerConfig>, api: &Api, stop: &Stop) {
    let Ok(conn) = rustls::ServerConnection::new(tls) else { return };
    let mut r = BufReader::new(rustls::StreamOwned::new(conn, tcp));
    exchange(&mut r, peer, api, stop);
    let s = r.get_mut();
    s.conn.send_close_notify();
    let _ = s.conn.complete_io(&mut s.sock);
}

/// Requests and answers on one connection until either side is done.
fn exchange<S: std::io::Read + std::io::Write>(r: &mut BufReader<S>, peer: IpAddr, api: &Api, stop: &Stop) {
    loop {
        let (resp, head_only, keep) = match read_request(r) {
            Ok(None) => return,
            Err(bad) => (Response::error(bad.0, bad.1), false, false),
            Ok(Some(req)) => {
                let head = req.method == "HEAD";
                (api.handle(&req, peer), head, req.keep_alive && !stop.stopped())
            }
        };
        if write_response(r.get_mut(), resp, head_only, keep).is_err() || !keep {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_networks_addresses() {
        for ok in ["192.168.1.9", "10.0.0.2", "172.16.4.4", "169.254.3.3", "127.0.0.1", "fd12::1", "fe80::1", "::1", "::ffff:192.168.1.9"] {
            assert!(local_peer(ok.parse().unwrap()), "{ok}");
        }
        for bad in ["8.8.8.8", "100.64.1.1", "2606:4700::1111", "::ffff:1.1.1.1", "172.32.0.1"] {
            assert!(!local_peer(bad.parse().unwrap()), "{bad}");
        }
    }
}
