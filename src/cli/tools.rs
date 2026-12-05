//! External tools (`tools`, ADR 0021): list, describe, install, run, check.

use crate::*;
use shotseer::tools::{self, contract::Event, runner};
use std::io::Write as _;

fn find(spec: &str) -> Result<tools::Tool> {
    tools::find(spec).ok_or_else(|| {
        let hint = if tools::known(spec).is_some() { format!(" Install it: shotseer tools install {spec}") } else { String::new() };
        fail(Code::NotFound, format!("no tool {spec:?} here.{hint}"))
    })
}

/// `tools list --json`.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct ToolsOut {
    /// Each tool: id, source (null: not installed), command, name, version, hardware, cant_run_here; or for
    /// tools Shotseer can install: id, name, installed false, summary.
    #[schemars(with = "Vec<serde_json::Value>")]
    pub tools: Vec<serde_json::Value>,
}

/// `tools describe --json`: the tool's own describe document (docs/tools/contract.md §1) under `describe`.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct DescribeOut {
    #[schemars(with = "serde_json::Value")]
    pub describe: serde_json::Value,
}

/// `tools check --json`: the conformance report.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct CheckOut {
    #[schemars(with = "serde_json::Value")]
    pub check: serde_json::Value,
}

/// One line of `tools install --json`: "progress" (stage, message, or the models' download), then "end".
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct InstallEvent {
    pub event: String,
    pub stage: Option<String>,
    pub message: Option<String>,
    pub bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// end: the installed tool's command.
    pub installed: Option<String>,
}

pub fn list() -> Result<()> {
    let json = out::json();
    let mut rows = vec![];
    let avail = tools::available();
    for t in &avail {
        let d = runner::describe(t).ok().map(|(d, _)| d);
        rows.push(serde_json::json!({
            "id": t.id, "source": t.source, "command": t.display(),
            "name": d.as_ref().map(|d| d.name.clone()), "version": d.as_ref().map(|d| d.version.clone()),
            "hardware": d.as_ref().map(|d| d.hardware.available.clone()),
            "cant_run_here": d.as_ref().and_then(|d| d.cant_run_here()),
        }));
    }
    for k in tools::KNOWN.iter().filter(|k| !avail.iter().any(|t| t.id == k.id)) {
        rows.push(serde_json::json!({ "id": k.id, "source": null, "name": k.name, "installed": false, "summary": k.summary }));
    }
    if json {
        return out::emit("tools list", &ToolsOut { tools: rows });
    }
    for r in &rows {
        let state = match r["source"].as_str() {
            Some(s) => format!("{} {} ({s})", r["name"].as_str().unwrap_or("?"), r["version"].as_str().unwrap_or("?")),
            None => {
                format!("{}: not installed (shotseer tools install {})", r["name"].as_str().unwrap_or("?"), r["id"].as_str().unwrap_or("?"))
            }
        };
        println!("{:<18} {state}", r["id"].as_str().unwrap_or("?"));
        if let Some(n) = r["cant_run_here"].as_str() {
            println!("{:<18} can't run here: {n}", "");
        }
    }
    Ok(())
}

pub fn describe(tool: &str) -> Result<()> {
    let t = find(tool)?;
    let (d, raw) = runner::describe(&t)?;
    if out::json() {
        return out::emit("tools describe", &DescribeOut { describe: raw });
    }
    println!("{} {} — {}", d.name, d.version, d.summary);
    println!(
        "Runs on: {}",
        if d.hardware.available.is_empty() { format!("nothing here ({})", d.hardware.note) } else { d.hardware.available.join(", ") }
    );
    for p in d.controls() {
        println!("  {:<12} {} ({:?})", p.key, p.title, p.control);
    }
    for p in &d.presets {
        println!("  preset {:?}: {}", p.name, p.params);
    }
    Ok(())
}

pub fn install(tool: &str, from: Option<String>, no_prepare: bool) -> Result<()> {
    let json = out::json();
    let k = tools::known(tool).ok_or_else(|| {
        fail(
            Code::NotFound,
            format!("shotseer doesn't know a tool {tool:?} (known: {})", tools::KNOWN.iter().map(|k| k.id).collect::<Vec<_>>().join(", ")),
        )
    })?;
    let cancel = runner::Cancel::new();
    let say = |json: bool, v: InstallEvent, human: &str| {
        if json {
            out::event(&v.event.clone(), &v);
        } else {
            eprintln!("{human}");
        }
    };
    let ev = |event: &str, stage: Option<&str>, message: Option<&str>| InstallEvent {
        event: event.into(),
        stage: stage.map(Into::into),
        message: message.map(Into::into),
        bytes: None,
        total_bytes: None,
        installed: None,
    };
    let t = tools::install::install(k, from.as_deref(), &cancel, &mut |l| say(json, ev("progress", Some("installing"), Some(l)), l))?;
    if !no_prepare {
        let rep = runner::prepare(
            &t,
            &mut |e| {
                if let Event::Progress { bytes: Some(b), total_bytes: Some(n), .. } = e {
                    if json {
                        out::event(
                            "progress",
                            &InstallEvent { bytes: Some(*b), total_bytes: Some(*n), ..ev("progress", Some("models"), None) },
                        );
                    } else {
                        out::progress(&format!("downloading models: {} / {}", human_bytes(*b), human_bytes(*n)));
                    }
                }
            },
            &cancel,
        )?;
        out::end_progress();
        if let Some(p) = rep.problem() {
            return Err(fail(Code::Failed, format!("installed, but preparing it failed: {p}")));
        }
    }
    say(json, InstallEvent { installed: Some(t.display()), ..ev("end", None, None) }, &format!("Installed: {}", t.display()));
    Ok(())
}

