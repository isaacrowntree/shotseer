//! Every command's place in the CLI contract (`cli::out`): the shape of its `--json` output (as JSON
//! Schema, from the output types themselves), whether it's one document or a stream of lines, and
//! whether it writes (then it takes `--dry-run`, or says here why not). `cli_docs_json` checks this
//! table against the clap definitions both ways and writes docs/cli/json.md from it, so a new
//! command can't ship without its JSON shape, its dry run (or a reason) and its documentation.

use crate::cli::{
    ai, aiedit, components, cull, dust, export, find, handoff, import, lens, lightroom, looks, mobile, out, people, places, sync, tether,
    tidy, tools, watermark, xmp,
};
use schemars::{JsonSchema, Schema, schema_for};
use serde::Serialize;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One JSON object on stdout.
    Document,
    /// One JSON object per line, until stopped (or the work ends with an `end` event).
    Lines,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Writes {
    /// Reads only (caches aside).
    No,
    /// Changes files, records or settings: takes `--dry-run` (same JSON, `"dry_run": true`).
    DryRun,
    /// Changes something but has no `--dry-run`, for this reason.
    Exempt(&'static str),
}

pub struct Entry {
    pub command: &'static str,
    pub kind: Kind,
    pub writes: Writes,
    pub schema: fn() -> Schema,
}

/// The table: `"command path" => OutputType, Kind, Writes;`.
macro_rules! contract {
    ($($cmd:literal => $ty:ty, $kind:ident, $writes:expr;)*) => {
        pub fn entries() -> Vec<Entry> {
            vec![$(Entry { command: $cmd, kind: Kind::$kind, writes: $writes, schema: || schema_for!($ty) }),*]
        }
    };
}

// Shapes of the publish commands (their library types live in `shotseer::publish`).
/// `publish nexxara status`: the server and the account signed in (null: not signed in).
#[derive(Serialize, JsonSchema)]
pub struct PublishStatus {
    pub server: String,
    /// `{ "email", "name", "stored": "keychain" | "file" }` or null.
    pub account: Option<serde_json::Value>,
}
/// `publish nexxara signout`.
#[derive(Serialize, JsonSchema)]
pub struct PublishSignout {
    pub server: String,
    pub signed_out: bool,
}
/// `publish nexxara destinations`: the galleries you may upload to, and the companies you may
/// create galleries in (`create-edition --company`).
#[derive(Serialize, JsonSchema)]
pub struct PublishDestinations {
    /// `{ "id", "group", "subgroup", "name", "date", "protected" }` each.
    pub destinations: Vec<serde_json::Value>,
    /// `{ "id" (null: no company, an event of your own), "name" }` each.
    pub companies: Vec<shotseer::publish::Company>,
}
/// `publish nexxara jobs`: uploads that didn't finish.
#[derive(Serialize, JsonSchema)]
pub struct PublishJobs {
    pub jobs: Vec<serde_json::Value>,
}
/// `publish nexxara signin` lines: `code` (`userCode`, `verificationUri`, `verificationUriComplete`,
/// `expiresIn`), then `signed_in` (`account`).
#[derive(Serialize, JsonSchema)]
pub struct PublishSigninEvent {
    pub event: String,
    #[serde(rename = "userCode")]
    pub user_code: Option<String>,
    #[serde(rename = "verificationUriComplete")]
    pub verification_uri_complete: Option<String>,
    pub account: Option<serde_json::Value>,
}
/// `publish nexxara upload` lines: `plan` (with `--replace` or `--dry-run`: `plan`, the gallery's
/// photos matched to yours, each new, replace or skip, and their counts; with `--dry-run` the only
/// line), `progress` (`progress`: done, total, failed, stage…) then `end` (`report`: sent,
/// replaced, duplicates, failed, results per photo, job id, url).
#[derive(Serialize, JsonSchema)]
pub struct PublishUploadEvent {
    pub event: String,
    pub plan: Option<crate::cli::publish::PublishPlan>,
    pub progress: Option<serde_json::Value>,
    pub report: Option<serde_json::Value>,
}
/// `tools run` lines: the tool contract's own events, passed through as the tool prints them
/// (docs/tools/contract.md §2: `start`, `progress`, `result`, `error`, `end`).
#[derive(Serialize, JsonSchema)]
pub struct ToolEvent {
    pub event: String,
}

const DERIVED: Writes =
    Writes::Exempt("rebuilds derived data only (the AI index and taste model, faces found): safe to run again any time");

contract! {
    "import" => import::ImportOut, Document, Writes::DryRun;
    "organize" => import::ImportOut, Document, Writes::DryRun;
    "merge" => tidy::MergeOut, Document, Writes::DryRun;
    "cull" => cull::CullOut, Document, Writes::No;
    "coverage" => cull::CoverageOut, Document, Writes::DryRun;
    "stack" => cull::StackChangeOut, Document, Writes::DryRun;
    "unstack" => cull::UnstackOut, Document, Writes::DryRun;
    "clocks list" => cull::ClocksOut, Document, Writes::No;
    "clocks match" => cull::ClockMatchOut, Document, Writes::DryRun;
    "clocks reset" => cull::ClockResetOut, Document, Writes::DryRun;
    "profile show" => shotseer::ml::profile::ProfileInfo, Document, Writes::No;
    "profile reset" => cull::ProfileChangeOut, Document, Writes::DryRun;
    "profile export" => cull::ProfileChangeOut, Document, Writes::DryRun;
    "profile import" => cull::ProfileChangeOut, Document, Writes::DryRun;
    "profile learn" => cull::ProfileChangeOut, Document, Writes::DryRun;
    "dust" => dust::DustOut, Document, Writes::DryRun;
    "picks" => ai::PicksOut, Document, Writes::DryRun;
    "search" => find::SearchOut, Document, Writes::No;
    "similar" => find::SimilarOut, Document, Writes::No;
    "collections list" => find::CollectionsOut, Document, Writes::No;
    "collections add" => find::CollectionChangeOut, Document, Writes::DryRun;
    "collections show" => find::ShowOut, Document, Writes::No;
    "collections remove" => find::CollectionChangeOut, Document, Writes::DryRun;
    "duplicates" => find::DuplicatesOut, Document, Writes::No;
    "stats" => shotseer::stats::Stats, Document, Writes::No;
    "catalog" => find::CatalogOut, Document, Writes::Exempt("refreshes the catalog kept off the drive and re-attaches photos moved outside Shotseer, as the app does by itself; `reattach --dry-run` previews that part");
    "reattach" => find::ReattachOut, Document, Writes::DryRun;
    "keywords" => find::KeywordsOut, Document, Writes::DryRun;
    "mark" => find::MarkOut, Document, Writes::DryRun;
    "completions" => find::CompletionsOut, Document, Writes::No;
    "index" => ai::IndexOut, Document, DERIVED;
    "exports-reorg" => tidy::ReorgOut, Document, Writes::DryRun;
    "watch" => import::WatchEvent, Lines, Writes::Exempt("imports each card as `import` does: run `import --dry-run` on the card to preview");
    "tether" => tether::TetherEvent, Lines, Writes::Exempt("receives and files the camera's shots while it runs: that's the job");
    "phone status" => tether::PhoneStatusOut, Document, Writes::No;
    "phone pair" => tether::PhonePairOut, Document, Writes::DryRun;
    "phone forget" => tether::PhoneForgetOut, Document, Writes::DryRun;
    "mobile status" => shotseer::mobile::Status, Document, Writes::No;
    "mobile on" => mobile::SwitchOut, Document, Writes::DryRun;
    "mobile off" => mobile::SwitchOut, Document, Writes::DryRun;
    "mobile pair" => mobile::PairOut, Document, Writes::DryRun;
    "mobile qr" => mobile::QrOut, Document, Writes::No;
    "mobile revoke" => mobile::RevokeOut, Document, Writes::DryRun;
    "mobile forget" => mobile::ForgetOut, Document, Writes::DryRun;
    "watermark list" => watermark::WatermarkListOut, Document, Writes::No;
    "export" => export::ExportOut, Document, Writes::DryRun;
    "watermark add" => watermark::WatermarkChangeOut, Document, Writes::DryRun;
    "watermark set" => watermark::WatermarkChangeOut, Document, Writes::DryRun;
    "watermark remove" => watermark::WatermarkRemoveOut, Document, Writes::DryRun;
    "watermark clear" => watermark::WatermarkRemoveOut, Document, Writes::DryRun;
    "segment list" => tether::SegmentsOut, Document, Writes::No;
    "segment rename" => tether::RenameOut, Document, Writes::DryRun;
    "config" => import::ConfigOut, Document, Writes::No;
    "sync status" => sync::StatusOut, Document, Writes::No;
    "sync role" => sync::RoleOut, Document, Writes::DryRun;
    "sync serve" => sync::ServeEvent, Lines, Writes::Exempt("receives travel machines' photos while it runs: that's the job");
    "sync pair" => sync::PairOut, Document, Writes::Exempt("pairing is the change asked for (it needs the code the main library shows)");
    "sync push" => sync::PushOut, Document, Writes::Exempt("only sends copies; this machine's files go only with --then (or a yes on a terminal)");
    "components" => components::ComponentsOut, Document, Writes::Exempt("without --install it changes nothing: that's the preview");
    "info" => crate::cli::info::InfoOut, Document, Writes::No;
    "lens add-profile" => lens::AddProfileOut, Document, Writes::DryRun;
    "lens profiles" => lens::ProfilesOut, Document, Writes::No;
    "lens remove-profile" => lens::RemoveProfileOut, Document, Writes::DryRun;
    "tools list" => tools::ToolsOut, Document, Writes::No;
    "tools describe" => tools::DescribeOut, Document, Writes::No;
    "tools install" => tools::InstallEvent, Lines, Writes::Exempt("installs into Shotseer's own components folder only");
    "tools run" => ToolEvent, Lines, Writes::Exempt("only writes new files next to its inputs (never changes them); --preview makes a small one in a temporary folder");
    "tools check" => tools::CheckOut, Document, Writes::No;
    "publish nexxara signin" => PublishSigninEvent, Lines, Writes::Exempt("the sign-in, kept in the keychain, is the change asked for");
    "publish nexxara signout" => PublishSignout, Document, Writes::Exempt("forgetting the sign-in is the change asked for");
    "publish nexxara status" => PublishStatus, Document, Writes::No;
    "publish nexxara destinations" => PublishDestinations, Document, Writes::No;
    "publish nexxara create-edition" => crate::cli::publish::PublishCreateEditionOut, Document, Writes::DryRun;
    "publish nexxara edition-watermark" => crate::cli::publish::PublishEditionWatermarkOut, Document, Writes::DryRun;
    "publish nexxara upload" => PublishUploadEvent, Lines, Writes::DryRun;
    "publish nexxara match" => crate::cli::publish::PublishPlan, Document, Writes::DryRun;
    "publish nexxara jobs" => PublishJobs, Document, Writes::No;
    "publish nexxara live" => crate::cli::publish::PublishLiveEvent, Lines, Writes::DryRun;
    "places status" => places::StatusOut, Document, Writes::No;
    "places lookup" => places::PlaceOut, Document, Writes::No;
    "places find" => places::PlaceOut, Document, Writes::No;
    "places list" => places::ListOut, Document, Writes::Exempt("refreshes the catalog kept off the drive, as `catalog` does; nothing in the library changes");
    "places tag" => places::TagOut, Document, Writes::DryRun;
    "people setup" => people::SetupOut, Document, Writes::DryRun;
    "people index" => people::IndexOut, Document, DERIVED;
    "people list" => people::PeopleOut, Document, Writes::No;
    "people name" => people::ChangeOut, Document, Writes::DryRun;
    "people merge" => people::ChangeOut, Document, Writes::DryRun;
    "people forget" => people::ChangeOut, Document, Writes::DryRun;
    "xmp" => xmp::XmpOut, Document, Writes::DryRun;
    "lightroom import" => lightroom::ImportOut, Document, Writes::DryRun;
    "edit" => handoff::EditOut, Document, Writes::No;
    "editors" => handoff::EditorsOut, Document, Writes::No;
    "look" => aiedit::LookOut, Document, Writes::Exempt("writes only small previews into a new temporary folder (or --out); the library isn't changed");
    "suggest-edit" => aiedit::SuggestOut, Document, Writes::DryRun;
    "looks list" => looks::LooksListOut, Document, Writes::No;
    "looks apply" => looks::LooksApplyOut, Document, Writes::DryRun;
    "looks save" => looks::LooksChangeOut, Document, Writes::DryRun;
    "looks rename" => looks::LooksChangeOut, Document, Writes::DryRun;
    "looks delete" => looks::LooksChangeOut, Document, Writes::DryRun;
    "looks favourite" => looks::LooksChangeOut, Document, Writes::DryRun;
    "render" => aiedit::RenderOut, Document, Writes::Exempt("writes only the JPEG named by --out; the library isn't changed");
    "migrate-keepouts" => aiedit::MigrateOut, Document, Writes::DryRun;
    "suggestions" => aiedit::SuggestionsOut, Document, Writes::No;
    "apply-suggestion" => aiedit::ApplyOut, Document, Writes::DryRun;
    "dismiss-suggestion" => aiedit::ApplyOut, Document, Writes::DryRun;
    "subjects" => aiedit::SubjectsOut, Document, Writes::DryRun;
    "open-in" => handoff::OpenOut, Document, Writes::Exempt("starts the editor with the photos; Shotseer changes nothing (the editor may, once you work there)");
}

/// Every visible leaf command: (path without "shotseer", its clap definition).
fn leaves(cmd: &clap::Command, path: &str, out: &mut Vec<(String, clap::Command)>) {
    let subs: Vec<&clap::Command> = cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help").collect();
    if subs.is_empty() && !path.is_empty() {
        out.push((path.to_string(), cmd.clone()));
    }
    for s in subs {
        let p = if path.is_empty() { s.get_name().to_string() } else { format!("{path} {}", s.get_name()) };
        leaves(s, &p, out);
    }
}

const INTRO: &str = r#"# The shotseer CLI's JSON contract

<!-- Generated from src/cli/contract.rs and src/cli/out.rs by `cargo test --bin shotseer cli_docs` (`cargo xtask gen`). Don't edit. -->

A good CLI instead of an MCP server (ADR 0019): every action is a `shotseer` command, and every command speaks this
contract, so scripts and agents can drive Shotseer without scraping text. The full JSON Schema of every command's
output is in [json-schema.json](json-schema.json); the tables below list each one's top-level fields.

- **`--json` on every command.** stdout is then exactly one JSON object, `{"schema": 1, "command": "…", …}`, or for
  commands that run until stopped (or stream progress) one object per line, `{"schema": 1, "event": "…", …}`.
  Messages for people go to stderr.
- **`schema`** is the version of these shapes. It goes up when a shape changes incompatibly; fields may be added
  within a version.
- **Errors**: one object on stderr, `{"schema": 1, "error": {"code", "message", "hint", "exit"}}` (without `--json`,
  a sentence). `code` is stable (table below). A command that partly failed prints its result on stdout *and* the
  error on stderr, and exits 1.
- **Never a prompt without a terminal.** A command that would ask ("Import 240 files?") refuses with exit 4 and
  `needs_confirmation` unless given `--yes`; under `--json` it never asks. Prompts go to stderr.
- **`--dry-run` on every command that changes files, records or settings** (`-n`): the same JSON with
  `"dry_run": true`, nothing changed. Commands that change something without one say why below.
- **Settings are never changed as a side effect.** `import --photos/--videos` apply to that run only (`--save`
  keeps them); `SHOTSEER_CONFIG=<file>` gives a script its own settings file.
- **Progress** is redrawn only on a terminal, on stderr; logs and pipes get none.
- **Secrets are never printed**: `config` hides passwords and keys, `tether` shows the camera's FTP password
  only on a terminal (or with `--show-password`) and never in JSON (nor a phone pairing code: `phone pair` and `mobile pair` are the
  commands for that); sync keys and sign-in tokens never appear.

## Exit status

| code | meaning |
|---|---|
"#;

/// A property's type in words: `string`, `integer`, `array of ShotHit`, `object`…
fn type_of(p: &serde_json::Value) -> String {
    if let Some(r) = p.get("$ref").and_then(|r| r.as_str()) {
        return r.rsplit('/').next().unwrap_or(r).to_string();
    }
    if let Some(any) = p.get("anyOf").and_then(|a| a.as_array()) {
        return any.iter().map(type_of).collect::<Vec<_>>().join(" or ");
    }
    match p.get("type") {
        Some(serde_json::Value::Array(t)) => {
            let item = p.get("items").map(type_of);
            t.iter()
                .filter_map(|x| x.as_str())
                .map(|x| if x == "array" { format!("array of {}", item.clone().unwrap_or_default()) } else { x.to_string() })
                .collect::<Vec<_>>()
                .join(" or ")
        }
        Some(serde_json::Value::String(t)) if t == "array" => match p.get("items") {
            Some(i) if i.is_array() => "array (tuple)".into(),
            Some(i) => format!("array of {}", type_of(i)),
            None => "array".into(),
        },
        Some(serde_json::Value::String(t)) => t.clone(),
        _ => "any".into(),
    }
}

/// The top-level fields of an output, as a table.
fn fields(schema: &Schema) -> String {
    let v = serde_json::to_value(schema).unwrap_or_default();
    let required: Vec<&str> = v["required"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    let mut t = String::from("| field | type | |\n|---|---|---|\n");
    if let Some(props) = v["properties"].as_object() {
        for (name, p) in props {
            let d = p["description"].as_str().unwrap_or("").replace('\n', " ");
            let opt = if required.contains(&name.as_str()) { "" } else { " (may be absent)" };
            let _ = writeln!(t, "| `{name}` | {}{opt} | {d} |", type_of(p).replace('|', "\\|"));
        }
    }
    t
}

fn md(entries: &[Entry]) -> String {
    let mut s = String::from(INTRO);
    for e in out::Exit::ALL {
        let _ = writeln!(s, "| {} | {} |", e.code(), e.meaning());
    }
    s += "\nThe tool contract (docs/tools/contract.md) uses the same 0, 1, 2, 3 and 130.\n\n## Error codes\n\n| code | exit | meaning |\n|---|---|---|\n";
    for c in out::Code::ALL {
        let _ = writeln!(s, "| `{}` | {} | {} |", c.as_str(), c.exit().code(), c.meaning());
    }
    let _ = writeln!(s, "\nThe error object, `error`:\n\n{}", fields(&schema_for!(out::ErrorBody)));
    s += "## Commands\n\n| command | output | writes |\n|---|---|---|\n";
    for e in entries {
        let w = match e.writes {
            Writes::No => "no".to_string(),
            Writes::DryRun => "yes, `--dry-run`".to_string(),
            Writes::Exempt(why) => format!("yes, no dry run: {why}"),
        };
        let k = if e.kind == Kind::Document { "one object" } else { "JSON lines" };
        let _ = writeln!(s, "| [`shotseer {}`](#{}) | {k} | {w} |", e.command, e.command.replace(' ', "-"));
    }
    for e in entries {
        let _ = writeln!(s, "\n### {}\n", e.command.replace(' ', "-"));
        let schema = (e.schema)();
        let about = serde_json::to_value(&schema).ok().and_then(|v| v["description"].as_str().map(str::to_string)).unwrap_or_default();
        let _ = writeln!(
            s,
            "`shotseer {} --json`: {}. {about}\n\nBesides `schema` and `{}`:\n\n{}",
            e.command,
            if e.kind == Kind::Document { "one object" } else { "one object per line" },
            if e.kind == Kind::Document { "command" } else { "event" },
            fields(&schema)
        );
    }
    s
}

#[test]
fn cli_docs_json() {
    super::docs::on_a_big_stack(write_cli_docs_json);
}

fn write_cli_docs_json() {
    let entries = entries();
    let mut found = vec![];
    leaves(&crate::command(), "", &mut found);
    let listed: Vec<&str> = entries.iter().map(|e| e.command).collect();
    for (path, cmd) in &found {
        assert!(listed.contains(&path.as_str()), "`shotseer {path}` has no entry in cli::contract (its JSON shape, kind, dry run)");
        let has = |id: &str| cmd.get_arguments().any(|a| a.get_id() == id);
        assert!(has("json"), "`shotseer {path}` has no --json");
        let e = entries.iter().find(|e| e.command == path).unwrap();
        match e.writes {
            Writes::DryRun => assert!(has("dry_run"), "`shotseer {path}` writes but has no --dry-run"),
            Writes::No => assert!(!has("dry_run") && !has("yes"), "`shotseer {path}` is listed as read-only but takes --dry-run/--yes"),
            Writes::Exempt(_) => assert!(!has("dry_run"), "`shotseer {path}` has --dry-run: list it as Writes::DryRun"),
        }
        if has("yes") {
            assert!(e.writes != Writes::No, "`shotseer {path}` asks (--yes) so it writes");
        }
    }
    for e in &entries {
        assert!(found.iter().any(|(p, _)| p == e.command), "cli::contract lists `shotseer {}`, which doesn't exist", e.command);
        // Every shape is an object (so `schema` and `command`/`event` can sit beside its fields).
        let v = serde_json::to_value((e.schema)()).unwrap();
        assert_eq!(v["type"], "object", "`shotseer {}`'s output isn't an object", e.command);
    }
    std::fs::write("docs/cli/json.md", md(&entries)).unwrap();
    let all: serde_json::Map<String, serde_json::Value> =
        std::iter::once(("error".to_string(), serde_json::to_value(schema_for!(out::ErrorOut)).unwrap()))
            .chain(entries.iter().map(|e| (e.command.to_string(), serde_json::to_value((e.schema)()).unwrap())))
            .collect();
    std::fs::write("docs/cli/json-schema.json", serde_json::to_string_pretty(&all).unwrap() + "\n").unwrap();
}
