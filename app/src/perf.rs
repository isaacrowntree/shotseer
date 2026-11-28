//! Performance trace (docs/research/perf, `cargo xtask perf`).
//!
//! - `SIFTSHOT_PERF=<file.jsonl>`: append named timing marks, one JSON object per line
//!   (`{"src":"rust"|"web","name":…,"t":<epoch ms>,"data":{…}}`), from Rust ([`mark`]) and from the
//!   frontend (`lib/perf.ts` → [`perf_marks`]).
//! - `SIFTSHOT_PERF_SCRIPT=<scenario>` (+ `SIFTSHOT_PERF_ARGS=<json object>`): the frontend drives the
//!   scenario itself (`lib/perfscript.ts`), the same way on WKWebView and WebView2, no WebDriver.
//!
//! With the variables unset everything here is a no-op: one `OnceLock` check per call, no plugin, and the
//! frontend sees no `window.__SIFTSHOT_PERF__`, so it never calls `perf_marks` or loads the script.
use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! perf_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            perf::perf_marks,
        ] $($rest)*)
    };
}
pub(crate) use perf_commands;
use std::io::Write;
use std::sync::OnceLock;

static SINK: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

fn sink() -> Option<&'static Mutex<std::fs::File>> {
    SINK.get_or_init(|| {
        let p = std::env::var_os("SIFTSHOT_PERF").filter(|p| !p.is_empty())?;
        std::fs::OpenOptions::new().create(true).append(true).open(p).ok().map(Mutex::new)
    })
    .as_ref()
}

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1e3).unwrap_or(0.0)
}

fn write(src: &str, name: &str, t: f64, data: serde_json::Map<String, serde_json::Value>) {
    let Some(s) = sink() else { return };
    let line = serde_json::json!({ "src": src, "name": name, "t": t, "data": data });
    // One write per line (O_APPEND): lines from both sides never interleave.
    let _ = writeln!(s.lock().unwrap_or_else(|p| p.into_inner()), "{line}");
}

/// Record a named mark now (no-op unless `SIFTSHOT_PERF` is set).
pub(crate) fn mark(name: &str, data: &[(&str, f64)]) {
    if sink().is_none() {
        return;
    }
    write("rust", name, now_ms(), data.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect());
}

/// First thing in `main`: opens the trace and marks the process start.
pub(crate) fn init() {
    mark("rust_main", &[]);
}

/// When tracing: a plugin that hands the frontend its scenario (`window.__SIFTSHOT_PERF__`) and keeps the
/// window on top, so the webview isn't throttled behind other windows while it measures frames.
pub(crate) fn plugin<R: tauri::Runtime>() -> Option<tauri::plugin::TauriPlugin<R>> {
    sink()?;
    let script = std::env::var("SIFTSHOT_PERF_SCRIPT").ok().filter(|s| !s.is_empty());
    let args: serde_json::Value =
        std::env::var("SIFTSHOT_PERF_ARGS").ok().and_then(|a| serde_json::from_str(&a).ok()).unwrap_or_else(|| serde_json::json!({}));
    let cfg = serde_json::json!({ "script": script, "args": args });
    Some(
        tauri::plugin::Builder::new("siftshot-perf")
            .js_init_script(format!("window.__SIFTSHOT_PERF__ = {cfg};"))
            .on_webview_ready(|w| {
                if let Some(win) = w.app_handle().get_webview_window(w.label()) {
                    let _ = win.set_always_on_top(true);
                }
            })
            .build(),
    )
}

/// When tracing, the webview keeps running while the window is hidden, covered or the screen is locked
/// (WebKit otherwise suspends its timers, and an unattended run stalls). Unchanged otherwise.
pub(crate) fn context<R: tauri::Runtime>(mut ctx: tauri::Context<R>) -> tauri::Context<R> {
    if sink().is_some() {
        for w in &mut ctx.config_mut().app.windows {
            w.background_throttling = Some(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
        }
    }
    ctx
}

/// A frontend mark: `t` is epoch ms (`performance.timeOrigin + performance.now()`).
#[derive(serde::Deserialize, specta::Type)]
pub(crate) struct PerfMark {
    name: String,
    t: f64,
    data: Option<BTreeMap<String, f64>>,
}

/// Frontend marks, batched (`lib/perf.ts`). Ignored unless `SIFTSHOT_PERF` is set.
#[tauri::command]
#[specta::specta]
pub(crate) fn perf_marks(marks: Vec<PerfMark>) {
    if sink().is_none() {
        return;
    }
    for m in marks {
        let data = m.data.unwrap_or_default().into_iter().map(|(k, v)| (k, serde_json::json!(v))).collect();
        write("web", &m.name, m.t, data);
    }
}
