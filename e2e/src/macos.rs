//! macOS: WKWebView has no WebDriver, so queries go through the app's test bridge (feature `e2e`,
//! `app/src/e2e_bridge.rs`) and input is real: CGEvent key events posted to the app's process, which AppKit
//! routes like a person's (menu key equivalents such as ⌘Z and ⌘, first, then the key window's first
//! responder), and AppKit mouse events handed to `NSApp.sendEvent` (clicks focus, or don't, as WebKit
//! decides). ADR 0012.
//!
//! Posting events needs the Accessibility permission for the app the test runs from (Terminal, iTerm,
//! VS Code…): [`check_accessibility`] says which one when it's missing.

use crate::keys::Key;
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> core_foundation::base::CFTypeRef;
    fn AXUIElementSetAttributeValue(
        element: core_foundation::base::CFTypeRef,
        attribute: core_foundation::string::CFStringRef,
        value: core_foundation::base::CFTypeRef,
    ) -> i32;
}

/// Make `pid` the active app through Accessibility (the permission this test already needs). macOS
/// doesn't let an app that isn't frontmost activate itself, so the app's own `set_focus` isn't enough
/// when the test was started from the background.
fn make_frontmost(pid: i32) {
    use core_foundation::base::TCFType;
    let attr = core_foundation::string::CFString::from_static_string("AXFrontmost");
    let yes = core_foundation::boolean::CFBoolean::true_value();
    // SAFETY: plain AX calls; the element we create is released here.
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if !app.is_null() {
            AXUIElementSetAttributeValue(app, attr.as_concrete_TypeRef(), yes.as_CFTypeRef());
            core_foundation::base::CFRelease(app);
        }
    }
}

/// Fail early, with the exact switch to flip, when this process may not post input events.
pub fn check_accessibility() {
    // SAFETY: a plain query with no arguments.
    if unsafe { AXIsProcessTrusted() } {
        return;
    }
    panic!(
        "The macOS UI test posts real clicks and keys, which needs Accessibility access: allow \"{}\" in System Settings › Privacy & Security › Accessibility, then run it again.",
        responsible_app()
    );
}

/// The app bundle this test runs under (the one macOS asks the permission of): the first ancestor
/// process whose executable lives in a `.app`.
fn responsible_app() -> String {
    let mut pid = std::process::id().to_string();
    for _ in 0..32 {
        let Ok(o) = std::process::Command::new("/bin/ps").args(["-o", "ppid=", "-o", "comm=", "-p", &pid]).output() else { break };
        let line = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let Some((ppid, comm)) = line.split_once(' ') else { break };
        if let Some(i) = comm.find(".app/") {
            let bundle = &comm[..i];
            return bundle.rsplit('/').next().unwrap_or(bundle).to_string();
        }
        if ppid.trim() == "0" || ppid.trim() == "1" {
            break;
        }
        pid = ppid.trim().to_string();
    }
    "the terminal app you run cargo from".into()
}

/// How input reaches the app. `App` (default): keys are CGEvents posted to Siftshot's process only (nothing
/// typed can land in another app if focus moves during the run) and clicks are AppKit events sent through the
/// app (see [`Mac::mouse`]). `Hid` (`SIFTSHOT_E2E_MAC_INPUT=hid`): both posted system-wide, as from the
/// keyboard and trackpad; it moves the real pointer, so only on an idle Mac.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Route {
    App,
    Hid,
}

pub struct Mac {
    agent: ureq::Agent,
    base: String,
    token: String,
    pid: i32,
    route: Route,
    /// The test's app bundle: `open -a` on it activates the running copy.
    bundle: String,
}

#[derive(Debug, Clone, Copy)]
struct Win {
    key: bool,
    x: f64,
    y: f64,
}

