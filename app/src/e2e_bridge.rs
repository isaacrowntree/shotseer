//! The UI test's bridge into the app on macOS (feature `e2e`; never in a release build: `cargo xtask
//! package` refuses a binary that contains it, ADR 0012).
//!
//! WKWebView has no WebDriver, so the macOS route of `cargo xtask e2e` asks the app itself: a tiny HTTP
//! server on 127.0.0.1 (random port, written to the file `SIFTSHOT_E2E_BRIDGE` names) that
//! - `POST /eval`: runs the body as an async function in the page and returns `{"ok": value}` or
//!   `{"err": message}` (collected from the page with `eval_with_callback`);
//! - `GET /screenshot`: a PNG of the web view (WKWebView `takeSnapshot`, no screen-recording permission);
//! - `GET /window`: the pid, window number and the web view's rectangle in global screen points, so the
//!   test can post real CGEvent clicks and keys to it;
//! - `POST /focus`: brings the window to the front (key events go to the key window);
//! - `POST /mouse`: `{"type": "down"|"up"|"move"|"drag", "x", "y", "clicks", "flags"}` (page points): a real
//!   AppKit mouse event handed to `NSApp.sendEvent`, the path a click takes after the window server, so WebKit
//!   handles it as a person's (trusted, and focusing or not as WebKit does). Mouse CGEvents posted to a
//!   process are dropped by AppKit, and posting them system-wide would move the owner's real pointer.
//!
//! Keys don't go through here: the test posts trusted CGEvent key events to the process.
//! Starts only under `SIFTSHOT_TEST_INSTANCE` with a `SIFTSHOT_E2E_TOKEN` of at least 32 characters;
//! every request must carry the token (`x-siftshot-token`) and a 127.0.0.1 Host.

use crate::prelude::*;
use std::sync::mpsc;

/// Marker the packaging guard looks for: a release binary must not contain it.
pub(crate) const MARKER: &str = "siftshot-e2e-bridge/1";

pub(crate) fn start(app: &AppHandle) {
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none() {
        return;
    }
    let (Ok(token), Some(port_file)) = (std::env::var("SIFTSHOT_E2E_TOKEN"), std::env::var_os("SIFTSHOT_E2E_BRIDGE")) else { return };
    if token.len() < 32 {
        eprintln!("{MARKER}: SIFTSHOT_E2E_TOKEN too short; bridge off");
        return;
    }
    let server = match tiny_http::Server::http("127.0.0.1:0") {
        Ok(s) => Arc::new(s),
        Err(e) => return eprintln!("{MARKER}: {e}"),
    };
    let Some(port) = server.server_addr().to_ip().map(|a| a.port()) else { return };
    let tmp = PathBuf::from(&port_file).with_extension("tmp");
    if std::fs::write(&tmp, port.to_string()).and_then(|_| std::fs::rename(&tmp, &port_file)).is_err() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let next = std::sync::atomic::AtomicU64::new(1);
        for req in server.incoming_requests() {
            let id = next.fetch_add(1, Ordering::Relaxed);
            let (app, token) = (app.clone(), token.clone());
            std::thread::spawn(move || handle(req, &app, &token, port, id));
        }
    });
}

