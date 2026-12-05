//! Tools (ADR 0021): the panel's list (from each tool's `describe`), before/after previews, runs
//! over the selection (photos or clips) with progress and cancel, installing a known tool, and what
//! tools made from a photo or clip. The work is `shotseer::tools`; outputs (photos, clips, timelines,
//! .cube files) are recorded against their originals there.

use crate::prelude::*;
use shotseer::tools::contract::{Describe, Event, Hardware, Made, Param};
use shotseer::tools::runner::{self, Cancel, RunArgs};
use shotseer::tools::{self as t, Source, Tool};

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! tools_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            tools::tools_list,
            tools::tool_preview,
            tools::tool_run,
            tools::tool_cancel,
            tools::tool_install,
            tools::tool_made_from,
        ] $($rest)*)
    };
}
pub(crate) use tools_commands;

/// A preset: its name and its parameters as JSON text.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct ToolPresetInfo {
    pub name: String,
    pub params: String,
}

/// What the Tools panel shows for one tool.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct ToolInfo {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub version: Option<String>,
    /// None: known but not installed (the panel offers Install).
    pub source: Option<Source>,
    pub controls: Vec<Param>,
    /// Every parameter's default, as JSON text.
    pub defaults: String,
    pub presets: Vec<ToolPresetInfo>,
    pub preview: bool,
    /// What it takes: "photo", "clip", "folder" (contract §1 `inputs.kinds`).
    pub kinds: Vec<String>,
    /// File extensions it takes (lower case; empty: any of its kinds).
    pub formats: Vec<String>,
    pub hardware: Hardware,
    /// Why it can't run on this computer (from `hardware`), if it can't.
    pub cant_run_here: Option<String>,
    /// Bytes to download before it can run: the tool (if not installed) and missing models.
    pub download: u64,
    /// Its `describe` failed: the reason.
    pub problem: Option<String>,
}

/// Progress of a run (or an install) for the panel.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct ToolProgress {
    pub tool: String,
    pub done: u32,
    pub total: u32,
    pub stage: String,
    pub input: Option<String>,
    pub bytes: Option<f64>,
    pub total_bytes: Option<f64>,
}

/// How a run (or an install) ended.
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct ToolDone {
    pub tool: String,
    pub ok: u32,
    pub failed: u32,
    pub cancelled: bool,
    /// Each result: the inputs it covers and the files it made (photos, clips, a timeline…).
    pub made: Vec<Made>,
    /// What went wrong, in a sentence.
    pub problem: Option<String>,
    pub install: bool,
}

/// The tools found at the last `tools_list`, with their descriptions.
static TOOLS: Mutex<Vec<(Tool, Describe)>> = Mutex::new(vec![]);
/// The run (or install) in progress, to cancel.
static RUNNING: Mutex<Option<Cancel>> = Mutex::new(None);

fn info_of(tool: Option<&Tool>, d: Option<&Describe>, problem: Option<String>, k: Option<&t::Known>) -> ToolInfo {
    let missing: u64 = d.map(|d| d.models.iter().filter(|m| !m.present).map(|m| m.bytes).sum()).unwrap_or(0);
    ToolInfo {
        // The listing's id (what runs are asked for by), else the tool's own.
        id: tool.map(|t| t.id.clone()).or(d.map(|d| d.id.clone())).or(k.map(|k| k.id.to_string())).unwrap_or_default(),
        name: d.map(|d| d.name.clone()).or(k.map(|k| k.name.to_string())).unwrap_or_else(|| tool.map(|t| t.id.clone()).unwrap_or_default()),
        summary: d.map(|d| d.summary.clone()).or(k.map(|k| k.summary.to_string())).unwrap_or_default(),
        version: d.map(|d| d.version.clone()),
        source: tool.map(|t| t.source),
        controls: d.map(Describe::controls).unwrap_or_default(),
        defaults: d.map(|d| serde_json::Value::Object(d.defaults()).to_string()).unwrap_or_else(|| "{}".into()),
        presets: d
            .map(|d| d.presets.iter().map(|p| ToolPresetInfo { name: p.name.clone(), params: p.params.to_string() }).collect())
            .unwrap_or_default(),
        preview: d.is_some_and(|d| d.preview.supported),
        kinds: d
            .map(|d| d.inputs.kinds.clone())
            .or(k.map(|k| k.kinds.iter().map(|x| x.to_string()).collect()))
            .unwrap_or_else(|| vec!["photo".into()]),
        formats: d.map(|d| d.inputs.formats.clone()).unwrap_or_default(),
        hardware: d.map(|d| d.hardware.clone()).unwrap_or_default(),
        cant_run_here: d.and_then(Describe::cant_run_here),
        download: if tool.is_none() { k.map_or(0, |k| k.size + k.model_size) } else { missing },
        problem,
    }
}

