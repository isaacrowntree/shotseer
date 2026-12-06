//! The CLI's documentation, generated from its clap definitions by `cargo test` (or `cargo xtask
//! cli-docs`): man pages and shell completions in `docs/cli/`, the reference page `site/cli.html`.
//! `cargo xtask check` and CI fail if what's committed differs.

use clap::{Arg, Command};
use clap_complete::Shell;
use std::fmt::Write as _;
use std::path::Path;

/// Runs `f` on a thread with a 16 MB stack: building the whole clap tree overflows the 1 MB a test
/// thread gets on Windows.
pub(crate) fn on_a_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(16 << 20).spawn(f).unwrap().join().unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn cli_docs() {
    on_a_big_stack(write_cli_docs);
}

fn write_cli_docs() {
    let mut cmd = crate::command();
    cmd.build();
    let man = Path::new("docs/cli/man");
    let _ = std::fs::remove_dir_all(man); // so a removed command's page goes too
    std::fs::create_dir_all(man).unwrap();
    clap_mangen::generate_to(crate::command(), man).unwrap();
    let completions = Path::new("docs/cli/completions");
    std::fs::create_dir_all(completions).unwrap();
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::PowerShell] {
        clap_complete::generate_to(shell, &mut crate::command(), "shotseer", completions).unwrap();
    }
    std::fs::write("site/cli.html", html(&cmd)).unwrap();
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Every visible command, depth first, with its full name (`shotseer sync pair`).
fn walk<'a>(cmd: &'a Command, path: String, out: &mut Vec<(String, &'a Command)>) {
    out.push((path.clone(), cmd));
    for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help") {
        walk(sub, format!("{path} {}", sub.get_name()), out);
    }
}

fn anchor(path: &str) -> String {
    path.split(' ').collect::<Vec<_>>().join("-")
}

/// Paragraphs of a help text (blank-line separated; single newlines are wrapped lines).
fn paras(text: &str) -> String {
    text.split("\n\n").filter(|p| !p.trim().is_empty()).map(|p| format!("<p>{}</p>", esc(p.trim()))).collect::<Vec<_>>().join("\n")
}

