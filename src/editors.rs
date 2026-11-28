//! "Open in Lightroom Classic / LightCraft" for the selection (ADR 0019): which of the two editors are
//! installed, found where their installers put them (never searched for across the disk), and handing
//! them photos. Siftshot culls; these develop. Both read the sidecars Siftshot writes (`xmp`).
//!
//! | | macOS | Windows | Linux |
//! |---|---|---|---|
//! | Lightroom Classic | `/Applications/Adobe Lightroom Classic/Adobe Lightroom Classic.app`, else Spotlight by bundle id `com.adobe.LightroomClassicCC7` | App Paths `lightroom.exe`, else `%ProgramFiles%\Adobe\Adobe Lightroom Classic\Lightroom.exe` | none |
//! | LightCraft | `/Applications/LightCraft.app`, `~/Applications/LightCraft.app`, else Spotlight by bundle id `ai.storyteller.lightcraft` | App Paths `lightcraft.exe`, else `%LOCALAPPDATA%\Programs\ArtCraft\LightCraft\lightcraft.exe`, `%ProgramFiles%\ArtCraft\LightCraft\lightcraft.exe` | `lightcraft` on PATH |
//!
//! Lightroom takes the files into its Import dialog. LightCraft takes files as launch arguments only: on
//! macOS, when it is already running, it comes forward without them (it declares no document types).
//! `SIFTSHOT_TEST_EDITORS=<dir>` (tests): the editors are `<dir>/lightroom` and `<dir>/lightcraft`
//! programs if present, run with the files as arguments; nothing else is looked at.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Editor {
    Lightroom,
    #[serde(rename = "lightcraft")]
    LightCraft,
}

impl Editor {
    pub const ALL: [Editor; 2] = [Editor::Lightroom, Editor::LightCraft];

    /// The name people know it by.
    pub fn name(self) -> &'static str {
        match self {
            Editor::Lightroom => "Lightroom Classic",
            Editor::LightCraft => "LightCraft",
        }
    }

    /// The CLI's word for it.
    pub fn id(self) -> &'static str {
        match self {
            Editor::Lightroom => "lightroom",
            Editor::LightCraft => "lightcraft",
        }
    }

    pub fn parse(s: &str) -> Option<Editor> {
        Editor::ALL.into_iter().find(|e| e.id().eq_ignore_ascii_case(s.trim()) || e.name().eq_ignore_ascii_case(s.trim()))
    }

    /// macOS bundle id.
    fn bundle_id(self) -> &'static str {
        match self {
            Editor::Lightroom => "com.adobe.LightroomClassicCC7",
            Editor::LightCraft => "ai.storyteller.lightcraft",
        }
    }
}

/// An installed editor and where it is.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct Installed {
    pub editor: Editor,
    pub name: String,
    pub path: String,
}

/// How an editor is started.
#[derive(Debug, Clone, PartialEq)]
enum Launch {
    /// macOS: `open -a <bundle>`.
    MacApp(PathBuf),
    /// A program, given the photos as arguments.
    Program(PathBuf),
}

impl Launch {
    fn path(&self) -> &Path {
        match self {
            Launch::MacApp(p) | Launch::Program(p) => p,
        }
    }
}

/// The installed editors, in menu order.
pub fn installed() -> Vec<Installed> {
    Editor::ALL
        .into_iter()
        .filter_map(|e| find(e).map(|l| Installed { editor: e, name: e.name().to_string(), path: l.path().display().to_string() }))
        .collect()
}

