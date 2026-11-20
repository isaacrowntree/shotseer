//! System-tray app (Windows / macOS): waits for a Sony card, asks, imports.

use anyhow::Result;
use siftshot::media::Item;
use siftshot::plan::{self, Outcome, Plan, PlanOptions, Progress, Stream, human_bytes};
use siftshot::{Settings, card};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const APP: &str = "siftshot";

enum Ev {
    Menu(MenuEvent),
    CardIn(PathBuf),
    CardOut(PathBuf),
    Scanned(PathBuf, Vec<Item>),
    Planned(PathBuf, Result<Plan>),
    Done(PathBuf, Outcome, Vec<PathBuf>),
}

struct Ui {
    tray: TrayIcon,
    status: MenuItem,
    import_now: MenuItem,
    cancel: MenuItem,
    photos_dest: MenuItem,
    photos_on: CheckMenuItem,
    photos_jpeg: CheckMenuItem,
    videos_dest: MenuItem,
    videos_on: CheckMenuItem,
    videos_xml: CheckMenuItem,
    open_photos: MenuItem,
    open_videos: MenuItem,
    confirm: CheckMenuItem,
    autostart: CheckMenuItem,
    edit_settings: MenuItem,
    quit: MenuItem,
}

#[derive(PartialEq)]
enum Busy {
    Idle,
    Scanning,
    Importing,
}

struct App {
    settings: Settings,
    ui: Ui,
    proxy: EventLoopProxy<Ev>,
    cards: Vec<PathBuf>,
    busy: Busy,
    progress: Option<Arc<Progress>>,
}

pub fn run() -> Result<()> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode};
        // Never pop "There is no disk in the drive" while probing card readers.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
        if !single_instance() {
            return Ok(());
        }
    }

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    let proxy = event_loop.create_proxy();
    {
        let p = proxy.clone();
        MenuEvent::set_event_handler(Some(move |e| {
            let _ = p.send_event(Ev::Menu(e));
        }));
    }
    spawn_card_watcher(proxy.clone());

    let mut app: Option<App> = None;
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(500));
        match event {
            Event::NewEvents(StartCause::Init) => {
                let settings = Settings::load();
                let ui = build_ui(&settings);
                let mut a = App { settings, ui, proxy: proxy.clone(), cards: vec![], busy: Busy::Idle, progress: None };
                a.first_run();
                a.refresh();
                app = Some(a);
            }
            Event::UserEvent(ev) => {
                if let Some(a) = app.as_mut() {
                    if a.handle(ev) {
                        *flow = ControlFlow::Exit;
                    }
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if let Some(a) = app.as_mut() {
                    a.tick();
                }
            }
            _ => {}
        }
    });
}

