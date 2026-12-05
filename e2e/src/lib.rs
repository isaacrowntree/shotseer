//! The UI test (tests/ui/main.rs) drives the real Shotseer app with real input, on three routes that run the
//! same steps (see e2e/README.md and ADR 0012):
//!
//! - **Windows** (from WSL or Windows): tauri-driver + msedgedriver (WebDriver).
//! - **macOS**: the app's test bridge (feature `e2e`) for queries and screenshots, CGEvent clicks and keys
//!   posted to the app (needs the Accessibility permission).
//! - **Linux**: tauri-driver + WebKitWebDriver under Xvfb, in a container (`cargo xtask e2e --linux`).
//!
//! Off by default; `cargo xtask e2e` builds everything and runs it (one run at a time: it takes a lock).
//! Everything a run writes goes to `<fixture dir>/run/` (settings, libraries, screenshots); the app runs
//! with `SHOTSEER_TEST_INSTANCE=1` so the user's own Shotseer, settings, library and cards are never touched.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "the UI test harness: a panic is how a step fails")]

pub mod keys;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod route;
mod webdriver;

use keys::Key;
pub use route::{Platform, Route};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

enum Driver {
    WebDriver(webdriver::WebDriver),
    #[cfg(target_os = "macos")]
    Mac(macos::Mac),
}

/// Prepare a run: `None` (skip) unless `SHOTSEER_E2E` is set. Empties `<dir>/run`.
pub fn prepare() -> Option<Route> {
    if std::env::var_os("SHOTSEER_E2E").is_none() {
        eprintln!("skipped: `cargo xtask e2e` runs the UI test (it sets SHOTSEER_E2E=1)");
        return None;
    }
    let r = Route::new();
    let _ = std::fs::remove_dir_all(&r.run);
    std::fs::create_dir_all(r.run.join("shots")).unwrap();
    Some(r)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Pass,
    /// Failed as expected: a known bug (its id), for the stream fixing it to un-mark.
    XFail(String),
    /// Expected to fail but passed: the bug is fixed, remove the mark.
    XPass(String),
}

pub struct Session {
    pub route: Route,
    driver: Driver,
    pub shots: PathBuf,
    log: Vec<(String, Outcome, Duration)>,
    current: Option<(String, Instant)>,
}

impl Session {
    /// Start the app on this platform's route with `env` (plus the test-instance switches).
    pub async fn launch(mut route: Route, env: &[(&str, String)]) -> Session {
        let shots = route.run.join("shots");
        let mut env: Vec<(String, String)> = env.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        env.push(("SHOTSEER_TEST_INSTANCE".into(), "1".into()));
        if route.platform != Platform::Windows {
            // The app's data, cache and config folders follow HOME: keep them in the run folder too.
            let home = route.run.join("home");
            std::fs::create_dir_all(&home).unwrap();
            env.push(("HOME".into(), home.display().to_string()));
        }
        let driver = match route.platform {
            Platform::Windows => {
                let mut cmd = Command::new(route.dir.join("drivers").join("tauri-driver.exe"));
                cmd.args(["--native-driver", &format!(r"{}\drivers\msedgedriver.exe", route.dir_app)]);
                let mut wslenv = std::env::var("WSLENV").unwrap_or_default();
                for (k, v) in &env {
                    cmd.env(k, v);
                    wslenv.push_str(&format!(":{k}"));
                }
                cmd.env("WSLENV", wslenv.trim_start_matches(':'));
                route.child = Some(cmd.spawn().expect("start tauri-driver"));
                Driver::WebDriver(webdriver::WebDriver::connect(&route.app_exe()).await)
            }
            Platform::Linux => {
                let native = std::env::var("SHOTSEER_E2E_NATIVE_DRIVER").unwrap_or_else(|_| "/usr/bin/WebKitWebDriver".into());
                let mut cmd = Command::new("tauri-driver");
                cmd.args(["--native-driver", &native]).envs(env.iter().map(|(k, v)| (k, v)));
                route.child = Some(cmd.spawn().expect("start tauri-driver (is it on PATH? the e2e/linux image has it)"));
                Driver::WebDriver(webdriver::WebDriver::connect(&route.app_exe()).await)
            }
            #[cfg(target_os = "macos")]
            Platform::Mac => {
                macos::check_accessibility();
                macos::stop_test_apps(&route.dir); // left over from a run that was killed outright
                macos::clear_test_web_data(); // a fresh start: no page state from the run before
                let token = token();
                let port_file = route.run.join("bridge-port");
                // Through LaunchServices (`open`), as Finder starts an app: macOS only lets an app that was
                // opened that way, or by the user, become the active app; keys go to the active app's window.
                let log = route.run.join("app.log");
                let mut cmd = Command::new("/usr/bin/open");
                cmd.arg("-n").arg("--stdout").arg(&log).arg("--stderr").arg(&log);
                for (k, v) in env.iter().map(|(k, v)| (k.as_str(), v.as_str())).chain([("SHOTSEER_E2E_TOKEN", token.as_str())]) {
                    cmd.arg("--env").arg(format!("{k}={v}"));
                }
                cmd.arg("--env").arg(format!("SHOTSEER_E2E_BRIDGE={}", port_file.display())).arg(route.app_exe());
                let st = cmd.status().unwrap_or_else(|e| panic!("open {}: {e}", route.app_exe()));
                assert!(st.success(), "open {} failed ({st})", route.app_exe());
                let mac = macos::Mac::connect(&port_file, token, &route.app_exe(), &log).await;
                route.mac_pid = Some(mac.pid()); // stopped when the route drops, however the test ends
                mac.focus().await;
                Driver::Mac(mac)
            }
            #[cfg(not(target_os = "macos"))]
            Platform::Mac => unreachable!(),
        };
        Session { route, driver, shots, log: vec![], current: None }
    }