fn arg_label(a: &Arg) -> String {
    let value =
        || a.get_value_names().map(|v| v.iter().map(|n| format!("&lt;{}&gt;", esc(n))).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    if a.is_positional() {
        return value();
    }
    let mut flags = vec![];
    if let Some(s) = a.get_short() {
        flags.push(format!("-{s}"));
    }
    if let Some(l) = a.get_long() {
        flags.push(format!("--{l}"));
    }
    let takes = a.get_num_args().is_some_and(|n| n.takes_values());
    let v = if takes { format!(" {}", value()) } else { String::new() };
    format!("{}{v}", flags.join(", "))
}

fn html(root: &Command) -> String {
    let mut cmds = vec![];
    walk(root, root.get_name().to_string(), &mut cmds);
    let version = root.get_version().unwrap_or_default();
    let mut toc = String::new();
    let mut body = String::new();
    for (path, cmd) in &cmds {
        let id = anchor(path);
        let about = cmd.get_about().map(|s| s.to_string()).unwrap_or_default();
        let _ = writeln!(toc, "      <a class=\"chip\" href=\"#{id}\">{}</a>", esc(path));
        let long = cmd.get_long_about().or(cmd.get_about()).map(|s| s.to_string()).unwrap_or_default();
        let usage = Command::clone(cmd).render_usage().to_string();
        let usage = usage.trim_start_matches("Usage:").trim();
        let _ = writeln!(body, "  <article class=\"cli-cmd\" id=\"{id}\">");
        let _ = writeln!(body, "    <h2><a href=\"#{id}\">{}</a></h2>", esc(path));
        if !long.is_empty() {
            let _ = writeln!(body, "    {}", paras(&long).replace('\n', "\n    "));
        } else if !about.is_empty() {
            let _ = writeln!(body, "    <p>{}</p>", esc(&about));
        }
        let _ = writeln!(body, "    <pre class=\"usage\">{}</pre>", esc(usage));
        let args: Vec<&Arg> = cmd.get_arguments().filter(|a| !a.is_hide_set()).collect();
        if !args.is_empty() {
            let _ = writeln!(body, "    <dl>");
            for a in args {
                let help = a.get_long_help().or(a.get_help()).map(|s| s.to_string()).unwrap_or_default();
                let mut extra = vec![];
                let defaults: Vec<String> = a.get_default_values().iter().map(|v| v.to_string_lossy().into_owned()).collect();
                if !defaults.is_empty() && a.get_num_args().is_some_and(|n| n.takes_values()) {
                    extra.push(format!("default: <code>{}</code>", esc(&defaults.join(", "))));
                }
                let values: Vec<String> = a
                    .get_possible_values()
                    .iter()
                    .filter(|v| !v.is_hide_set())
                    .map(|v| format!("<code>{}</code>", esc(v.get_name())))
                    .collect();
                if !values.is_empty() {
                    extra.push(format!("one of {}", values.join(", ")));
                }
                let extra = if extra.is_empty() { String::new() } else { format!(" <span class=\"muted\">({})</span>", extra.join("; ")) };
                let _ = writeln!(body, "      <dt><code>{}</code></dt>", arg_label(a));
                let _ = writeln!(body, "      <dd>{}{extra}</dd>", esc(&help).replace("\n\n", "<br>").replace('\n', " "));
            }
            let _ = writeln!(body, "    </dl>");
        }
        let subs: Vec<&Command> = cmd.get_subcommands().filter(|s| !s.is_hide_set() && s.get_name() != "help").collect();
        if !subs.is_empty() {
            let _ = writeln!(body, "    <ul class=\"cli-subs\">");
            for s in subs {
                let sp = format!("{path} {}", s.get_name());
                let about = s.get_about().map(|a| esc(&a.to_string())).unwrap_or_default();
                let _ = writeln!(body, "      <li><a href=\"#{}\"><code>{}</code></a> {about}</li>", anchor(&sp), esc(s.get_name()));
            }
            let _ = writeln!(body, "    </ul>");
        }
        let _ = writeln!(body, "  </article>");
    }
    TEMPLATE.replace("{version}", &esc(version)).replace("{toc}", toc.trim_end()).replace("{body}", body.trim_end())
}

const TEMPLATE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<!-- Generated from the CLI's clap definitions by `cargo test` (src/cli/docs.rs). Don't edit. -->
<title>Shotseer — command line reference</title>
<meta name="description" content="Every shotseer command and option: import cards, organise folders, cull, sync, tether and more from a terminal.">
<meta name="theme-color" content="#0b0b0d">
<link rel="icon" href="img/favicon.png">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Inter+Tight:wght@500;600;700;800&family=Inter:wght@400;500;600&family=JetBrains+Mono:wght@400;500&display=swap" rel="stylesheet">
<link rel="stylesheet" href="style.css">
</head>
<body>

<header class="nav">
  <a class="brand" href="index.html"><img src="img/icon.png" alt="" width="28" height="28">Shotseer</a>
  <nav>
    <a href="index.html#import">Import</a>
    <a href="index.html#cull">Cull</a>
    <a href="index.html#develop">Develop</a>
    <a href="index.html#workflow">Workflow</a>
    <a href="index.html#platforms">Platforms</a>
    <a href="cli.html" aria-current="page">CLI</a>
  </nav>
</header>

<main class="cli">
  <section class="cli-head">
    <p class="kicker">Command line · shotseer {version}</p>
    <h1>The <span class="grad">shotseer</span> command</h1>
    <p class="lede">Everything the app does with cards and folders, from a terminal. Installed with the app as <code>shotseer</code>: on Windows the installer puts its own folder (<code>ShotseerApp\current\bin</code>) on your PATH; on a Mac, Shotseer ▸ Install Command Line Tool… adds it. Every command takes <code>--json</code> for scripts and agents, with documented exit codes (<a href="https://github.com/isaacrowntree/shotseer/blob/main/docs/cli/json.md">the JSON contract</a>). Man pages and shell completions are in the source, under <code>docs/cli</code>.</p>
    <nav class="chips">
{toc}
    </nav>
  </section>
  <section class="cli-body">
{body}
  </section>
</main>

<footer class="foot">
  <div><img src="img/icon.png" alt="" width="20" height="20"> Shotseer · MIT or Apache-2.0 · by <a href="https://isaacrowntree.com">Isaac Rowntree</a></div>
  <div class="muted"><a href="index.html">Home</a> · <a href="cli.html">Command line reference</a></div>
</footer>

</body>
</html>
"##;