fn parse_set(d: &tools::contract::Describe, sets: &[String]) -> Result<serde_json::Map<String, serde_json::Value>> {
    let mut m = serde_json::Map::new();
    for s in sets {
        let (k, v) = s.split_once('=').ok_or_else(|| anyhow::anyhow!("--set takes key=value, not {s:?}"))?;
        let val = serde_json::from_str(v).unwrap_or_else(|_| serde_json::Value::from(v));
        m.insert(k.to_string(), val);
    }
    let _ = d;
    Ok(m)
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    tool: &str,
    params: Option<PathBuf>,
    set: Vec<String>,
    preset: Option<String>,
    preview: bool,
    out: Option<PathBuf>,
    inputs: Vec<PathBuf>,
) -> Result<()> {
    let json = crate::cli::out::json();
    let t = find(tool)?;
    let (d, _) = runner::describe(&t)?;
    if let Some(why) = d.cant_run_here() {
        if json {
            println!("{}", serde_json::json!({"event": "error", "message": why, "code": "no_hardware"}));
        }
        return Err(fail(Code::NoHardware, format!("{} can't run here: {why}", d.name)));
    }
    let mut p = serde_json::Map::new();
    if let Some(name) = preset {
        let pr = d.presets.iter().find(|x| x.name.eq_ignore_ascii_case(&name)).ok_or_else(|| anyhow::anyhow!("no preset {name:?}"))?;
        if let Some(o) = pr.params.as_object() {
            p.extend(o.clone());
        }
    }
    if let Some(f) = params {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f)?)?;
        p.extend(v.as_object().cloned().ok_or_else(|| anyhow::anyhow!("{} isn't a JSON object", f.display()))?);
    }
    p.extend(parse_set(&d, &set)?);
    // Passed through as given (the tool validates: bad params exit 2), over the defaults.
    let mut full = d.defaults();
    full.extend(p);
    let cancel = runner::Cancel::new();
    let c2 = cancel.clone();
    ctrlc_like(move || c2.cancel());
    let a = runner::RunArgs { inputs, params: full, preview, out };
    let rep = tools::run_and_record(
        &t,
        &d,
        &a,
        &mut |e| {
            if json {
                println!("{}", serde_json::to_string(e).unwrap_or_default());
                std::io::stdout().flush().ok();
            } else {
                match e {
                    Event::Result { .. } => {
                        for o in e.made().map(|m| m.outputs).unwrap_or_default() {
                            println!("{o}");
                        }
                    }
                    Event::Error { input, message, .. } => eprintln!("{}: {message}", input.as_deref().unwrap_or(&t.id)),
                    Event::Progress { input: Some(i), stage, .. } => eprintln!("{} {}", stage.as_deref().unwrap_or(""), i),
                    _ => {}
                }
            }
        },
        &cancel,
    )?;
    let code = match rep.exit() {
        tools::contract::Exit::Ok => 0,
        tools::contract::Exit::SomeFailed => 1,
        tools::contract::Exit::BadArgs => 2,
        tools::contract::Exit::CantRun => 3,
        tools::contract::Exit::Cancelled => 130,
        tools::contract::Exit::Other(_) => 1,
    };
    if code != 0 {
        if !json && let Some(p) = rep.problem() {
            eprintln!("{p}");
        }
        std::process::exit(code);
    }
    Ok(())
}

/// Ctrl-C (and SIGTERM) asks the tool to stop instead of killing shotseer first.
pub(crate) fn ctrlc_like(f: impl Fn() + Send + 'static) {
    #[cfg(unix)]
    {
        static FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        extern "C" fn on(_: libc::c_int) {
            FLAG.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        // SAFETY: the handler only stores to an atomic (async-signal-safe); signal() is given a valid fn pointer.
        unsafe {
            let h = on as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::signal(libc::SIGINT, h);
            libc::signal(libc::SIGTERM, h);
        }
        std::thread::spawn(move || {
            loop {
                if FLAG.load(std::sync::atomic::Ordering::SeqCst) {
                    f();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
    }
    #[cfg(not(unix))]
    {
        // Windows: Ctrl-C/Ctrl-Break reach the tool's console group directly; nothing to forward.
        let _ = f;
    }
}

pub fn check(tool: &str) -> Result<()> {
    let json = out::json();
    let t = find(tool)?;
    let scratch = std::env::temp_dir().join(format!("shotseer-tool-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let r = tools::check::check(&t, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    if json {
        out::emit("tools check", &CheckOut { check: serde_json::to_value(&r)? })?;
    } else {
        println!("{} {}", r.tool, r.version.as_deref().unwrap_or(""));
        for s in &r.steps {
            println!(
                "  {} {}{}",
                if s.ok { "ok  " } else { "FAIL" },
                s.name,
                if s.detail.is_empty() { String::new() } else { format!(": {}", s.detail) }
            );
        }
        println!("{}", if r.ok { "Conforms to the tool contract." } else { "Does not conform." });
    }
    if !r.ok {
        return Err(fail(Code::Failed, "the tool doesn't conform to the contract (see the steps)"));
    }
    Ok(())
}

pub fn fake(args: Vec<String>) -> Result<()> {
    std::process::exit(tools::fake::main(&args));
}