    // ---------- queries ----------

    /// Run a script in the page (a function body: `return` gives the value; a promise is awaited).
    pub async fn js(&self, script: &str) -> Value {
        match &self.driver {
            Driver::WebDriver(d) => d.js(script).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.js(script).await,
        }
    }

    /// Poll a JS expression until `ok` accepts its value.
    pub async fn wait_js(&self, expr: &str, secs: u64, ok: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let v = self.js(&format!("return ({expr});")).await;
            if ok(&v) {
                return v;
            }
            if start.elapsed() > Duration::from_secs(secs) {
                let errs = self.js("return window.__shotseerErrors").await;
                let page = self.js(PAGE_CLOCK).await;
                panic!("timed out waiting for `{expr}` (last: {v}); frontend errors: {errs}; page: {page}");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Screenshot `name.png` into the shots folder, after checking the screen has no stray
    /// "null"/"undefined"/"NaN" text.
    pub async fn shot(&self, name: &str) {
        let bad = self.js("return [...document.querySelectorAll('body *:not(script):not(style)')].filter(e => e.offsetParent !== null || e.tagName === 'DIALOG').flatMap(e => [...e.childNodes]).filter(n => n.nodeType === 3 && /\\b(null|undefined|NaN)\\b/.test(n.textContent)).map(n => n.textContent)").await;
        assert_eq!(bad, json!([]), "stray placeholder text on {name}");
        let png = match &self.driver {
            Driver::WebDriver(d) => d.screenshot().await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.screenshot().await,
        };
        std::fs::write(self.shots.join(format!("{name}.png")), png).unwrap();
    }

    /// axe-core's WCAG 2.2 A/AA violations inside `selector` (`[{id, impact, help, nodes: [{target, why}]}]`),
    /// injected from `app/frontend/node_modules/axe-core` (works offline). Stream F: the `a11y` area asserts
    /// there are none on each main view.
    pub async fn axe(&self, selector: &str) -> Value {
        if self.js("return !!window.axe").await != json!(true) {
            let path = std::env::var_os("SHOTSEER_E2E_AXE")
                .map(PathBuf::from)
                .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/frontend/node_modules/axe-core/axe.min.js"));
            let src =
                std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e} (run `pnpm install` in app/frontend)", path.display()));
            self.js(&format!("{src}\n;window.axe = window.axe || axe; return 1")).await;
        }
        self.js(&format!(
            "const r = await window.axe.run(document.querySelector({}), {{ resultTypes: ['violations'], runOnly: {{ type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] }} }}); return r.violations.map(v => ({{ id: v.id, impact: v.impact, help: v.help, nodes: v.nodes.slice(0, 8).map(n => ({{ target: n.target.join(' '), why: (n.failureSummary || '').slice(0, 240) }})) }}));",
            json!(selector)
        ))
        .await
    }

    // ---------- real input ----------

    /// Click the element's centre (a real mouse click).
    /// Waits (up to a second) until `css` has stopped moving: a panel gliding open or shut moves the
    /// controls beside it for a moment, and a person clicks where a button *is*, not where it was.
    async fn settle(&self, css: &str) {
        let rect = format!(
            "return (() => {{ const r = document.querySelector({})?.getBoundingClientRect(); return r ? [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)] : null; }})()",
            serde_json::to_string(css).unwrap()
        );
        let mut last = self.js(&rect).await;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let now = self.js(&rect).await;
            if now == last {
                return;
            }
            last = now;
        }
    }