fn reply(req: tiny_http::Request, code: u16, ctype: &str, body: Vec<u8>) {
    let mut resp = tiny_http::Response::from_data(body).with_status_code(code);
    if let Ok(h) = tiny_http::Header::from_bytes(&b"Content-Type"[..], ctype.as_bytes()) {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

fn handle(mut req: tiny_http::Request, app: &AppHandle, token: &str, port: u16, id: u64) {
    let header = |name: &str| {
        req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
    };
    let (host, sent_token) = (header("Host"), header("x-siftshot-token"));
    // Only 127.0.0.1 (a page elsewhere can't rebind a name to it) and only with the token.
    if host.as_deref() != Some(&format!("127.0.0.1:{port}")) {
        return reply(req, 403, "text/plain", b"host".to_vec());
    }
    let url = req.url().to_string();
    let mut body = String::new();
    let _ = std::io::Read::read_to_string(req.as_reader(), &mut body);
    if sent_token.as_deref() != Some(token) {
        return reply(req, 403, "text/plain", b"token".to_vec());
    }
    let Some(w) = app.get_webview_window("main") else { return reply(req, 503, "text/plain", b"no window".to_vec()) };
    match (req.method(), url.as_str()) {
        (tiny_http::Method::Post, "/eval") => match eval(&w, &body, id) {
            Ok(r) => reply(req, 200, "application/json", r.into_bytes()),
            Err(e) => reply(req, 500, "application/json", serde_json::json!({ "err": e }).to_string().into_bytes()),
        },
        (tiny_http::Method::Get, "/screenshot") => match platform_bridge::snapshot(&w) {
            Ok(png) => reply(req, 200, "image/png", png),
            Err(e) => reply(req, 500, "text/plain", e.into_bytes()),
        },
        (tiny_http::Method::Get, "/window") => match platform_bridge::window_info(&w) {
            Ok(v) => reply(req, 200, "application/json", v.to_string().into_bytes()),
            Err(e) => reply(req, 500, "text/plain", e.into_bytes()),
        },
        (tiny_http::Method::Post, "/mouse") => {
            match serde_json::from_str::<serde_json::Value>(&body).map_err(|e| e.to_string()).and_then(|m| platform_bridge::mouse(&w, &m)) {
                Ok(()) => reply(req, 204, "text/plain", vec![]),
                Err(e) => reply(req, 500, "text/plain", e.into_bytes()),
            }
        }
        (tiny_http::Method::Post, "/focus") => {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
            reply(req, 204, "text/plain", vec![]);
        }
        _ => reply(req, 404, "text/plain", MARKER.as_bytes().to_vec()),
    }
}

/// Run `body` as an async function in the page; its answer (`{"ok": …}` or `{"err": …}`, as JSON text)
/// is parked in `window.__e2e[id]` and collected with `eval_with_callback` (which can't await by itself).
fn eval(w: &tauri::WebviewWindow, body: &str, id: u64) -> Result<String, String> {
    let js = format!(
        "window.__e2e = window.__e2e || {{}}; (async () => {{ let r; try {{ r = {{ ok: await (async () => {{ {body}\n }})() }}; }} catch (e) {{ r = {{ err: String((e && e.stack) || e) }}; }}
         let s; try {{ s = JSON.stringify(r); }} catch (e) {{ s = JSON.stringify({{ err: 'unserialisable result: ' + e }}); }}
         window.__e2e[{id}] = s; }})(); null"
    );
    w.eval(js).map_err(|e| e.to_string())?;
    let collect = format!(
        "(() => {{ const r = window.__e2e && window.__e2e[{id}]; if (r === undefined) return null; delete window.__e2e[{id}]; return r; }})()"
    );
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        let (tx, rx) = mpsc::channel();
        w.eval_with_callback(collect.clone(), move |v| {
            let _ = tx.send(v);
        })
        .map_err(|e| e.to_string())?;
        // The callback gets the value as JSON: a string (our answer) or null (not ready yet).
        if let Ok(Some(answer)) =
            rx.recv_timeout(Duration::from_secs(10)).map(|v| serde_json::from_str::<Option<String>>(&v).ok().flatten())
        {
            return Ok(answer);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err("no answer from the page in 60 s".into())
}

