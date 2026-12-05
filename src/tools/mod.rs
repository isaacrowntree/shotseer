//! External tools behind one contract (ADR 0021, docs/tools/contract.md): clean-backdrop and the
//! owner's other tools stay standalone programs; Shotseer finds them, reads `describe`, builds a
//! panel from the parameter schema, runs them over a selection ([`runner`]) and records which
//! outputs came from which photo ([`outputs`]). `shotseer tools check` is the conformance test
//! ([`check`]). Python tools install through the `uv` component, pinned to a git revision
//! ([`install`]).
//!
//! Where tools come from, in order: the ones Shotseer installed (components folder), the known
//! ones found on PATH (a user's own `uv tool install`), and under a test, `SHOTSEER_TEST_TOOLS`
//! (a JSON list of `{ "id", "command": [...] }`). Any command can also be given by path.

pub mod check;
pub mod contract;
pub mod fake;
pub mod install;
pub mod jpeg;
pub mod outputs;
pub mod runner;
pub mod schema;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A tool Shotseer knows how to install: its repository and the revision this Shotseer was tested with.
#[derive(Debug, Clone, Copy)]
pub struct Known {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    /// What it takes (its `describe`'s `inputs.kinds`), so the panel offers it before it's installed.
    pub kinds: &'static [&'static str],
    /// The console command it installs.
    pub exe: &'static str,
    /// `git+…` source for uv.
    pub repo: &'static str,
    /// The pinned revision (a commit).
    pub rev: &'static str,
    /// Extra to ask for on a PC with an NVIDIA GPU (CUDA from PyPI).
    pub nvidia_extra: Option<&'static str>,
    pub python: &'static str,
    /// Rough download size: the tool and its Python packages, then its models.
    pub size: u64,
    pub model_size: u64,
}

/// The tools Shotseer offers to install.
pub const KNOWN: &[Known] = &[
    Known {
        id: "clean-backdrop",
        name: "Clean backdrop",
        summary: "Removes shadows, seams and marks from studio backdrops while keeping the subject.",
        kinds: &["photo"],
        exe: "clean-backdrop",
        repo: "https://github.com/isaacrowntree/clean-backdrop",
        // clean-backdrop main: contract v1, Mac route, localhost-only web UI.
        rev: "b00f9560d1c0ad411bb8e87e128671a5fc4bfd2c",
        nvidia_extra: Some("cuda"),
        python: "3.12",
        size: 250_000_000,
        model_size: 972_666_916,
    },
    Known {
        id: "focalcut",
        name: "focalcut",
        summary: "Editor timelines (Premiere, Resolve, Final Cut Pro, Media Composer) from picked clips, and per-subject clips from event video.",
        kinds: &["clip"],
        exe: "focalcut",
        repo: "https://github.com/isaacrowntree/focalcut",
        // focalcut branch shotseer-contract (contract v1), not pushed yet: bump to the pushed commit.
        rev: "6e65078219aeeaddd2b573af2a086b1112a43d03",
        // Subject clips (SAM 3) need torch + transformers; timelines need neither.
        nvidia_extra: Some("sam"),
        python: "3.12",
        size: 80_000_000,
        // SAM 3 (gated, ~3.4 GB) is only for subject clips and only with the sam extra.
        model_size: 0,
    },
];

pub fn known(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.id == id)
}

/// Where a tool came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase", rename = "ToolSource")]
pub enum Source {
    /// Installed by Shotseer into its components folder.
    Installed,
    /// Found on PATH.
    Path,
    /// Named by a path or a test list.
    Given,
}

/// A runnable tool: the command line that starts it (program and any leading arguments).
#[derive(Debug, Clone)]
pub struct Tool {
    pub id: String,
    pub command: Vec<PathBuf>,
    pub env: Vec<(String, String)>,
    pub source: Source,
}

impl Tool {
    pub fn display(&self) -> String {
        self.command.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" ")
    }
}

#[derive(Deserialize)]
struct TestTool {
    id: String,
    command: Vec<PathBuf>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
}

/// `SHOTSEER_TEST_TOOLS`: tools for a test, never the real ones.
fn test_tools() -> Option<Vec<Tool>> {
    let p = std::env::var_os("SHOTSEER_TEST_TOOLS")?;
    let list: Vec<TestTool> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    Some(list.into_iter().map(|t| Tool { id: t.id, command: t.command, env: t.env.into_iter().collect(), source: Source::Given }).collect())
}

/// Every tool that can run here now.
pub fn available() -> Vec<Tool> {
    if let Some(t) = test_tools() {
        return t;
    }
    let mut out = vec![];
    for k in KNOWN {
        if let Some(exe) = install::installed_exe(k) {
            out.push(Tool { id: k.id.into(), command: vec![exe], env: vec![], source: Source::Installed });
        } else if let Some(exe) = crate::components::which(k.exe) {
            out.push(Tool { id: k.id.into(), command: vec![exe], env: vec![], source: Source::Path });
        }
    }
    out
}

/// A tool by id (installed, on PATH or listed for a test) or by the path of its program.
pub fn find(spec: &str) -> Option<Tool> {
    if let Some(t) = available().into_iter().find(|t| t.id == spec) {
        return Some(t);
    }
    let p = Path::new(spec);
    (p.components().count() > 1 || p.is_file()).then(|| Tool {
        id: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| spec.to_string()),
        command: vec![p.to_path_buf()],
        env: vec![],
        source: Source::Given,
    })
}

/// Run `tool` over photos or clips and record each output against its originals (when they're in a
/// library), with the tool's version and the parameters used. Outputs that aren't photos (a clip, a
/// timeline, a .cube) are recorded the same way; an output made from several inputs names them all.
pub fn run_and_record(
    tool: &Tool,
    d: &contract::Describe,
    a: &runner::RunArgs,
    on_event: &mut dyn FnMut(&contract::Event),
    cancel: &runner::Cancel,
) -> anyhow::Result<runner::Report> {
    let rep = runner::run(tool, a, on_event, cancel, runner::Limits::default())?;
    if !a.preview {
        for m in rep.made() {
            let originals: Vec<PathBuf> = m.inputs.iter().map(PathBuf::from).collect();
            for output in &m.outputs {
                let o = PathBuf::from(output);
                if let Some(i) = originals.iter().find(|i| runner::same_file(i, &o)) {
                    tracing::warn!("{}: wrote over its input {}", tool.id, i.display());
                    continue;
                }
                if let Some(lib) = crate::library::root_of(&originals[0])
                    && o.starts_with(&lib)
                    && let Err(e) = outputs::record_many(&lib, &o, &originals, &d.id, &d.version, &a.params)
                {
                    tracing::warn!("recording {output}: {e:#}");
                }
            }
        }
    }
    Ok(rep)
}