/// Every tool that can run here (described), then the known ones that aren't installed.
#[tauri::command]
#[specta::specta]
pub(crate) async fn tools_list() -> Res<Vec<ToolInfo>> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut out = vec![];
        let mut found = vec![];
        let avail = t::available();
        for tool in &avail {
            match runner::describe(tool) {
                Ok((d, _)) => {
                    out.push(info_of(Some(tool), Some(&d), None, t::known(&tool.id)));
                    found.push((tool.clone(), d));
                }
                Err(e) => out.push(info_of(Some(tool), None, Some(err(e).to_string()), t::known(&tool.id))),
            }
        }
        // Known tools not here (never under a test: tests list their own).
        if std::env::var_os("SHOTSEER_TEST_TOOLS").is_none() {
            for k in t::KNOWN.iter().filter(|k| !avail.iter().any(|a| a.id == k.id)) {
                out.push(info_of(None, None, None, Some(k)));
            }
        }
        *TOOLS.lock().unwrap_or_else(|p| p.into_inner()) = found;
        Ok(out)
    })
    .await
    .map_err(err)?
}

fn lookup(id: &str) -> Res<(Tool, Describe)> {
    TOOLS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|(t, _)| t.id == id)
        .cloned()
        .ok_or_else(|| Problem::said(format!("{id} isn't available")))
}

fn params_of(d: &Describe, json: &str) -> serde_json::Map<String, serde_json::Value> {
    let given = serde_json::from_str::<serde_json::Value>(json).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    shotseer::tools::contract::clean_params(d, &given)
}

/// A before/after preview of one photo with these parameters, as a data URL.
#[tauri::command]
#[specta::specta]
pub(crate) async fn tool_preview(tool: String, path: String, params: String) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (tl, d) = lookup(&tool)?;
        if let Some(why) = d.cant_run_here() {
            return Err(why.into());
        }
        let local = local_path(&path).ok_or("Not a local file.")?;
        let a = RunArgs { inputs: vec![local], params: params_of(&d, &params), preview: true, out: None };
        let rep = runner::run(&tl, &a, &mut |_| {}, &Cancel::new(), runner::Limits::default()).map_err(err)?;
        let Some((_, out)) = rep.results().into_iter().next() else {
            return Err(Problem::said(rep.problem().unwrap_or_else(|| "The tool made no preview.".into())));
        };
        let bytes = std::fs::read(&out).map_err(err);
        let _ = std::fs::remove_file(&out);
        let mime = if out.to_lowercase().ends_with(".png") { "image/png" } else { "image/jpeg" };
        use base64::Engine as _;
        Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes?)))
    })
    .await
    .map_err(err)?
}

/// Run a tool over photos or clips in the background: `tool-progress` as it goes, `tool-done` at the end.
#[tauri::command]
#[specta::specta]
pub(crate) fn tool_run(app: AppHandle, tool: String, paths: Vec<String>, params: String) -> Res<()> {
    let (tl, d) = lookup(&tool)?;
    if let Some(why) = d.cant_run_here() {
        return Err(why.into());
    }
    let inputs: Vec<PathBuf> = paths.iter().filter_map(|p| local_path(p)).collect();
    if inputs.is_empty() {
        return Err("Nothing selected that this tool takes.".into());
    }
    let cancel = {
        let mut r = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        if r.is_some() {
            return Err("A tool is already running.".into());
        }
        let c = Cancel::new();
        *r = Some(c.clone());
        c
    };
    let a = RunArgs { inputs, params: params_of(&d, &params), preview: false, out: None };
    std::thread::spawn(move || {
        let total = a.inputs.len() as u32;
        let mut done = 0u32;
        let res = t::run_and_record(
            &tl,
            &d,
            &a,
            &mut |e| {
                let p = match e {
                    Event::Progress { input, stage, bytes, total_bytes, .. } => Some(ToolProgress {
                        tool: tool.clone(),
                        done,
                        total,
                        stage: stage.clone().unwrap_or_default(),
                        input: input.clone(),
                        bytes: bytes.map(|b| b as f64),
                        total_bytes: total_bytes.map(|b| b as f64),
                    }),
                    Event::Result { input, inputs, .. } => {
                        done += inputs.len().max(1) as u32;
                        Some(ToolProgress {
                            tool: tool.clone(),
                            done: done.min(total),
                            total,
                            stage: String::new(),
                            input: Some(input.clone()),
                            bytes: None,
                            total_bytes: None,
                        })
                    }
                    Event::Error { input: Some(input), .. } => {
                        done += 1;
                        Some(ToolProgress {
                            tool: tool.clone(),
                            done,
                            total,
                            stage: String::new(),
                            input: Some(input.clone()),
                            bytes: None,
                            total_bytes: None,
                        })
                    }
                    _ => None,
                };
                if let Some(p) = p {
                    let _ = ToolProgressEvent(p).emit(&app);
                }
            },
            &cancel,
        );
        *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let done = match res {
            Ok(rep) => ToolDone {
                tool: tool.clone(),
                ok: rep.covered().len() as u32,
                failed: rep.errors().iter().filter(|e| e.0.is_some()).count() as u32,
                cancelled: rep.cancelled,
                made: rep.made(),
                problem: rep.problem(),
                install: false,
            },
            Err(e) => ToolDone {
                tool: tool.clone(),
                ok: 0,
                failed: total,
                cancelled: false,
                made: vec![],
                problem: Some(err(e).to_string()),
                install: false,
            },
        };
        let _ = ToolDoneEvent(done).emit(&app);
    });
    Ok(())
}