impl Mac {
    /// Wait for the app (started by `open`) to write its bridge port.
    pub async fn connect(port_file: &Path, token: String, bundle: &str, log: &Path) -> Mac {
        let start = Instant::now();
        let port = loop {
            if let Some(p) = std::fs::read_to_string(port_file).ok().and_then(|s| s.trim().parse::<u16>().ok()) {
                break p;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "Siftshot's test bridge didn't start within 60 s (built with `--features e2e`? `cargo xtask e2e` does that). Its log:\n{}",
                std::fs::read_to_string(log).unwrap_or_default()
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        let agent: ureq::Agent =
            ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(90))).build().into();
        let route = if std::env::var("SIFTSHOT_E2E_MAC_INPUT").as_deref() == Ok("hid") { Route::Hid } else { Route::App };
        let mut m = Mac { agent, base: format!("http://127.0.0.1:{port}"), token, pid: 0, route, bundle: bundle.to_string() };
        let w: Value = serde_json::from_slice(&m.get("/window")).expect("window info");
        m.pid = w["pid"].as_i64().expect("the app's pid") as i32;
        m
    }

    /// The app's process id (the test stops exactly this process at the end).
    pub fn pid(&self) -> i32 {
        self.pid
    }

    fn get(&self, path: &str) -> Vec<u8> {
        let mut r = self
            .agent
            .get(&format!("{}{path}", self.base))
            .header("x-siftshot-token", &self.token)
            .call()
            .unwrap_or_else(|e| panic!("bridge GET {path}: {e}"));
        assert!(r.status().is_success(), "bridge GET {path}: {} {}", r.status(), r.body_mut().read_to_string().unwrap_or_default());
        r.body_mut().with_config().limit(256 << 20).read_to_vec().expect("bridge body")
    }

    fn post(&self, path: &str, body: &str) -> (u16, String) {
        let mut r = self
            .agent
            .post(&format!("{}{path}", self.base))
            .header("x-siftshot-token", &self.token)
            .header("content-type", "text/plain")
            .send(body)
            .unwrap_or_else(|e| panic!("bridge POST {path}: {e}"));
        (r.status().as_u16(), r.body_mut().with_config().limit(256 << 20).read_to_string().unwrap_or_default())
    }

    /// Like WebDriver's Execute Script: the body of a function, `return` gives the value.
    pub async fn js(&self, script: &str) -> Value {
        let (code, body) = self.post("/eval", script);
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if code != 200 || v.get("err").is_some() {
            // As WebDriver: a script error reads as null (wait_js keeps polling; asserts show it).
            eprintln!("  js error ({code}): {}", v.get("err").and_then(Value::as_str).unwrap_or(&body));
            return Value::Null;
        }
        v.get("ok").cloned().unwrap_or(Value::Null)
    }

    pub async fn screenshot(&self) -> Vec<u8> {
        self.get("/screenshot")
    }