    pub async fn click(&self, css: &str) {
        self.settle(css).await;
        match &self.driver {
            Driver::WebDriver(d) => d.click(css).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.click(css).await,
        }
    }

    /// A click with modifier keys held: `"Shift"`, `"Mod"` (Ctrl, or ⌘ on macOS), `"Ctrl"`, `"Shift+Mod"`.
    pub async fn click_with(&self, mods: &str, css: &str) {
        let k = Key::parse(&format!("{mods}+a"));
        self.settle(css).await;
        match &self.driver {
            Driver::WebDriver(d) => d.click_with(css, &k).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.click_at(css, (0.5, 0.5), 1, Some(&k)).await,
        }
    }

    /// Open the element's context menu: a right-click; on the Mac, Control-click (as users do).
    pub async fn context_click(&self, css: &str) {
        match &self.driver {
            Driver::WebDriver(d) => d.context_click(css).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.click_at(css, (0.5, 0.5), 1, Some(&Key::parse("Ctrl+a"))).await,
        }
    }

    pub async fn double_click(&self, css: &str) {
        match &self.driver {
            Driver::WebDriver(d) => d.double_click(css).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.double_click(css).await,
        }
    }

    /// Press at `from` (fractions of the element's box; `(0.5, 0.5)` is its centre), move by `by` px, release.
    pub async fn drag(&self, css: &str, from: (f64, f64), by: (f64, f64)) {
        self.drag_paced(css, from, by, Duration::from_millis(20)).await;
    }

    /// A drag in eight moves `pause` apart (a slow hand: longer than the app's save debounce).
    pub async fn drag_paced(&self, css: &str, from: (f64, f64), by: (f64, f64), pause: Duration) {
        match &self.driver {
            Driver::WebDriver(d) => d.drag(css, from, by, pause).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.drag(css, from, by, pause).await,
        }
    }

    /// Move the pointer over `at` (fractions of the element's box).
    pub async fn hover(&self, css: &str, at: (f64, f64)) {
        match &self.driver {
            Driver::WebDriver(d) => d.hover(css, at).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.hover(css, at).await,
        }
    }

