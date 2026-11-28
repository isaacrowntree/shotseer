//! What differs per platform: where the run folder is and how the app sees paths, how the test card is
//! "inserted" and "pulled", and how the app is started. Steps never look at the platform; they ask the
//! [`Route`].
//!
//! | | Windows (from WSL or Windows) | macOS | Linux (OrbStack/Docker container) |
//! |---|---|---|---|
//! | driver | tauri-driver + msedgedriver | test bridge + CGEvent input | tauri-driver + WebKitWebDriver (Xvfb) |
//! | run folder | `%TEMP%\siftshot-e2e` | `$TMPDIR/siftshot-e2e` | `/e2e` (a host scratch folder) |
//! | card | `subst` on a free drive letter | FAT32 disk image under `/Volumes/SONY_E2E` | a folder, renamed away to pull it |

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Mac,
    Linux,
}

pub fn platform() -> Platform {
    if cfg!(windows) || std::env::var_os("WSL_DISTRO_NAME").is_some() {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Linux
    }
}

/// The volume name of the macOS test card (a FAT label: at most 11 characters, upper case): Sony-like, but no real card is called that.
pub const MAC_VOLUME: &str = "SONY_E2E";

pub struct Route {
    pub platform: Platform,
    /// The fixture folder (`card/`, the app, `siftshot-cli`), as this process sees it.
    pub dir: PathBuf,
    /// The same folder as the app sees it (a Windows path when the test runs under WSL).
    pub dir_app: String,
    /// `<dir>/run`: settings, libraries, screenshots; emptied at the start of every run.
    pub run: PathBuf,
    pub run_app: String,
    /// The card's root as the app sees it (`S:\`, `/Volumes/SONY_E2E`, `/e2e/run/media/SONY`).
    pub card_root: String,
    mounted: bool,
    /// macOS: the disk image device this run attached (only that one is ever detached).
    mac_device: Option<String>,
    /// Stream SAFE-CARD: the fixture folder of the card in the slot now, and each card taken out
    /// (Linux: where it waits), so putting one back is the same card (same volume id).
    inserted: Option<PathBuf>,
    pulled: Vec<(PathBuf, PathBuf)>,
    pub child: Option<Child>,
    /// macOS: the app this run opened (through `open`, so not a child process).
    pub mac_pid: Option<i32>,
}

impl Route {
    pub fn new() -> Route {
        let platform = platform();
        let dir = match std::env::var_os("SIFTSHOT_E2E_DIR") {
            Some(d) => PathBuf::from(d),
            None if platform == Platform::Windows => to_local(&format!(r"{}\siftshot-e2e", windows_temp())),
            None => std::env::temp_dir().join("siftshot-e2e"),
        };
        let dir_app = if platform == Platform::Windows && !cfg!(windows) {
            let o = Command::new("wslpath").arg("-w").arg(&dir).output().expect("wslpath");
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        } else {
            dir.display().to_string()
        };
        let run = dir.join("run");
        let run_app = join_app(platform, &dir_app, &["run"]);
        Route {
            platform,
            dir,
            dir_app,
            run,
            run_app,
            card_root: String::new(),
            mounted: false,
            mac_device: None,
            inserted: None,
            pulled: vec![],
            child: None,
            mac_pid: None,
        }
    }

    /// A path under the run folder, as the app sees it.
    pub fn app(&self, parts: &[&str]) -> String {
        join_app(self.platform, &self.run_app, parts)
    }

    /// A path the app reported, as this process sees it.
    pub fn local(&self, app_path: &str) -> PathBuf {
        if self.platform == Platform::Windows { to_local(app_path) } else { PathBuf::from(app_path) }
    }

    /// The fixture card's folder (what gets mounted), as this process sees it.
    pub fn card_src(&self) -> PathBuf {
        self.dir.join("card")
    }

    /// What the app calls the card (D10, M10): `Sony card (S:)` / `Sony card (SONY_E2E)` / `Sony card (SONY)`.
    pub fn card_label(&self) -> String {
        let root = self.card_root.trim_end_matches(['\\', '/']);
        let name = if self.platform == Platform::Windows { root } else { root.rsplit('/').next().unwrap_or(root) };
        format!("Sony card ({name})")
    }