fn find(e: Editor) -> Option<Launch> {
    if let Some(dir) = std::env::var_os("SIFTSHOT_TEST_EDITORS") {
        let p = Path::new(&dir).join(e.id());
        return p.is_file().then_some(Launch::Program(p));
    }
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        let usual: Vec<PathBuf> = match e {
            Editor::Lightroom => vec![PathBuf::from("/Applications/Adobe Lightroom Classic/Adobe Lightroom Classic.app")],
            Editor::LightCraft => {
                [Some(PathBuf::from("/Applications/LightCraft.app")), env("HOME").map(|h| h.join("Applications/LightCraft.app"))]
                    .into_iter()
                    .flatten()
                    .collect()
            }
        };
        let spotlight = || {
            let out = quiet("mdfind").arg(format!("kMDItemCFBundleIdentifier == '{}'", e.bundle_id())).output().ok()?;
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(PathBuf::from)
                .find(|p| p.extension().is_some_and(|x| x == "app") && p.is_dir())
        };
        return usual.into_iter().find(|p| p.is_dir()).or_else(spotlight).map(Launch::MacApp);
    }
    if cfg!(windows) {
        let exe = match e {
            Editor::Lightroom => "lightroom.exe",
            Editor::LightCraft => "lightcraft.exe",
        };
        let mut c: Vec<PathBuf> = ["HKCU", "HKLM"].into_iter().filter_map(|root| app_path(root, exe)).collect();
        match e {
            Editor::Lightroom => c.extend(
                ["ProgramW6432", "ProgramFiles"]
                    .into_iter()
                    .filter_map(env)
                    .map(|d| d.join(r"Adobe\Adobe Lightroom Classic\Lightroom.exe")),
            ),
            Editor::LightCraft => {
                c.extend(env("LOCALAPPDATA").map(|d| d.join(r"Programs\ArtCraft\LightCraft\lightcraft.exe")));
                c.extend(
                    ["ProgramW6432", "ProgramFiles"].into_iter().filter_map(env).map(|d| d.join(r"ArtCraft\LightCraft\lightcraft.exe")),
                );
            }
        }
        return c.into_iter().find(|p| p.is_file()).map(Launch::Program);
    }
    match e {
        Editor::Lightroom => None,
        Editor::LightCraft => crate::components::which("lightcraft").map(Launch::Program),
    }
}

/// Windows: the program registered under App Paths (`reg query`), if it says one.
fn app_path(root: &str, exe: &str) -> Option<PathBuf> {
    let out =
        quiet("reg").args(["query", &format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}"), "/ve"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("REG_SZ") || l.contains("REG_EXPAND_SZ"))?;
    let value = line.split_once("_SZ")?.1.trim().trim_matches('"');
    (!value.is_empty()).then(|| PathBuf::from(value))
}

fn quiet(exe: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// The command that hands `files` to the editor.
fn command(l: &Launch, e: Editor, files: &[PathBuf]) -> Command {
    match l {
        Launch::MacApp(app) => {
            let mut c = Command::new("open");
            c.arg("-a").arg(app);
            if e == Editor::LightCraft {
                c.arg("--args");
            }
            c.args(files);
            c
        }
        Launch::Program(p) => {
            let mut c = quiet(&p.to_string_lossy());
            c.args(files);
            c
        }
    }
}

/// Open `files` in `e` (one start for all of them). Never waits for the editor; reads and writes nothing.
pub fn open(e: Editor, files: &[PathBuf]) -> Result<()> {
    if files.is_empty() {
        bail!("no photos to open");
    }
    if let Some(f) = files.iter().find(|f| !f.is_file()) {
        bail!("{} isn't a file", f.display());
    }
    let l = find(e).with_context(|| format!("{} isn't installed", e.name()))?;
    let mut c = command(&l, e, files);
    match l {
        // `open` returns once LaunchServices has the files: its refusal is worth reporting.
        Launch::MacApp(_) => {
            let out = c.output().with_context(|| format!("couldn't start {}", e.name()))?;
            if !out.status.success() {
                bail!("couldn't start {}: {}", e.name(), String::from_utf8_lossy(&out.stderr).trim());
            }
        }
        Launch::Program(_) => {
            c.spawn().with_context(|| format!("couldn't start {}", e.name()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_both_ways() {
        for e in Editor::ALL {
            assert_eq!(Editor::parse(e.id()), Some(e));
            assert_eq!(Editor::parse(&e.name().to_uppercase()), Some(e));
        }
        assert_eq!(Editor::parse("photoshop"), None);
        assert_eq!(serde_json::to_string(&Editor::LightCraft).unwrap(), "\"lightcraft\"");
    }

    #[test]
    fn macos_hands_lightcraft_its_files_as_launch_arguments() {
        let files = [PathBuf::from("/x/a.ARW"), PathBuf::from("/x/b.ARW")];
        let args = |e| {
            let c = command(&Launch::MacApp(PathBuf::from("/Applications/X.app")), e, &files);
            c.get_args().map(|a| a.to_string_lossy().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(args(Editor::LightCraft), ["-a", "/Applications/X.app", "--args", "/x/a.ARW", "/x/b.ARW"]);
        assert_eq!(args(Editor::Lightroom), ["-a", "/Applications/X.app", "/x/a.ARW", "/x/b.ARW"]);
    }
}
