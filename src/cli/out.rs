//! The command line's contract with scripts and agents (docs/cli/json.md, ADR 0019 "a good CLI
//! instead of an MCP server"):
//!
//! - `--json` on every command: stdout carries exactly one JSON object (`{"schema": 1, "command":
//!   "…", …}`), or for commands that run until stopped one object per line (`"event"`); what a
//!   person would read goes to stderr instead.
//! - Errors: a sentence on stderr, or with `--json` one object `{"schema": 1, "error": {"code",
//!   "message", "hint", "exit"}}` with a stable [`Code`].
//! - Exit codes ([`Exit`]): 0 done, 1 failed (some or all of it), 2 usage, 3 can't run here,
//!   4 refused (it would have to ask), 130 cancelled; the tool contract's numbers where they overlap.
//! - Never a prompt on stdout, never a prompt without a terminal ([`confirm`]); progress redraws only
//!   on a terminal, on stderr ([`progress`]).

use schemars::JsonSchema;
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// The version of every JSON shape the CLI prints; bumped when one changes incompatibly.
pub const SCHEMA: u32 = 1;

static JSON: AtomicBool = AtomicBool::new(false);
static PROGRESS_SHOWN: AtomicBool = AtomicBool::new(false);

pub fn set_json(on: bool) {
    JSON.store(on, Ordering::Relaxed);
}

/// `--json` was given: stdout is for the JSON document only.
pub fn json() -> bool {
    JSON.load(Ordering::Relaxed)
}

/// What a person reads: stdout normally, stderr under `--json` (stdout is the document then).
macro_rules! say {
    ($($t:tt)*) => {
        if $crate::cli::out::json() { eprintln!($($t)*) } else { println!($($t)*) }
    };
}
pub(crate) use say;

/// How a command ended, as its exit status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    Ok,
    Failed,
    Usage,
    CantRun,
    Refused,
    Cancelled,
}

impl Exit {
    pub const ALL: [Exit; 6] = [Exit::Ok, Exit::Failed, Exit::Usage, Exit::CantRun, Exit::Refused, Exit::Cancelled];

    pub fn code(self) -> i32 {
        match self {
            Exit::Ok => 0,
            Exit::Failed => 1,
            Exit::Usage => 2,
            Exit::CantRun => 3,
            Exit::Refused => 4,
            Exit::Cancelled => 130,
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Exit::Ok => "Done: everything asked for happened (including \"nothing new to do\").",
            Exit::Failed => "Failed, in part or in whole: the JSON (or the lines above) says which items; re-running retries just those.",
            Exit::Usage => {
                "Usage: unknown arguments, bad values, or a setting the command needs is missing (e.g. no library). Nothing changed."
            }
            Exit::CantRun => {
                "Can't run here: something outside the arguments is missing or in the way (no card, no models, Lightroom has the catalog open, not signed in, no space). Nothing changed."
            }
            Exit::Refused => {
                "Refused: the command would have to ask (no terminal, or --json) and --yes wasn't given, or you answered no. Nothing changed."
            }
            Exit::Cancelled => "Cancelled (Ctrl+C / SIGTERM): what finished is kept, the rest can be run again.",
        }
    }
}

/// Defines [`Code`]: each stable error code, its exit status and what it means (docs/cli/json.md).
macro_rules! codes {
    ($($v:ident => $exit:ident, $s:literal, $doc:literal;)*) => {
        /// A stable error code scripts can branch on (`error.code` in the JSON).
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Code { $($v,)* }
        impl Code {
            pub const ALL: &[Code] = &[$(Code::$v,)*];
            pub fn as_str(self) -> &'static str { match self { $(Code::$v => $s,)* } }
            pub fn exit(self) -> Exit { match self { $(Code::$v => Exit::$exit,)* } }
            pub fn meaning(self) -> &'static str { match self { $(Code::$v => $doc,)* } }
        }
    };
}

codes! {
    Usage => Usage, "usage", "The arguments don't parse or don't make sense together (see --help).";
    NoLibrary => Usage, "no_library", "No library was given and none is set: pass --library/--photos, or choose one in Shotseer ▸ Settings.";
    NotALibrary => Usage, "not_a_library", "The folder isn't a Shotseer library (no .shotseer folder), or isn't plugged in.";
    NotFound => Usage, "not_found", "A file, collection, person, tool or job named in the arguments doesn't exist.";
    NoCard => CantRun, "no_card", "No camera card is inserted (or several are, and none was named).";
    NoSpace => CantRun, "no_space", "Not enough free space on the destination.";
    NoHardware => CantRun, "no_hardware", "A tool can't run on this machine (missing hardware or model; the message says which).";
    NoModels => CantRun, "no_models", "The local AI models (or another component the command needs) aren't installed: shotseer components --install.";
    CatalogOpen => CantRun, "catalog_open", "Lightroom has the catalog open (a .lrcat.lock beside it) and the command would change it: quit Lightroom, then run it again.";
    NotInstalled => CantRun, "not_installed", "The app the command hands photos to (Lightroom Classic, LightCraft) isn't installed here: shotseer editors lists what is.";
    NotSignedIn => CantRun, "not_signed_in", "Not signed in to the site, or the site refused the sign-in.";
    Unreachable => CantRun, "unreachable", "A computer or site the command needs isn't reachable.";
    NeedsConfirmation => Refused, "needs_confirmation", "The command would ask before changing things and can't (no terminal, or --json): pass --yes.";
    Declined => Refused, "declined", "You answered no.";
    PartlyFailed => Failed, "partly_failed", "Some items failed; the rest were done. The output lists which (re-running retries just those).";
    Failed => Failed, "failed", "The command failed; the message says why.";
    Cancelled => Cancelled, "cancelled", "Stopped by Ctrl+C or SIGTERM.";
}