    /// Bring the window to the front and wait until it's the key window (keys go to the key window).
    pub async fn focus(&self) {
        let start = Instant::now();
        loop {
            // LaunchServices activation (what the Dock does), then AppKit's.
            let _ = std::process::Command::new("/usr/bin/open").arg("-a").arg(&self.bundle).status();
            make_frontmost(self.pid);
            self.post("/focus", "");
            let w: Value = serde_json::from_slice(&self.get("/window")).unwrap_or_default();
            if w["key"] == json!(true) {
                return;
            }
            if start.elapsed() > Duration::from_secs(15) {
                let front = front_app();
                if front.contains("loginwindow") {
                    panic!(
                        "The Mac is locked (or showing the screen saver): unlock it, leave it be while the UI test runs, and run again."
                    );
                }
                panic!(
                    "Siftshot's window never became the active window ({front} stayed in front): leave the Mac be while the UI test runs. {w}"
                );
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    fn window(&self) -> Win {
        let w: Value = serde_json::from_slice(&self.get("/window")).expect("window info");
        Win { key: w["key"] == json!(true), x: w["x"].as_f64().unwrap_or(0.0), y: w["y"].as_f64().unwrap_or(0.0) }
    }

    /// `(fx, fy)` of the element (fractions of its box) in the page, after scrolling it into view; fails if
    /// something else is on top there (as WebDriver's "element click intercepted").
    async fn point(&self, css: &str, at: (f64, f64)) -> (f64, f64) {
        let v = self
            .js(&format!(
                "const e = document.querySelector({css}); if (!e) return 'missing'; e.scrollIntoView({{block: 'nearest', inline: 'nearest'}});
                 const r = e.getBoundingClientRect(); const x = r.left + r.width * {fx}, y = r.top + r.height * {fy};
                 const top = document.elementFromPoint(x, y);
                 if (!top || !(top === e || e.contains(top) || top.contains(e) && top.tagName === 'LABEL')) return 'covered by ' + (top ? top.outerHTML.slice(0, 120) : 'nothing');
                 return [x, y];",
                css = json!(css),
                fx = at.0,
                fy = at.1
            ))
            .await;
        match v.as_array() {
            Some(a) => (a[0].as_f64().unwrap(), a[1].as_f64().unwrap()),
            None => panic!("can't click {css}: {v}"),
        }
    }

    fn source() -> CGEventSource {
        CGEventSource::new(CGEventSourceStateID::HIDSystemState).expect("CGEventSource")
    }

    /// Key events: to Siftshot's process only (default), or system-wide (`Hid`).
    fn post_event(&self, e: &CGEvent) {
        match self.route {
            Route::App => e.post_to_pid(self.pid),
            Route::Hid => e.post(CGEventTapLocation::HID),
        }
    }

    /// One mouse event at page point `at`. `App` (default): an AppKit event handed to `NSApp.sendEvent` by the
    /// bridge (mouse CGEvents posted to a process are dropped by AppKit). `Hid`: a system-wide CGEvent (moves the
    /// real pointer; use only on an idle Mac with the test window on top).
    fn mouse(&self, w: Win, ty: CGEventType, at: (f64, f64), clicks: i64, flags: CGEventFlags) {
        match self.route {
            Route::App => {
                let kind = match ty {
                    CGEventType::LeftMouseDown => "down",
                    CGEventType::LeftMouseUp => "up",
                    CGEventType::LeftMouseDragged => "drag",
                    _ => "move",
                };
                let body = json!({ "type": kind, "x": at.0, "y": at.1, "clicks": clicks, "flags": flags.bits() }).to_string();
                let (code, msg) = self.post("/mouse", &body);
                assert!(code < 300, "bridge mouse {kind}: {code} {msg}");
            }
            Route::Hid => {
                let p = CGPoint::new(w.x + at.0, w.y + at.1);
                let e = CGEvent::new_mouse_event(Self::source(), ty, p, CGMouseButton::Left).expect("mouse event");
                e.set_integer_value_field(core_graphics::event::EventField::MOUSE_EVENT_CLICK_STATE, clicks);
                e.set_flags(flags);
                e.post(CGEventTapLocation::HID);
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    pub async fn click_at(&self, css: &str, at: (f64, f64), clicks: i64, k: Option<&Key>) {
        let p = self.point(css, at).await;
        let mut w = self.window();
        if !w.key {
            self.focus().await;
            w = self.window();
        }
        let flags = k.map(flags).unwrap_or(CGEventFlags::CGEventFlagNull);
        // Count the trusted clicks the page receives, to know this one arrived (and say so if not).
        self.js("if (!window.__e2eClickCount) { window.__e2eClickCount = { n: 0 }; document.addEventListener('click', (e) => { if (e.isTrusted) window.__e2eClickCount.n++; }, true); } return window.__e2eClickCount.n = 0").await;
        self.mouse(w, CGEventType::MouseMoved, p, 0, flags);
        for n in 1..=clicks {
            self.mouse(w, CGEventType::LeftMouseDown, p, n, flags);
            self.mouse(w, CGEventType::LeftMouseUp, p, n, flags);
        }
        let start = Instant::now();
        loop {
            let seen = self.js("return window.__e2eClickCount ? window.__e2eClickCount.n : -1").await;
            // -1: the click navigated or reloaded the page (it arrived).
            if seen.as_i64().is_none_or(|n| n >= clicks || n < 0) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(3), "the click on {css} at {p:?} didn't reach the page (window {w:?})");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    pub async fn click(&self, css: &str) {
        self.click_at(css, (0.5, 0.5), 1, None).await
    }

    pub async fn double_click(&self, css: &str) {
        self.click_at(css, (0.5, 0.5), 2, None).await
    }

    pub async fn hover(&self, css: &str, at: (f64, f64)) {
        let p = self.point(css, at).await;
        let w = self.window();
        self.mouse(w, CGEventType::MouseMoved, p, 0, CGEventFlags::CGEventFlagNull);
        tokio::time::sleep(Duration::from_millis(60)).await;
    }

    pub async fn drag(&self, css: &str, from: (f64, f64), by: (f64, f64), pause: Duration) {
        let p = self.point(css, from).await;
        let w = self.window();
        let none = CGEventFlags::CGEventFlagNull;
        self.mouse(w, CGEventType::MouseMoved, p, 0, none);
        self.mouse(w, CGEventType::LeftMouseDown, p, 1, none);
        for i in 1..=8 {
            let f = i as f64 / 8.0;
            self.mouse(w, CGEventType::LeftMouseDragged, (p.0 + by.0 * f, p.1 + by.1 * f), 1, none);
            if pause > Duration::from_millis(20) {
                tokio::time::sleep(pause).await;
            }
        }
        self.mouse(w, CGEventType::LeftMouseUp, (p.0 + by.0, p.1 + by.1), 1, none);
        tokio::time::sleep(Duration::from_millis(60)).await;
    }

    /// A key to the key window's focused element (after menu key equivalents, as typed).
    pub async fn press(&self, k: &Key) {
        if !self.window().key {
            self.focus().await; // keys go to the key window only
        }
        let (code, shifted) = keycode(&k.key).unwrap_or_else(|| panic!("no macOS key code for {:?}", k.key));
        let mut f = flags(k);
        if shifted {
            f |= CGEventFlags::CGEventFlagShift;
        }
        if matches!(code, 123..=126 | 115..=121) {
            f |= CGEventFlags::CGEventFlagSecondaryFn; // as a real keyboard sends arrows, Home/End, PgUp/PgDn
        }
        if matches!(code, 123..=126) {
            f |= CGEventFlags::CGEventFlagNumericPad;
        }
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(Self::source(), code, down).expect("key event");
            e.set_flags(f);
            // Characters as on a US layout, whatever this Mac's layout is (⌘ shortcuts match on keys).
            if k.is_char() && !k.meta && !k.ctrl {
                e.set_string(&k.key);
            }
            self.post_event(&e);
            std::thread::sleep(Duration::from_millis(15));
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

fn flags(k: &Key) -> CGEventFlags {
    let mut f = CGEventFlags::CGEventFlagNull;
    if k.meta {
        f |= CGEventFlags::CGEventFlagCommand;
    }
    if k.ctrl {
        f |= CGEventFlags::CGEventFlagControl;
    }
    if k.shift {
        f |= CGEventFlags::CGEventFlagShift;
    }
    if k.alt {
        f |= CGEventFlags::CGEventFlagAlternate;
    }
    f
}

/// macOS virtual key codes (ANSI layout, `kVK_*` in Carbon's Events.h), and whether the character needs Shift.
fn keycode(key: &str) -> Option<(u16, bool)> {
    let named = match key {
        "Enter" => 36,
        "Tab" => 48,
        " " => 49,
        "Backspace" => 51,
        "Escape" => 53,
        "Delete" => 117,
        "Home" => 115,
        "PageUp" => 116,
        "End" => 119,
        "PageDown" => 121,
        "ArrowLeft" => 123,
        "ArrowRight" => 124,
        "ArrowDown" => 125,
        "ArrowUp" => 126,
        "F1" => 122,
        "F2" => 120,
        "F3" => 99,
        "F4" => 118,
        "F5" => 96,
        "F6" => 97,
        "F7" => 98,
        "F8" => 100,
        "F9" => 101,
        "F10" => 109,
        "F11" => 103,
        "F12" => 111,
        _ => 0xFFFF,
    };
    if named != 0xFFFF {
        return Some((named, false));
    }
    let mut cs = key.chars();
    let (c, None) = (cs.next()?, cs.next()) else { return None };
    const BASE: &[(char, u16)] = &[
        ('a', 0),
        ('s', 1),
        ('d', 2),
        ('f', 3),
        ('h', 4),
        ('g', 5),
        ('z', 6),
        ('x', 7),
        ('c', 8),
        ('v', 9),
        ('b', 11),
        ('q', 12),
        ('w', 13),
        ('e', 14),
        ('r', 15),
        ('y', 16),
        ('t', 17),
        ('1', 18),
        ('2', 19),
        ('3', 20),
        ('4', 21),
        ('6', 22),
        ('5', 23),
        ('=', 24),
        ('9', 25),
        ('7', 26),
        ('-', 27),
        ('8', 28),
        ('0', 29),
        (']', 30),
        ('o', 31),
        ('u', 32),
        ('[', 33),
        ('i', 34),
        ('p', 35),
        ('l', 37),
        ('j', 38),
        ('\'', 39),
        ('k', 40),
        (';', 41),
        ('\\', 42),
        (',', 43),
        ('/', 44),
        ('n', 45),
        ('m', 46),
        ('.', 47),
        ('`', 50),
    ];
    const SHIFTED: &[(char, char)] = &[
        ('!', '1'),
        ('@', '2'),
        ('#', '3'),
        ('$', '4'),
        ('%', '5'),
        ('^', '6'),
        ('&', '7'),
        ('*', '8'),
        ('(', '9'),
        (')', '0'),
        ('_', '-'),
        ('+', '='),
        ('{', '['),
        ('}', ']'),
        ('|', '\\'),
        (':', ';'),
        ('"', '\''),
        ('<', ','),
        ('>', '.'),
        ('?', '/'),
        ('~', '`'),
    ];
    let lookup = |c: char| BASE.iter().find(|(b, _)| *b == c).map(|(_, k)| *k);
    if let Some(k) = lookup(c) {
        return Some((k, false));
    }
    if c.is_ascii_uppercase() {
        return lookup(c.to_ascii_lowercase()).map(|k| (k, true));
    }
    SHIFTED.iter().find(|(s, _)| *s == c).and_then(|(_, b)| lookup(*b)).map(|k| (k, true))
}

/// The name of the app in front (`lsappinfo`), for messages.
fn front_app() -> String {
    let asn = std::process::Command::new("/usr/bin/lsappinfo")
        .arg("front")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    std::process::Command::new("/usr/bin/lsappinfo")
        .args(["info", "-only", "name", &asn])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string())
        .unwrap_or_default()
}

/// The test bundle's own web data and caches (WKWebView keeps them under the real home, by bundle id, not
/// the run's HOME): emptied before each run so nothing a page remembers (the export sheet's watermark,
/// Edit on or off, the zoom level) carries over from the run before. Only `io.github.siftshot.e2e`'s,
/// never the real app's.
pub fn clear_test_web_data() {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return };
    for d in ["Library/WebKit/io.github.siftshot.e2e", "Library/Caches/io.github.siftshot.e2e"] {
        let p = home.join(d);
        if p.is_dir() {
            std::fs::remove_dir_all(&p).unwrap_or_else(|e| panic!("clear {}: {e}", p.display()));
        }
    }
}

/// Stop the test app instances under `dir` (the test bundle and the bare binary older runs used): only
/// processes whose executable is there, never /Applications/Siftshot.app or anything else. Waits for them.
pub fn stop_test_apps(dir: &Path) {
    let ours: Vec<i32> = {
        let Ok(o) = std::process::Command::new("/bin/ps").args(["-axo", "pid=,comm="]).output() else { return };
        let bundle = format!("{}/", dir.join("Siftshot-e2e.app").display());
        let bare = dir.join("Siftshot").display().to_string();
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|l| {
                let (pid, comm) = l.trim().split_once(' ')?;
                let comm = comm.trim();
                (comm.starts_with(&bundle) || comm == bare).then(|| pid.parse().ok()).flatten()
            })
            .collect()
    };
    for pid in ours {
        stop(pid);
    }
}

/// SIGTERM, wait up to 5 s, then SIGKILL; returns once `pid` is gone.
pub fn stop(pid: i32) {
    let alive = |p: i32| std::process::Command::new("/bin/kill").args(["-0", &p.to_string()]).output().is_ok_and(|o| o.status.success());
    let _ = std::process::Command::new("/bin/kill").arg(pid.to_string()).status();
    let start = Instant::now();
    while alive(pid) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
    }
    if alive(pid) {
        let _ = std::process::Command::new("/bin/kill").args(["-9", &pid.to_string()]).status();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_codes() {
        assert_eq!(super::keycode("p"), Some((35, false)));
        assert_eq!(super::keycode("P"), Some((35, true)));
        assert_eq!(super::keycode("\\"), Some((42, false)));
        assert_eq!(super::keycode("?"), Some((44, true)));
        assert_eq!(super::keycode("Escape"), Some((53, false)));
        assert_eq!(super::keycode("pp"), None);
    }
}