/// Stop the run (or install) in progress: the tool finishes or drops the current photo.
#[tauri::command]
#[specta::specta]
pub(crate) fn tool_cancel() {
    if let Some(c) = RUNNING.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        c.cancel();
    }
}

/// Install a known tool (uv, the tool at its pinned revision, then its models) in the background.
#[tauri::command]
#[specta::specta]
pub(crate) fn tool_install(app: AppHandle, tool: String) -> Res<()> {
    let k = t::known(&tool).ok_or_else(|| Problem::said(format!("Shotseer doesn't know a tool called {tool}")))?;
    let cancel = {
        let mut r = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        if r.is_some() {
            return Err("A tool is already running.".into());
        }
        let c = Cancel::new();
        *r = Some(c.clone());
        c
    };
    std::thread::spawn(move || {
        let say = |stage: String, bytes: Option<u64>, total: Option<u64>| {
            let _ = ToolProgressEvent(ToolProgress {
                tool: tool.clone(),
                done: 0,
                total: 1,
                stage,
                input: None,
                bytes: bytes.map(|b| b as f64),
                total_bytes: total.map(|b| b as f64),
            })
            .emit(&app);
        };
        let r = t::install::install(k, None, &cancel, &mut |l| say(l.to_string(), None, None)).and_then(|tl| {
            let rep = runner::prepare(
                &tl,
                &mut |e| {
                    if let Event::Progress { stage, bytes, total_bytes, .. } = e {
                        say(stage.clone().unwrap_or_else(|| "Preparing".into()), *bytes, *total_bytes);
                    }
                },
                &cancel,
            )?;
            match rep.problem() {
                Some(p) => Err(anyhow::anyhow!(p)),
                None => Ok(()),
            }
        });
        *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let _ = ToolDoneEvent(ToolDone {
            tool: tool.clone(),
            ok: r.is_ok() as u32,
            failed: r.is_err() as u32,
            cancelled: cancel.is_cancelled(),
            made: vec![],
            problem: r.err().map(|e| err(e).to_string()),
            install: true,
        })
        .emit(&app);
    });
    Ok(())
}

/// A file a tool made from a photo or clip (recorded in the library's `tool-outputs.tsv`).
#[derive(Clone, Serialize, specta::Type)]
pub(crate) struct ToolOutputInfo {
    /// Its path (absolute; it may have been deleted since).
    pub path: String,
    pub name: String,
    pub tool: String,
    pub version: String,
    /// When it was made (RFC 3339).
    pub at: String,
    /// It's still there.
    pub exists: bool,
    /// How many originals it was made from (a timeline of 5 clips: 5).
    pub originals: u32,
}

/// What tools made from this photo or clip, newest first: photos and clips (also shown in its
/// stack) and files that aren't (a timeline, a .cube).
#[tauri::command]
#[specta::specta]
pub(crate) async fn tool_made_from(path: String) -> Res<Vec<ToolOutputInfo>> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(p) = local_path(&path) else { return Ok(vec![]) };
        let Some(lib) = shotseer::library::root_of(&p) else { return Ok(vec![]) };
        let Some(rel) = shotseer::relpath::RelPath::from_abs(&lib, &p) else { return Ok(vec![]) };
        let mut out: Vec<ToolOutputInfo> = t::outputs::made_from(&lib, rel.as_str())
            .into_iter()
            .map(|l| {
                let abs = shotseer::relpath::RelPath::parse(&l.output).map(|r| r.to_abs(&lib)).unwrap_or_else(|_| lib.join(&l.output));
                ToolOutputInfo {
                    name: abs.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                    exists: abs.exists(),
                    path: abs.display().to_string(),
                    tool: l.tool.clone(),
                    version: l.version.clone(),
                    at: l.at.clone(),
                    originals: l.originals().count() as u32,
                }
            })
            .collect();
        out.sort_by(|a, b| b.at.cmp(&a.at).then(a.name.cmp(&b.name)));
        Ok(out)
    })
    .await
    .map_err(err)?
}