#[cfg(target_os = "macos")]
mod platform_bridge {
    use super::*;
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect};

    /// Run `f` with the WKWebView on the main thread and wait for what it sends back.
    fn on_webview<T: Send + 'static>(
        w: &tauri::WebviewWindow,
        f: impl FnOnce(*mut AnyObject, mpsc::Sender<Result<T, String>>) + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        w.with_webview(move |pw| f(pw.inner() as *mut AnyObject, tx)).map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(20)).map_err(|_| "the web view didn't answer".to_string())?
    }

    /// The web view as PNG bytes, at the screen's backing scale.
    pub(super) fn snapshot(w: &tauri::WebviewWindow) -> Result<Vec<u8>, String> {
        on_webview(w, |wv, tx| {
            let block = RcBlock::new(move |img: *mut AnyObject, _err: *mut AnyObject| {
                if img.is_null() {
                    let _ = tx.send(Err("takeSnapshot returned no image".into()));
                    return;
                }
                // SAFETY: plain AppKit calls on objects AppKit just handed us, on the main thread.
                let png = unsafe {
                    let tiff: *mut AnyObject = msg_send![img, TIFFRepresentation];
                    let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
                    let props: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
                    // NSBitmapImageFileTypePNG = 4
                    let data: *mut AnyObject = msg_send![rep, representationUsingType: 4usize, properties: props];
                    if data.is_null() {
                        None
                    } else {
                        let len: usize = msg_send![data, length];
                        let bytes: *const u8 = msg_send![data, bytes];
                        Some(std::slice::from_raw_parts(bytes, len).to_vec())
                    }
                };
                let _ = tx.send(png.ok_or_else(|| "couldn't encode the snapshot".into()));
            });
            // SAFETY: `wv` is the live WKWebView (with_webview runs on the main thread); a nil
            // configuration snapshots the visible bounds.
            unsafe {
                let _: () = msg_send![wv, takeSnapshotWithConfiguration: std::ptr::null_mut::<AnyObject>(), completionHandler: &*block];
            }
        })
    }

    /// A mouse event at page point (x, y), through `NSApp.sendEvent` like one from the window server.
    pub(super) fn mouse(w: &tauri::WebviewWindow, m: &serde_json::Value) -> Result<(), String> {
        let ty: usize = match m["type"].as_str() {
            Some("down") => 1, // NSEventTypeLeftMouseDown
            Some("up") => 2,
            Some("move") => 5,
            Some("drag") => 6, // NSEventTypeLeftMouseDragged
            other => return Err(format!("mouse type {other:?}")),
        };
        let (x, y) = (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0));
        let clicks = m["clicks"].as_i64().unwrap_or(1) as isize;
        let flags = m["flags"].as_u64().unwrap_or(0) as usize; // NSEventModifierFlags = CGEventFlags bits
        on_webview(w, move |wv, tx| {
            // SAFETY: AppKit calls on the live web view and its window, on the main thread.
            unsafe {
                let win: *mut AnyObject = msg_send![wv, window];
                let flipped: bool = msg_send![wv, isFlipped];
                let bounds: NSRect = msg_send![wv, bounds];
                let p = NSPoint::new(x, if flipped { y } else { bounds.size.height - y });
                let in_win: NSPoint = msg_send![wv, convertPoint: p, toView: std::ptr::null_mut::<AnyObject>()];
                let number: isize = msg_send![win, windowNumber];
                let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
                let now: f64 = msg_send![info, systemUptime];
                let ev: *mut AnyObject = msg_send![class!(NSEvent), mouseEventWithType: ty, location: in_win, modifierFlags: flags,
                    timestamp: now, windowNumber: number, context: std::ptr::null_mut::<AnyObject>(), eventNumber: 0isize,
                    clickCount: clicks, pressure: if ty == 2 || ty == 5 { 0.0f32 } else { 1.0f32 }];
                if ev.is_null() {
                    let _ = tx.send(Err("NSEvent refused the mouse event".into()));
                    return;
                }
                let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                let _: () = msg_send![app, sendEvent: ev];
            }
            let _ = tx.send(Ok(()));
        })
    }

    /// Where the web view is, in global display coordinates (points, top-left origin: what CGEvent uses).
    pub(super) fn window_info(w: &tauri::WebviewWindow) -> Result<serde_json::Value, String> {
        on_webview(w, |wv, tx| {
            // SAFETY: AppKit geometry getters on the live web view and its window, on the main thread.
            let v = unsafe {
                let win: *mut AnyObject = msg_send![wv, window];
                let bounds: NSRect = msg_send![wv, bounds];
                let in_win: NSRect = msg_send![wv, convertRect: bounds, toView: std::ptr::null_mut::<AnyObject>()];
                let on_screen: NSRect = msg_send![win, convertRectToScreen: in_win];
                let number: isize = msg_send![win, windowNumber];
                let scale: f64 = msg_send![win, backingScaleFactor];
                let key: bool = msg_send![win, isKeyWindow];
                let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
                let primary: *mut AnyObject = msg_send![screens, objectAtIndex: 0usize];
                let frame: NSRect = msg_send![primary, frame];
                // Cocoa's screen space has its origin bottom-left of the primary display; CG's top-left.
                let top = frame.size.height - (on_screen.origin.y + on_screen.size.height);
                serde_json::json!({
                    "pid": std::process::id(),
                    "window": number,
                    "key": key,
                    "x": on_screen.origin.x, "y": top, "w": on_screen.size.width, "h": on_screen.size.height,
                    "scale": scale,
                })
            };
            let _ = tx.send(Ok(v));
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod platform_bridge {
    /// Windows and Linux are driven through tauri-driver (WebDriver); the bridge only evaluates there.
    pub(super) fn snapshot(_: &tauri::WebviewWindow) -> Result<Vec<u8>, String> {
        Err("screenshots go through WebDriver on this platform".into())
    }
    pub(super) fn window_info(_: &tauri::WebviewWindow) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({ "pid": std::process::id() }))
    }
    pub(super) fn mouse(_: &tauri::WebviewWindow, _: &serde_json::Value) -> Result<(), String> {
        Err("mouse input goes through WebDriver on this platform".into())
    }
}