/// An error a script can branch on: carries its [`Code`] (and so its exit status) through `anyhow`.
#[derive(Debug)]
pub struct Fail {
    pub code: Code,
    pub message: String,
    pub hint: Option<String>,
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Fail {}

pub fn fail(code: Code, message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Fail { code, message: message.into(), hint: None })
}

pub fn fail_hint(code: Code, message: impl Into<String>, hint: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Fail { code, message: message.into(), hint: Some(hint.into()) })
}

/// The error object printed on stderr under `--json`.
#[derive(Serialize, JsonSchema)]
pub struct ErrorOut {
    pub schema: u32,
    pub error: ErrorBody,
}

#[derive(Serialize, JsonSchema)]
pub struct ErrorBody {
    /// One of the codes in the table below; stable across versions.
    pub code: String,
    /// The sentence a person would read.
    pub message: String,
    /// What to do about it, when there's something to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The process's exit status.
    pub exit: i32,
}

/// Report an error the way the contract says and return the exit status.
pub fn report(e: &anyhow::Error) -> i32 {
    end_progress();
    let (code, message, hint) = match e.chain().find_map(|c| c.downcast_ref::<Fail>()) {
        Some(f) => {
            // The outer context (if any) leads; the Fail's own sentence is in it.
            (f.code, if e.downcast_ref::<Fail>().is_some() { f.message.clone() } else { format!("{e:#}") }, f.hint.clone())
        }
        None => (Code::Failed, format!("{e:#}"), None),
    };
    let exit = code.exit().code();
    if json() {
        let o = ErrorOut { schema: SCHEMA, error: ErrorBody { code: code.as_str().into(), message, hint, exit } };
        eprintln!("{}", serde_json::to_string(&o).unwrap_or_default());
    } else {
        eprintln!("error: {message}");
        if let Some(h) = hint {
            eprintln!("  {h}");
        }
    }
    exit
}

/// Print a command's result: one object with `schema` and `command` first (stdout).
pub fn emit<T: Serialize>(command: &str, v: &T) -> anyhow::Result<()> {
    let mut m = serde_json::Map::new();
    m.insert("schema".into(), SCHEMA.into());
    m.insert("command".into(), command.into());
    match serde_json::to_value(v)? {
        serde_json::Value::Object(o) => m.extend(o),
        other => {
            m.insert("result".into(), other);
        }
    }
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", serde_json::to_string_pretty(&serde_json::Value::Object(m))?)?;
    Ok(())
}

/// One line of a stream (commands that run until stopped): `{"schema": 1, "event": "…", …}`.
pub fn event<T: Serialize>(event: &str, v: &T) {
    let mut m = serde_json::Map::new();
    m.insert("schema".into(), SCHEMA.into());
    m.insert("event".into(), event.into());
    if let Ok(serde_json::Value::Object(o)) = serde_json::to_value(v) {
        m.extend(o);
    }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", serde_json::Value::Object(m));
    let _ = out.flush();
}

/// A progress line, redrawn in place: only on a terminal, and only on stderr (logs and pipes get
/// none; the final result says what happened).
pub fn progress(line: &str) {
    if json() || !std::io::stderr().is_terminal() {
        return;
    }
    PROGRESS_SHOWN.store(true, Ordering::Relaxed);
    eprint!("\r{line}   ");
    std::io::stderr().flush().ok();
}

/// End a progress line (so the next line starts on its own).
pub fn end_progress() {
    if PROGRESS_SHOWN.swap(false, Ordering::Relaxed) {
        eprintln!();
    }
}

/// Is there a person at the keyboard to answer? Never under `--json`.
pub fn can_ask() -> bool {
    !json() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Ask before changing things. `yes` (`--yes`) skips it; without a terminal (or under `--json`) it
/// never asks and refuses instead (exit 4); "no" refuses too. The question goes to stderr.
pub fn confirm(question: &str, yes: bool) -> anyhow::Result<()> {
    if yes {
        return Ok(());
    }
    if !can_ask() {
        return Err(fail_hint(
            Code::NeedsConfirmation,
            format!("{question} Not asked: no terminal to answer on."),
            "Pass --yes to go ahead.",
        ));
    }
    end_progress();
    eprint!("{question} [y/N] ");
    std::io::stderr().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    if matches!(s.trim().to_lowercase().as_str(), "y" | "yes") { Ok(()) } else { Err(fail(Code::Declined, "Nothing changed.")) }
}

/// Ask for a line of text on a terminal (stderr prompt); `None` without one or when left blank.
pub fn ask_line(question: &str) -> Option<String> {
    if !can_ask() {
        return None;
    }
    eprint!("{question} ");
    std::io::stderr().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_snake_case_and_exit_non_zero() {
        let mut seen = std::collections::HashSet::new();
        for c in Code::ALL {
            assert!(seen.insert(c.as_str()), "{} twice", c.as_str());
            assert!(c.as_str().chars().all(|ch| ch.is_ascii_lowercase() || ch == '_'), "{}", c.as_str());
            assert_ne!(c.exit(), Exit::Ok, "{} is an error", c.as_str());
        }
        // The tool contract's numbers where they overlap (docs/tools/contract.md §2).
        assert_eq!([Exit::Ok, Exit::Failed, Exit::Usage, Exit::CantRun, Exit::Cancelled].map(Exit::code), [0, 1, 2, 3, 130]);
    }

    #[test]
    fn a_fail_keeps_its_code_through_context() {
        use anyhow::Context;
        let e: anyhow::Result<()> = Err(fail(Code::NoLibrary, "no library"));
        let e = e.context("importing").unwrap_err();
        let f = e.chain().find_map(|c| c.downcast_ref::<Fail>()).unwrap();
        assert_eq!(f.code, Code::NoLibrary);
    }
}