    /// A real key press to whatever has focus: `"p"`, `"Mod+z"` (Ctrl, or ⌘ on macOS), `"Shift+p"`, `"Escape"`.
    pub async fn press(&self, spec: &str) {
        let k = Key::parse(spec);
        match &self.driver {
            Driver::WebDriver(d) => d.press(&k).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => m.press(&k).await,
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    /// Focus the element (`focus()`), then a real key press.
    pub async fn press_on(&self, css: &str, spec: &str) {
        let k = Key::parse(spec);
        match &self.driver {
            Driver::WebDriver(d) => d.press_on(css, &k).await,
            #[cfg(target_os = "macos")]
            Driver::Mac(m) => {
                let ok = m
                    .js(&format!(
                        "const e = document.querySelector({}); if (!e) return false; e.focus(); return document.activeElement === e",
                        json!(css)
                    ))
                    .await;
                assert_eq!(ok, json!(true), "focus {css}");
                m.press(&k).await
            }
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    // ---------- deep links ----------

    /// Go straight to a screen, as `shotseer://open?path=…&view=…` does (the "open-path" event the link
    /// becomes): `app_path` (as the app sees it, `s.app(…)` or a path the page named) and `view`:
    /// "grid" (the file's day, or a folder's), "loupe", "edit". Returns once that screen is up (in
    /// Edit: the photo's settings loaded). A step that tests a screen starts here, not by clicking its way there.
    pub async fn open(&self, app_path: &str, view: &str) {
        assert!(matches!(view, "grid" | "loupe" | "edit"), "open: view is grid, loupe or edit, not {view}");
        let req = json!({ "path": app_path, "view": view });
        self.js(&format!("window.__TAURI__.event.emit('open-path', {req}); return 1")).await;
        let name = app_path.rsplit(['/', '\\']).next().unwrap_or(app_path);
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
        let file = name.contains('.');
        let ready = match view {
            // A day: its tiles, every one from that folder (not the day that was on screen before).
            "grid" if !file => format!(
                "(() => {{ const t = [...document.querySelectorAll('#main .tile')], d = {}; return !document.querySelector('#viewer') && t.length > 0 && t.every(e => (e.dataset.key ?? '').toLowerCase().replaceAll('\\\\', '/').startsWith(d)); }})()",
                json!(app_path.to_lowercase().replace('\\', "/"))
            ),
            "grid" => format!(
                "!document.querySelector('#viewer') && [...document.querySelectorAll('#main .tile .name')].some(e => e.textContent === {})",
                json!(stem)
            ),
            "loupe" => format!(
                "!!document.querySelector('#viewer') && !document.querySelector('.develop') && (document.querySelector('#viewer-title')?.textContent ?? '').startsWith({})",
                json!(stem)
            ),
            _ => format!(
                "(document.querySelector('#viewer-title')?.textContent ?? '').startsWith({}) && !!document.querySelector('.develop') && !document.querySelector('.develop').inert",
                json!(stem)
            ),
        };
        self.wait_js(&ready, 20, |v| v == &json!(true)).await;
    }

    // ---------- paths ----------

    /// A path under the run folder as the app sees it.
    pub fn app(&self, parts: &[&str]) -> String {
        self.route.app(parts)
    }

    /// The run folder as this process sees it.
    pub fn run(&self) -> &Path {
        &self.route.run
    }

    /// Read a file's metadata with the shotseer CLI built for this host.
    pub fn shotseer_info(&self, p: &Path) -> String {
        let o = Command::new(self.route.cli()).arg("info").arg(p).output().expect("shotseer info");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// Quit the app and start it again with the same environment, running `between` while it's not
    /// running (to reset files it reads at start). WebDriver routes (Linux, Windows): closing the session
    /// ends the app, a new session starts it.
    #[cfg_attr(not(target_os = "macos"), allow(irrefutable_let_patterns))] // one Driver off a Mac
    pub async fn relaunch(&mut self, between: impl FnOnce()) {
        let Driver::WebDriver(d) = &self.driver else { panic!("relaunch: WebDriver routes only") };
        d.close().await;
        between();
        self.driver = Driver::WebDriver(webdriver::WebDriver::connect(&self.route.app_exe()).await);
    }

    // ---------- steps ----------

    /// Whether the step `name` runs: all of them, unless `SHOTSEER_E2E_STEPS` lists some
    /// (`first_run,import_preview,import_run,video`: later steps need the earlier ones they build on).
    pub fn wanted(&self, name: &str) -> bool {
        steps_wanted(std::env::var("SHOTSEER_E2E_STEPS").ok().as_deref(), name)
    }

    pub fn begin(&mut self, name: &str) {
        println!("▶ {name}");
        self.current = Some((name.to_string(), Instant::now()));
    }

    pub fn passed(&mut self) {
        if let Some((n, t)) = self.current.take() {
            println!("✓ {n} ({:.1} s)", t.elapsed().as_secs_f64());
            self.log.push((n, Outcome::Pass, t.elapsed()));
        }
    }

    /// The step ran as an expected failure (`failed`) or unexpectedly passed.
    pub fn expected_failure(&mut self, bug: &str, failed: bool) {
        if let Some((n, t)) = self.current.take() {
            if failed {
                println!("✗ {n}: expected failure, {bug} (still open)");
                self.log.push((n, Outcome::XFail(bug.into()), t.elapsed()));
            } else {
                println!("! {n}: passed, but is marked as the known bug {bug}: remove the mark");
                self.log.push((n, Outcome::XPass(bug.into()), t.elapsed()));
            }
        }
    }

    /// Print the summary; fail if a step marked as a known bug passed (the mark must go with the fix).
    #[cfg_attr(not(target_os = "macos"), allow(irrefutable_let_patterns))] // one Driver off a Mac
    pub async fn finish(self) {
        let errs = self.js("return window.__shotseerErrors").await;
        if let Driver::WebDriver(d) = &self.driver {
            d.close().await;
        }
        println!("\nUI test on {:?}:", self.route.platform);
        for (n, o, d) in &self.log {
            let what = match o {
                Outcome::Pass => "pass".to_string(),
                Outcome::XFail(b) => format!("expected failure ({b})"),
                Outcome::XPass(b) => format!("PASSED but marked {b}"),
            };
            println!("  {n:<28} {what:<28} {:>5.1} s", d.as_secs_f64());
        }
        println!("screenshots: {}", self.shots.display());
        assert_eq!(errs, json!([]), "frontend errors");
        // A test run never touches the local network (macOS would ask the user to allow it): the app logs
        // every use (`shotseer: local network: …`, app/src/sync.rs), and the macOS route captures its log.
        if self.route.platform == Platform::Mac {
            let log = std::fs::read_to_string(self.route.run.join("app.log")).unwrap_or_default();
            let used: Vec<&str> = log.lines().filter(|l| l.contains("shotseer: local network:")).collect();
            assert!(used.is_empty(), "the test run used the local network: {used:?}");
            println!("local network: not used");
        }
        let xpass: Vec<&String> = self.log.iter().filter(|(_, o, _)| matches!(o, Outcome::XPass(_))).map(|(n, _, _)| n).collect();
        assert!(xpass.is_empty(), "steps marked as known bugs now pass (remove their marks): {xpass:?}");
    }
}

/// 48 hex characters from the OS's random source.
#[cfg(target_os = "macos")]
fn token() -> String {
    let mut b = [0u8; 24];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom").expect("/dev/urandom"), &mut b).unwrap();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Whether the page is being rendered, for a wait that timed out: visibility and focus as the page
/// sees them, how far the animation clock and `requestAnimationFrame` moved in 500 ms of real time,
/// and every running animation's state (a stuck one, e.g. a dialog's fade-in, says which).
const PAGE_CLOCK: &str = r#"return (async () => {
const t0 = document.timeline.currentTime, p0 = performance.now();
let frames = 0; const tick = () => { frames++; requestAnimationFrame(tick); }; requestAnimationFrame(tick);
await new Promise(r => setTimeout(r, 500));
return { visibility: document.visibilityState, focus: document.hasFocus(), clock_ms: document.timeline.currentTime - t0,
  real_ms: Math.round(performance.now() - p0), frames,
  animations: document.getAnimations().map(a => [a.animationName ?? a.transitionProperty ?? a.id, a.playState, a.currentTime, a.effect?.target?.id ?? a.effect?.target?.className ?? null]) };
})()"#;

/// `SHOTSEER_E2E_STEPS` (comma-separated step names) picks the steps to run; unset or empty, all of them.
fn steps_wanted(list: Option<&str>, name: &str) -> bool {
    match list.map(str::trim).filter(|l| !l.is_empty()) {
        None => true,
        Some(l) => l.split(',').any(|s| s.trim() == name),
    }
}

/// Run a step: `step!(ctx, name)` calls `name(&mut ctx).await` and records it.
#[macro_export]
macro_rules! step {
    ($c:expr, $f:ident) => {{
        let n = if $c.s.wanted(stringify!($f)) { $crate::repeats(stringify!($f)) } else { 0 };
        for _ in 0..n {
            $c.s.begin(stringify!($f));
            $f(&mut $c).await;
            $c.s.passed();
        }
    }};
}

/// How many times to run the step `name`: `SHOTSEER_E2E_REPEAT=<step>:<n>[,<step>:<n>…]` runs those steps `n`
/// times in a row (to prove a fixed flaky step stays fixed); every other step once.
pub fn repeats(name: &str) -> usize {
    std::env::var("SHOTSEER_E2E_REPEAT")
        .ok()
        .and_then(|v| v.split(',').find_map(|p| p.split_once(':').filter(|(s, _)| *s == name).and_then(|(_, n)| n.trim().parse().ok())))
        .unwrap_or(1)
}

/// A step that reproduces a known bug: `xfail!(ctx, "R13", name, recover)` runs it, expects it to fail,
/// then runs `recover(&mut ctx)` to put the app back for the next step. If it passes, the run fails at
/// the end until the mark is removed (the fixing stream does that).
#[macro_export]
macro_rules! xfail {
    ($c:expr, $bug:literal, $f:ident, $recover:ident) => {{
        if $c.s.wanted(stringify!($f)) {
            $c.s.begin(stringify!($f));
            let failed = $crate::failed($f(&mut $c)).await;
            $c.s.expected_failure($bug, failed);
            $recover(&mut $c).await;
        }
    }};
}

/// Run a step, catching its panic: true if it failed (for [`xfail!`]).
pub async fn failed<F: std::future::Future<Output = ()>>(f: F) -> bool {
    use futures_util::FutureExt;
    std::panic::AssertUnwindSafe(f).catch_unwind().await.is_err()
}

#[cfg(test)]
mod tests {
    use super::steps_wanted;

    #[test]
    fn step_list() {
        assert!(steps_wanted(None, "video"));
        assert!(steps_wanted(Some(" "), "video"));
        assert!(steps_wanted(Some("import_run, video"), "video"));
        assert!(!steps_wanted(Some("import_run,video"), "vid"));
        assert!(!steps_wanted(Some("import_run"), "video"));
    }
}