#[cfg(windows)]
fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Local\\siftshot-tray\0".encode_utf16().collect();
    unsafe {
        CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

fn spawn_card_watcher(proxy: EventLoopProxy<Ev>) {
    std::thread::spawn(move || {
        let mut seen: Vec<PathBuf> = vec![];
        loop {
            let now = card::find_sony_cards();
            for c in now.iter().filter(|c| !seen.contains(c)) {
                let _ = proxy.send_event(Ev::CardIn(c.clone()));
            }
            for c in seen.iter().filter(|c| !now.contains(c)) {
                let _ = proxy.send_event(Ev::CardOut(c.clone()));
            }
            seen = now;
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// A small camera glyph; `busy` tints it orange.
fn icon(busy: bool) -> Icon {
    const N: usize = 32;
    let (r, g, b) = if busy { (245, 158, 11) } else { (59, 130, 246) };
    let mut px = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let body = (2.0..30.0).contains(&fx) && (8.0..28.0).contains(&fy);
            let hump = (10.0..20.0).contains(&fx) && (4.0..9.0).contains(&fy);
            let d = ((fx - 16.0).powi(2) + (fy - 18.0).powi(2)).sqrt();
            let i = (y * N + x) * 4;
            if (body || hump) && !(5.5..7.5).contains(&d) {
                let lens = d < 5.5;
                let c = if lens { (255, 255, 255) } else { (r, g, b) };
                px[i..i + 4].copy_from_slice(&[c.0, c.1, c.2, 255]);
            }
        }
    }
    Icon::from_rgba(px, N as u32, N as u32).expect("icon")
}

fn dest_label(p: &Option<PathBuf>) -> String {
    match p {
        Some(p) => format!("Folder: {}…", p.display()),
        None => "Folder: (not set)…".into(),
    }
}

fn build_ui(s: &Settings) -> Ui {
    let status = MenuItem::new("Waiting for a Sony card", false, None);
    let import_now = MenuItem::new("Import card now", false, None);
    let cancel = MenuItem::new("Cancel import", false, None);
    let photos_dest = MenuItem::new(dest_label(&s.photos.dest), true, None);
    let photos_on = CheckMenuItem::new("Import photos", true, s.photos.enabled, None);
    let photos_jpeg = CheckMenuItem::new("Keep JPEGs next to RAWs", true, s.photos.keep_companions, None);
    let videos_dest = MenuItem::new(dest_label(&s.videos.dest), true, None);
    let videos_on = CheckMenuItem::new("Import videos", true, s.videos.enabled, None);
    let videos_xml = CheckMenuItem::new("Keep Sony XML sidecars", true, s.videos.keep_companions, None);
    let open_photos = MenuItem::new("Open photos folder", true, None);
    let open_videos = MenuItem::new("Open videos folder", true, None);
    let confirm = CheckMenuItem::new("Ask before importing", true, s.confirm, None);
    let autostart = CheckMenuItem::new(
        if cfg!(windows) { "Start with Windows" } else { "Start at login" },
        true,
        autostart_enabled(),
        None,
    );
    let edit_settings = MenuItem::new("Edit settings file…", true, None);
    let quit = MenuItem::new("Quit siftshot", true, None);

    let photos = Submenu::new("Photos", true);
    photos.append_items(&[&photos_dest, &photos_on, &photos_jpeg, &open_photos]).unwrap();
    let videos = Submenu::new("Videos", true);
    videos.append_items(&[&videos_dest, &videos_on, &videos_xml, &open_videos]).unwrap();
    let menu = Menu::new();
    menu.append_items(&[
        &status,
        &import_now,
        &cancel,
        &PredefinedMenuItem::separator(),
        &photos,
        &videos,
        &PredefinedMenuItem::separator(),
        &confirm,
        &autostart,
        &edit_settings,
        &quit,
    ])
    .unwrap();

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("siftshot — waiting for a Sony card")
        .with_icon(icon(false))
        .build()
        .expect("tray icon");
    Ui {
        tray,
        status,
        import_now,
        cancel,
        photos_dest,
        photos_on,
        photos_jpeg,
        videos_dest,
        videos_on,
        videos_xml,
        open_photos,
        open_videos,
        confirm,
        autostart,
        edit_settings,
        quit,
    }
}

fn pick_folder(title: &str, start: &Option<PathBuf>) -> Option<PathBuf> {
    let mut d = FileDialog::new().set_title(title);
    if let Some(s) = start.as_ref().filter(|p| p.exists()) {
        d = d.set_directory(s);
    }
    d.pick_folder()
}

fn open_path(p: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
}

fn say(title: &str, text: &str) {
    MessageDialog::new().set_title(title).set_description(text).set_buttons(MessageButtons::Ok).show();
}

impl App {
    fn first_run(&mut self) {
        if self.settings.photos.dest.is_none() {
            say(
                APP,
                "siftshot sits in your tray and imports Sony cards when you insert them.\n\n\
                 Pick where PHOTOS should go. (Videos get their own folder — you'll be asked the first time a card has video.)",
            );
            self.settings.photos.dest = pick_folder("Where should photos go?", &None);
            let _ = self.settings.save();
        }
    }

    fn refresh(&self) {
        let u = &self.ui;
        let s = &self.settings;
        u.photos_dest.set_text(dest_label(&s.photos.dest));
        u.videos_dest.set_text(dest_label(&s.videos.dest));
        u.photos_on.set_checked(s.photos.enabled);
        u.photos_jpeg.set_checked(s.photos.keep_companions);
        u.videos_on.set_checked(s.videos.enabled);
        u.videos_xml.set_checked(s.videos.keep_companions);
        u.confirm.set_checked(s.confirm);
        u.import_now.set_enabled(!self.cards.is_empty() && self.busy == Busy::Idle);
        u.cancel.set_enabled(self.busy == Busy::Importing);
        if self.busy == Busy::Idle {
            let text = match self.cards.first() {
                Some(c) => format!("Sony card at {}", c.display()),
                None => "Waiting for a Sony card".into(),
            };
            u.status.set_text(&text);
            let _ = u.tray.set_tooltip(Some(format!("siftshot — {text}")));
            let _ = u.tray.set_icon(Some(icon(false)));
        }
    }

    fn tick(&mut self) {
        if let Some(p) = &self.progress {
            let text = format!(
                "Importing {}/{} — {} / {}",
                p.files_done.load(Ordering::Relaxed),
                p.files_total.load(Ordering::Relaxed),
                human_bytes(p.bytes_done.load(Ordering::Relaxed)),
                human_bytes(p.bytes_total.load(Ordering::Relaxed)),
            );
            self.ui.status.set_text(&text);
            let _ = self.ui.tray.set_tooltip(Some(format!("siftshot — {text}")));
        }
    }

    /// Returns true to quit.
    fn handle(&mut self, ev: Ev) -> bool {
        match ev {
            Ev::CardIn(c) => {
                self.cards.push(c.clone());
                self.refresh();
                self.start_scan(c);
            }
            Ev::CardOut(c) => {
                self.cards.retain(|x| x != &c);
                self.refresh();
            }
            Ev::Scanned(root, items) => self.scanned(root, items),
            Ev::Planned(root, plan) => self.planned(root, plan),
            Ev::Done(root, out, dirs) => self.done(root, out, dirs),
            Ev::Menu(e) => return self.menu(e),
        }
        false
    }

    fn set_busy(&mut self, b: Busy, text: &str) {
        self.busy = b;
        if self.busy != Busy::Idle {
            self.ui.status.set_text(text);
            let _ = self.ui.tray.set_tooltip(Some(format!("siftshot — {text}")));
            let _ = self.ui.tray.set_icon(Some(icon(true)));
        }
        self.refresh();
    }

    fn start_scan(&mut self, root: PathBuf) {
        if self.busy != Busy::Idle {
            return;
        }
        self.set_busy(Busy::Scanning, &format!("Reading card {}…", root.display()));
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let items = card::scan(&root);
            let _ = p.send_event(Ev::Scanned(root, items));
        });
    }

    fn scanned(&mut self, root: PathBuf, items: Vec<Item>) {
        // Ask for any destination this card needs but we don't have yet.
        let has_video = items.iter().any(|i| i.kind.is_video());
        let has_photo = items.iter().any(|i| !i.kind.is_video());
        if has_photo && self.settings.photos.enabled && self.settings.photos.dest.is_none() {
            self.settings.photos.dest = pick_folder("Where should photos go?", &None);
            self.settings.photos.enabled = self.settings.photos.dest.is_some();
        }
        if has_video && self.settings.videos.enabled && self.settings.videos.dest.is_none() {
            let n = items.iter().filter(|i| i.kind == siftshot::media::Kind::Video).count();
            let r = MessageDialog::new()
                .set_title(APP)
                .set_description(format!(
                    "This card has {n} video clips.\n\nVideos get their own destination (usually a different drive from photos). Choose one now?"
                ))
                .set_buttons(MessageButtons::YesNoCancelCustom("Choose folder…".into(), "Never import videos".into(), "Not now".into()))
                .show();
            match r {
                MessageDialogResult::Custom(s) if s.starts_with("Choose") => {
                    self.settings.videos.dest = pick_folder("Where should videos go?", &None);
                    self.settings.videos.enabled = self.settings.videos.dest.is_some();
                }
                MessageDialogResult::Custom(s) if s.starts_with("Never") => self.settings.videos.enabled = false,
                _ => {}
            }
        }
        let _ = self.settings.save();
        self.refresh();
        self.plan(root, items);
    }

    fn plan(&mut self, root: PathBuf, items: Vec<Item>) {
        self.set_busy(Busy::Scanning, "Checking what's new…");
        let opts = PlanOptions::from_settings(&self.settings);
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let plan = plan::build_from_items(&root, items, &opts);
            let _ = p.send_event(Ev::Planned(root, plan));
        });
    }

    fn planned(&mut self, root: PathBuf, plan: Result<Plan>) {
        self.set_busy(Busy::Idle, "");
        let plan = match plan {
            Ok(p) => p,
            Err(e) => {
                say(APP, &format!("Couldn't read the card or library:\n{e:#}"));
                return;
            }
        };
        if plan.copies.is_empty() {
            let found: usize = plan.summary.values().map(|s| s.found).sum();
            let _ = self.ui.tray.set_tooltip(Some(format!("siftshot — {} already imported ({found} files)", root.display())));
            self.ui.status.set_text(format!("{} — nothing new", root.display()));
            return;
        }
        let fits = plan.fits();
        let ask = self.settings.confirm || !fits;
        let choice = if ask { self.confirm(&root, &plan, fits) } else { "Import".to_string() };
        match choice.as_str() {
            "Import" => self.start_import(root, plan),
            "Change…" => {
                if self.change_dialogs(&plan) {
                    // Re-plan with the new preset (items are cheap to rescan, the card is still in).
                    self.start_scan(root);
                }
            }
            _ => {}
        }
    }

    fn confirm(&self, root: &Path, plan: &Plan, fits: bool) -> String {
        let mut text = format!("Sony card {}\n\n{}", root.display(), plan.describe());
        let s = &self.settings;
        text += &format!(
            "\nPhotos: {}   ·   Videos: {}",
            if s.photos.keep_companions { "RAW + JPEG" } else { "RAW only" },
            if !s.videos.enabled {
                "off"
            } else if s.videos.keep_companions {
                "with XML sidecars"
            } else {
                "clips only"
            }
        );
        let buttons = if fits {
            MessageButtons::YesNoCancelCustom("Import".into(), "Change…".into(), "Cancel".into())
        } else {
            text += "\n\nNot enough free space. Change a destination, or skip a stream.";
            MessageButtons::OkCancelCustom("Change…".into(), "Cancel".into())
        };
        match MessageDialog::new()
            .set_level(if fits { MessageLevel::Info } else { MessageLevel::Warning })
            .set_title(format!("{APP} — import?"))
            .set_description(text)
            .set_buttons(buttons)
            .show()
        {
            MessageDialogResult::Custom(s) => s,
            MessageDialogResult::Yes => "Import".into(),
            _ => "Cancel".into(),
        }
    }

    /// Walk through the preset for each stream on this card. Returns true if anything changed.
    fn change_dialogs(&mut self, plan: &Plan) -> bool {
        let has = |s: Stream| plan.summary.get(&s).is_some_and(|x| x.found > 0);
        let before = serde_json::to_string(&self.settings).unwrap_or_default();
        if has(Stream::Photos) {
            loop {
                let s = &self.settings.photos;
                let r = MessageDialog::new()
                    .set_title(format!("{APP} — photos"))
                    .set_description(format!(
                        "Photos go to:\n{}\n\nKeep the camera JPEG next to each RAW?\n(JPEGs without a RAW are always kept.)",
                        s.dest.as_ref().map(|d| d.display().to_string()).unwrap_or("(not set)".into())
                    ))
                    .set_buttons(MessageButtons::YesNoCancelCustom("RAW + JPEG".into(), "RAW only".into(), "Change folder…".into()))
                    .show();
                match r {
                    MessageDialogResult::Custom(c) if c == "RAW + JPEG" => {
                        self.settings.photos.keep_companions = true;
                        self.settings.photos.enabled = true;
                        break;
                    }
                    MessageDialogResult::Custom(c) if c == "RAW only" => {
                        self.settings.photos.keep_companions = false;
                        self.settings.photos.enabled = true;
                        break;
                    }
                    MessageDialogResult::Custom(_) => {
                        if let Some(d) = pick_folder("Where should photos go?", &self.settings.photos.dest) {
                            self.settings.photos.dest = Some(d);
                        }
                    }
                    _ => break,
                }
            }
        }
        if has(Stream::Videos) {
            loop {
                let s = &self.settings.videos;
                let r = MessageDialog::new()
                    .set_title(format!("{APP} — videos"))
                    .set_description(format!(
                        "Videos go to:\n{}\n\nImport videos from this card?",
                        s.dest.as_ref().map(|d| d.display().to_string()).unwrap_or("(not set)".into())
                    ))
                    .set_buttons(MessageButtons::YesNoCancelCustom("Import videos".into(), "Skip videos".into(), "Change folder…".into()))
                    .show();
                match r {
                    MessageDialogResult::Custom(c) if c == "Import videos" => {
                        self.settings.videos.enabled = self.settings.videos.dest.is_some();
                        break;
                    }
                    MessageDialogResult::Custom(c) if c == "Skip videos" => {
                        self.settings.videos.enabled = false;
                        break;
                    }
                    MessageDialogResult::Custom(_) => {
                        if let Some(d) = pick_folder("Where should videos go?", &self.settings.videos.dest) {
                            self.settings.videos.dest = Some(d);
                        }
                    }
                    _ => break,
                }
            }
        }
        let _ = self.settings.save();
        self.refresh();
        // Always re-plan after "Change…" so the user sees the new summary.
        let _ = before;
        true
    }

    fn start_import(&mut self, root: PathBuf, plan: Plan) {
        let progress = Arc::new(Progress::default());
        self.progress = Some(progress.clone());
        let mut dirs: Vec<PathBuf> = plan.copies.iter().filter_map(|c| c.target.parent().map(Path::to_path_buf)).collect();
        dirs.dedup();
        self.set_busy(Busy::Importing, "Importing…");
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let out = plan::execute(plan, &progress);
            let _ = p.send_event(Ev::Done(root, out, dirs));
        });
    }

    fn done(&mut self, root: PathBuf, out: Outcome, dirs: Vec<PathBuf>) {
        self.progress = None;
        self.set_busy(Busy::Idle, "");
        let mut text = format!("Imported {} files ({}) from {}.", out.copied, human_bytes(out.bytes), root.display());
        if out.cancelled {
            text += "\n\nCancelled — insert the card again to finish (already-copied files are skipped).";
        }
        if !out.errors.is_empty() {
            text += &format!("\n\n{} files failed:\n", out.errors.len());
            for (p, e) in out.errors.iter().take(8) {
                text += &format!("• {}: {e}\n", p.file_name().unwrap_or_default().to_string_lossy());
            }
            text += "Re-insert the card to retry just those.";
        }
        let r = MessageDialog::new()
            .set_title(APP)
            .set_level(if out.errors.is_empty() { MessageLevel::Info } else { MessageLevel::Warning })
            .set_description(text)
            .set_buttons(MessageButtons::OkCancelCustom("Open folder".into(), "Close".into()))
            .show();
        if matches!(r, MessageDialogResult::Custom(ref s) if s == "Open folder") {
            // The parent of the day folders (e.g. Photos/2026) shows them all.
            if let Some(d) = dirs.first() {
                open_path(d.parent().unwrap_or(d));
            }
        }
        self.ui.status.set_text(format!("{} — imported {}", root.display(), out.copied));
    }

    fn menu(&mut self, e: MenuEvent) -> bool {
        let id = e.id();
        let u = &self.ui;
        if id == u.quit.id() {
            if let Some(p) = &self.progress {
                p.cancel.store(true, Ordering::Relaxed);
            }
            return true;
        } else if id == u.import_now.id() {
            if let Some(c) = self.cards.first().cloned() {
                self.start_scan(c);
            }
        } else if id == u.cancel.id() {
            if let Some(p) = &self.progress {
                p.cancel.store(true, Ordering::Relaxed);
            }
        } else if id == u.photos_dest.id() {
            if let Some(d) = pick_folder("Where should photos go?", &self.settings.photos.dest) {
                self.settings.photos.dest = Some(d);
                self.settings.photos.enabled = true;
            }
        } else if id == u.videos_dest.id() {
            if let Some(d) = pick_folder("Where should videos go?", &self.settings.videos.dest) {
                self.settings.videos.dest = Some(d);
                self.settings.videos.enabled = true;
            }
        } else if id == u.photos_on.id() {
            self.settings.photos.enabled = u.photos_on.is_checked();
        } else if id == u.photos_jpeg.id() {
            self.settings.photos.keep_companions = u.photos_jpeg.is_checked();
        } else if id == u.videos_on.id() {
            self.settings.videos.enabled = u.videos_on.is_checked();
            if self.settings.videos.enabled && self.settings.videos.dest.is_none() {
                self.settings.videos.dest = pick_folder("Where should videos go?", &None);
                self.settings.videos.enabled = self.settings.videos.dest.is_some();
            }
        } else if id == u.videos_xml.id() {
            self.settings.videos.keep_companions = u.videos_xml.is_checked();
        } else if id == u.confirm.id() {
            self.settings.confirm = u.confirm.is_checked();
        } else if id == u.autostart.id() {
            set_autostart(u.autostart.is_checked());
            u.autostart.set_checked(autostart_enabled());
        } else if id == u.open_photos.id() {
            if let Some(d) = &self.settings.photos.dest {
                open_path(d);
            }
        } else if id == u.open_videos.id() {
            if let Some(d) = &self.settings.videos.dest {
                open_path(d);
            }
        } else if id == u.edit_settings.id() {
            let _ = self.settings.save();
            let p = Settings::path();
            #[cfg(windows)]
            let _ = std::process::Command::new("notepad").arg(&p).spawn();
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg("-t").arg(&p).spawn();
            return false;
        }
        let _ = self.settings.save();
        self.refresh();
        false
    }
}

// ---------- start at login ----------

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn autostart_enabled() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(APP))
        .is_ok()
}

#[cfg(windows)]
fn set_autostart(on: bool) {
    use winreg::{RegKey, enums::*};
    if let Ok((k, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY) {
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let _ = k.set_value(APP, &format!("\"{}\"", exe.display()));
            }
        } else {
            let _ = k.delete_value(APP);
        }
    }
}

#[cfg(target_os = "macos")]
fn launch_agent() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join("Library/LaunchAgents/io.github.siftshot.plist")
}

#[cfg(target_os = "macos")]
fn autostart_enabled() -> bool {
    launch_agent().exists()
}

#[cfg(target_os = "macos")]
fn set_autostart(on: bool) {
    let p = launch_agent();
    if on {
        let exe = std::env::current_exe().unwrap_or_default();
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>io.github.siftshot</string>
<key>ProgramArguments</key><array><string>{}</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>"#,
            exe.display()
        );
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, plist);
    } else {
        let _ = std::fs::remove_file(p);
    }
}