    /// "Insert" the fixture card.
    pub fn mount_card(&mut self) {
        self.insert_card(&self.card_src());
    }

    /// Stream SAFE-CARD: "insert" the card made from the fixture folder `src` into the test card's
    /// slot (the same drive letter / volume name / folder). A card taken out before goes back as
    /// itself (the same volume id); any other folder is a different card.
    pub fn insert_card(&mut self, src: &Path) {
        assert!(!self.mounted, "take the card out first");
        let src = src.to_path_buf();
        match self.platform {
            Platform::Windows => {
                let same_slot = (!self.card_root.is_empty()).then(|| self.card_root.trim_end_matches('\\').to_string());
                let l = same_slot.unwrap_or_else(|| {
                    ["S", "T", "U", "V", "W", "Q", "R", "P"]
                        .iter()
                        .map(|l| format!("{l}:"))
                        .find(|l| {
                            String::from_utf8_lossy(&cmd(&[&format!(r"if exist {l}\ (echo used) else (echo free)")]).stdout)
                                .contains("free")
                        })
                        .expect("a free drive letter for the test card")
                });
                let rel =
                    src.strip_prefix(&self.dir).expect("card folders live in the fixture folder").to_string_lossy().replace('/', "\\");
                let src = format!(r"{}\{rel}", self.dir_app);
                let o = cmd(&["subst", &l, &src]);
                assert!(o.status.success(), "subst {l} {src}: {}", String::from_utf8_lossy(&o.stdout));
                self.card_root = format!(r"{l}\");
            }
            Platform::Mac => {
                let vol = Path::new("/Volumes").join(MAC_VOLUME);
                assert!(!vol.exists(), "{} is already mounted: detach it (it isn't this run's) and try again", vol.display());
                // One image per card (made once a run): attached again, it's the same card (same volume UUID).
                let img = self.dir.join(format!("{}.dmg", src.file_name().unwrap().to_string_lossy()));
                if !self.pulled.iter().any(|(s, _)| *s == src) {
                    let _ = std::fs::remove_file(&img);
                    // A FAT32 image like a camera's card, filled from the fixture folder.
                    let o = Command::new("hdiutil")
                        .args(["create", "-quiet", "-fs", "MS-DOS FAT32", "-volname", MAC_VOLUME, "-format", "UDRW", "-srcfolder"])
                        .arg(&src)
                        .arg(&img)
                        .output()
                        .expect("hdiutil create");
                    assert!(o.status.success(), "hdiutil create: {}", String::from_utf8_lossy(&o.stderr));
                }
                let o = Command::new("hdiutil").args(["attach", "-nobrowse", "-plist"]).arg(&img).output().expect("hdiutil attach");
                assert!(o.status.success(), "hdiutil attach: {}", String::from_utf8_lossy(&o.stderr));
                let plist = String::from_utf8_lossy(&o.stdout);
                // The whole-disk device (/dev/diskN) of what we just attached.
                let dev = plist
                    .split("<string>")
                    .filter_map(|s| s.split("</string>").next())
                    .filter(|s| s.starts_with("/dev/disk"))
                    .min_by_key(|s| s.len())
                    .expect("attached device")
                    .to_string();
                self.mac_device = Some(dev);
                assert!(vol.join("DCIM").is_dir(), "the test card mounted at {}", vol.display());
                self.card_root = vol.display().to_string();
            }
            Platform::Linux => {
                let media = self.run.join("media").join("SONY");
                match self.pulled.iter().position(|(s, _)| *s == src) {
                    // The same card back: the same folder (its inode is part of the card's id).
                    Some(i) => std::fs::rename(self.pulled.remove(i).1, &media).expect("put the card back"),
                    None => {
                        let _ = std::fs::remove_dir_all(&media);
                        copy_dir(&src, &media);
                    }
                }
                self.card_root = media.display().to_string();
            }
        }
        if self.platform != Platform::Linux {
            self.pulled.retain(|(s, _)| *s != src);
        }
        self.inserted = Some(src);
        self.mounted = true;
    }

    /// "Pull" the card (only what this run mounted).
    pub fn pull_card(&mut self) {
        if !std::mem::replace(&mut self.mounted, false) {
            return;
        }
        match self.platform {
            Platform::Windows => {
                let _ = cmd(&["subst", self.card_root.trim_end_matches('\\'), "/D"]);
            }
            Platform::Mac => {
                if let Some(dev) = self.mac_device.take() {
                    let ok = Command::new("hdiutil").args(["detach", "-quiet", &dev]).status().is_ok_and(|s| s.success());
                    if !ok {
                        let _ = Command::new("hdiutil").args(["detach", "-quiet", "-force", &dev]).status();
                    }
                }
            }
            Platform::Linux => {
                let p = PathBuf::from(&self.card_root);
                let away = p.with_extension(format!("pulled{}", self.pulled.len()));
                let _ = std::fs::remove_dir_all(&away);
                let _ = std::fs::rename(&p, &away);
                if let Some(src) = self.inserted.take() {
                    self.pulled.push((src, away));
                }
                return;
            }
        }
        if let Some(src) = self.inserted.take() {
            self.pulled.push((src, PathBuf::new()));
        }
    }

    /// Stop what this run started: the driver/app (only processes from the fixture folder) and the card.
    pub fn cleanup(&mut self) {
        self.pull_card();
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        match self.platform {
            Platform::Windows => {
                // Only processes started from the test folder: never the user's own Siftshot.
                let script = format!(
                    "Get-CimInstance Win32_Process | Where-Object {{ $_.ExecutablePath -like '{}\\*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
                    self.dir_app
                );
                let _ = Command::new(if cfg!(windows) { "powershell" } else { "powershell.exe" })
                    .args(["-NoProfile", "-Command", &script])
                    .output();
            }
            // Only the process this run started (above): on Linux the app and WebKitWebDriver go with the
            // WebDriver session and the container; on macOS the app is that process.
            Platform::Linux => {}
            #[cfg(target_os = "macos")]
            Platform::Mac => {
                if let Some(pid) = self.mac_pid.take() {
                    crate::macos::stop(pid);
                }
                // An app whose bridge never came up has no recorded pid: only this run's bundle is looked for.
                crate::macos::stop_test_apps(&self.dir);
            }
            #[cfg(not(target_os = "macos"))]
            Platform::Mac => {}
        }
    }

    /// The siftshot CLI built for this host (named so it can't be confused with the app on a case-insensitive disk).
    pub fn cli(&self) -> PathBuf {
        self.dir.join(if cfg!(windows) { "siftshot-cli.exe" } else { "siftshot-cli" })
    }

    /// The app binary as the driver/launcher names it.
    pub fn app_exe(&self) -> String {
        match self.platform {
            Platform::Windows => format!(r"{}\Siftshot.exe", self.dir_app),
            Platform::Mac => self.dir.join("Siftshot-e2e.app").display().to_string(),
            Platform::Linux => self.dir.join("Siftshot").display().to_string(),
        }
    }
}

impl Default for Route {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Route {
    fn drop(&mut self) {
        self.cleanup(); // never leave a fake card mounted or a test app running
    }
}

pub fn join_app(p: Platform, base: &str, parts: &[&str]) -> String {
    let sep = if p == Platform::Windows { '\\' } else { '/' };
    let mut s = base.trim_end_matches(['\\', '/']).to_string();
    for part in parts {
        s.push(sep);
        s.push_str(&part.replace(['/', '\\'], &sep.to_string()));
    }
    s
}

fn cmd(args: &[&str]) -> std::process::Output {
    Command::new(if cfg!(windows) { "cmd" } else { "cmd.exe" }).arg("/c").args(args).output().expect("cmd")
}

fn windows_temp() -> String {
    let out = Command::new(if cfg!(windows) { "cmd" } else { "cmd.exe" })
        .args(["/c", "echo %TEMP%"])
        .current_dir(if cfg!(windows) { "." } else { "/mnt/c" })
        .output()
        .expect("query %TEMP%");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A Windows path as this process sees it (WSL), or unchanged.
fn to_local(p: &str) -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(p);
    }
    let out = Command::new("wslpath").arg("-u").arg(p).output().expect("wslpath");
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}
