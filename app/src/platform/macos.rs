//! macOS: the menu bar (stream G) and ejecting cards; below the menus, stream MAC's parts: the login
//! item, Dock presence and Dock menu, the Finder service, privacy (Removable Volumes) and card events.

use crate::prelude::*;

/// Eject the volume at `root` the way Finder does: through DiskArbitration, which names the app
/// that refused (`diskutil eject` when the Apple routes are off).
pub(crate) fn eject_volume(root: &Path) -> Result<(), EjectRefused> {
    if !shotseer::apple::enabled() {
        let ok = std::process::Command::new("diskutil").arg("eject").arg(root).status().is_ok_and(|s| s.success());
        return if ok { Ok(()) } else { Err(EjectRefused::default()) };
    }
    shotseer::apple::volumes::eject(root).map_err(|r| EjectRefused { holder: r.holder })
}

pub(crate) fn unregister_explorer_menu() {}

/// Link /usr/local/bin/shotseer to the CLI inside the app bundle, as VS Code's "Install 'code'
/// command" does. macOS asks for an administrator password (the folder belongs to the system).
fn install_cli() -> Result<(), String> {
    // A copy running from the DMG or from App Translocation's random folder would leave a link
    // that breaks as soon as the DMG is ejected or the app moved.
    if !crate::update::installed() {
        return Err("Move Shotseer to Applications first, then open it from there.".into());
    }
    let cli = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("shotseer-cli");
    if !cli.is_file() {
        return Err("shotseer-cli isn't in this copy of Shotseer".into());
    }
    // The path goes in as an argument and is shell-quoted by AppleScript itself, never spliced in.
    let out = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script \"mkdir -p /usr/local/bin && ln -sf \" & quoted form of (item 1 of argv) & \" /usr/local/bin/shotseer\" with administrator privileges",
            "-e",
            "end run",
        ])
        .arg(&cli)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// Windows only (macOS has Install Command Line Tool in the Shotseer menu).
pub(crate) fn cli_on_path(_add: bool) {}

/// The Mac menu bar, Chrome-style: full menus that do real things while Shotseer is the active app.
/// The menu bar icon (`tray`) stays minimal (open, cards, quit) so nothing lives in two places.
/// Items that act in the UI reach it as a "menu" event with the item's id.
pub(crate) fn mac_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{AboutMetadata, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let item = |id: &str, label: &str, key: &str| MenuItemBuilder::with_id(id, label).accelerator(key).build(app);
    let plain = |id: &str, label: &str| MenuItemBuilder::with_id(id, label).build(app);
    let about = AboutMetadata { comments: Some("Import camera cards, sift and keep your photos.".into()), ..Default::default() };
    let shotseer = SubmenuBuilder::new(app, "Shotseer")
        .about(Some(about))
        .item(&plain("updates", "Check for Updates…")?)
        .item(&plain("install-cli", "Install Command Line Tool…")?)
        .separator()
        .item(&item("settings", "Settings…", "Cmd+,")?)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&item("import", "Import from Card…", "Shift+Cmd+I")?) // as in Lightroom and Photos (⌘I is Get Info)
        .item(&item("open-folder", "Open Folder…", "Cmd+O")?)
        .separator()
        .item(&item("sync", "Main Library & Travel…", "Shift+Cmd+S")?)
        .separator()
        // The view on screen's rejects, to the Trash with a confirm and Put back (never a key, D4).
        .item(&plain("trash-rejects", "Move Rejects to Trash…")?)
        .separator()
        .close_window()
        .build()?;
    // Stream G: Find (⌘F, J4-11) focuses the search box, as Finder and Lightroom's Text filter do.
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .item(&item("find", "Find…", "Cmd+F")?)
        .build()?;
    // Stream DUST (ADR 0007): sensor dust, findable from the menu bar too (in Edit: Shift+Q, A; keys.ts).
    // No key equivalents here: a plain letter as one would be taken from text fields.
    let photo = SubmenuBuilder::new(app, "Photo")
        .item(&plain("find-dust", "Find Dust Spots")?)
        .item(&plain("dust-visualize", "Visualize Spots")?)
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item("view-photos", "Photos", "Cmd+1")?)
        .item(&item("view-videos", "Videos", "Cmd+2")?)
        .separator()
        .item(&item("bigger", "Bigger Thumbnails", "Cmd+=")?)
        .item(&item("smaller", "Smaller Thumbnails", "Cmd+-")?)
        .separator()
        // Lightroom's ⌘0; the loupe and Edit show or hide the histogram window (keys.ts "histogram").
        .item(&item("histogram", "Histogram", "Cmd+0")?)
        .separator()
        .fullscreen()
        .build()?;
    let go = SubmenuBuilder::new(app, "Go")
        .item(&item("back", "Back", "Cmd+[")?)
        .item(&item("forward", "Forward", "Cmd+]")?)
        .separator()
        .item(&plain("collections", "Collections")?)
        .build()?;
    let window =
        SubmenuBuilder::new(app, "Window").minimize().maximize().separator().close_window().separator().bring_all_to_front().build()?;
    // The other shortcuts are the app's own (app/frontend/src/lib/keys.ts); ⌘/ lists them all.
    // stream ONBOARD (J12-04): Report a Problem… and Show Logs.
    let help = SubmenuBuilder::new(app, "Help")
        .item(&item("shortcuts", "Keyboard Shortcuts", "Cmd+/")?)
        .separator()
        .item(&plain("report-problem", "Report a Problem…")?)
        .item(&plain("show-logs", "Show Logs")?)
        .build()?;
    // Tell macOS which menus these are: it lists open windows in Window, and adds menu search to Help.
    window.set_as_windows_menu_for_nsapp()?;
    help.set_as_help_menu_for_nsapp()?;
    let menu = MenuBuilder::new(app).items(&[&shotseer, &file, &edit, &photo, &view, &go, &window, &help]).build()?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        let id = e.id().as_ref();
        if id == "install-cli" {
            // The password prompt can sit there for minutes: not on the main thread.
            let app = app.clone();
            std::thread::spawn(move || {
                let msg = match install_cli() {
                    Ok(()) => "Installed: type `shotseer` in Terminal.".to_string(),
                    Err(e) => format!("Couldn't install the command line tool: {e}"),
                };
                let _ = ToastEvent(msg).emit(&app);
            });
            return;
        }
        const UI: &[&str] = &[
            "settings",
            "updates",
            "import",
            "open-folder",
            "sync",
            "view-photos",
            "view-videos",
            "bigger",
            "smaller",
            "histogram",
            "back",
            "forward",
            "shortcuts",
            "report-problem",
            "show-logs",
            "find",
            "collections",
            "trash-rejects",
            "find-dust",
            "dust-visualize",
        ];
        if UI.contains(&id) {
            show_main(app);
            let _ = MenuEvent(id.to_string()).emit(app);
        }
    });
    Ok(())
}

// ======================================================================================
// Stream MAC (non-menu parts). Each OS integration degrades instead of failing (ADR 0001):
// SMAppService failing → login item off with a sentence; DiskArbitration failing → the 2 s poll.
// ======================================================================================

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem, NSPasteboard};
use objc2_foundation::{NSArray, NSObjectProtocol, NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

static APP: OnceLock<AppHandle> = OnceLock::new();

// ---------- Dock presence (M14) ----------

/// The window was shown: Shotseer is a regular app (Dock icon, ⌘Tab, menu bar).
pub(crate) fn window_shown(app: &AppHandle) {
    WINDOW_SHOWN.store(true, Ordering::SeqCst);
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
}

/// The window was hidden or closed: Shotseer lives in the menu bar only (no Dock icon, not in ⌘Tab).
pub(crate) fn window_hidden(app: &AppHandle) {
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

// ---------- login item (M13) ----------

/// Was this launch macOS opening Shotseer at login? (The login item can't pass `--hidden`; the
/// launch Apple Event says so instead.) Only meaningful while the app finishes launching (Ready).
fn launched_as_login_item() -> bool {
    use objc2_foundation::NSAppleEventManager;
    const OAPP: u32 = u32::from_be_bytes(*b"oapp");
    const PROP_DATA: u32 = u32::from_be_bytes(*b"prdt");
    const LOGIN_ITEM: u32 = u32::from_be_bytes(*b"lgit");
    // SAFETY: reading the current Apple Event on the main thread, while launching.
    unsafe {
        let Some(ev) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else { return false };
        // eventID / paramDescriptorForKeyword: (FourCharCodes; their typed bindings need CoreServices).
        let id: u32 = msg_send![&*ev, eventID];
        let prop: Option<Retained<objc2_foundation::NSAppleEventDescriptor>> = msg_send![&*ev, paramDescriptorForKeyword: PROP_DATA];
        id == OAPP && prop.is_some_and(|d| d.enumCodeValue() == LOGIN_ITEM)
    }
}

/// Decided once the app has finished launching: start hidden (login) or show the window.
static HIDDEN_START: (Mutex<Option<bool>>, std::sync::Condvar) = (Mutex::new(None), std::sync::Condvar::new());

/// At `RunEvent::Ready`: show the window (hidden in tauri.macos.conf.json so nothing flashes),
/// unless started with `--hidden` or as a login item; then Shotseer waits in the menu bar.
pub(crate) fn finish_launch(app: &AppHandle, start_hidden: bool) {
    let hidden = start_hidden || launched_as_login_item();
    *HIDDEN_START.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(hidden);
    HIDDEN_START.1.notify_all();
    let pending_open = app.state::<AppState>().pending_open.lock().unwrap_or_else(|p| p.into_inner()).is_some();
    if hidden && !pending_open {
        window_hidden(app);
    } else {
        show_main(app);
    }
}

/// Did Shotseer start hidden (at login)? Waits (up to 3 s) until launching has decided.
pub(crate) fn hidden_start() -> bool {
    let g = HIDDEN_START.0.lock().unwrap_or_else(|p| p.into_inner());
    let (g, _) = HIDDEN_START.1.wait_timeout_while(g, Duration::from_secs(3), |d| d.is_none()).unwrap_or_else(|p| p.into_inner());
    g.unwrap_or(false)
}

fn main_service() -> Retained<SMAppService> {
    // SAFETY: SMAppService class method, any thread.
    unsafe { SMAppService::mainAppService() }
}

/// Is Shotseer set to open at login (as System Settings › General › Login Items shows it)?
/// Read back from macOS every time: the user can switch it off there.
pub(crate) fn login_item_enabled(_app: &AppHandle) -> bool {
    // SAFETY: as above.
    unsafe { main_service().status() == SMAppServiceStatus::Enabled }
}

/// Words for the login item's state when it isn't simply on or off.
pub(crate) fn login_item_status_note(_app: &AppHandle) -> Option<String> {
    // SAFETY: SMAppService status of our own main app service; no preconditions.
    login_item_note(unsafe { main_service().status() })
}

fn login_item_note(status: SMAppServiceStatus) -> Option<String> {
    match status {
        SMAppServiceStatus::RequiresApproval => {
            Some("Waiting for your approval: System Settings › General › Login Items › Shotseer.".into())
        }
        SMAppServiceStatus::NotFound if crate::update::installed() => {
            Some("macOS can't find this copy of Shotseer for Login Items. Open it from Applications and try again.".into())
        }
        _ => None,
    }
}

/// Open at login on or off (SMAppService: listed under "Shotseer" in Login Items, removed with
/// the app). A refusal leaves it off and says why in a sentence.
pub(crate) fn set_login_item(app: &AppHandle, on: bool) -> Result<bool, String> {
    if !crate::update::installed() || std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() {
        return Err("Only Shotseer in Applications can open at login.".into());
    }
    let s = main_service();
    // SAFETY: SMAppService register/unregister; errors come back as NSError.
    let r = unsafe { if on { s.registerAndReturnError() } else { s.unregisterAndReturnError() } };
    if let Err(e) = r
        && on
    {
        return Err(format!("macOS didn't add Shotseer to Login Items: {}", e.localizedDescription()));
    }
    // SAFETY: SMAppService status of our own main app service; no preconditions.
    if on && unsafe { s.status() } == SMAppServiceStatus::RequiresApproval {
        // SAFETY: opens System Settings › Login Items.
        unsafe { SMAppService::openSystemSettingsLoginItems() };
    }
    Ok(login_item_enabled(app))
}

/// Before SMAppService, "Open at login" was a LaunchAgent plist (tauri-plugin-autostart). Remove
/// the one we wrote (it outlives the app and shows as "Background Items Added"); if it was on,
/// carry the choice over to Login Items. Only ever our own file: a `Shotseer.plist` whose program
/// is a Shotseer.app.
pub(crate) fn retire_launch_agent(app: &AppHandle) {
    let Some(home) = dirs::home_dir() else { return };
    let dir = home.join("Library/LaunchAgents");
    if let Some(plist) = our_launch_agent(&dir) {
        let _ = std::fs::remove_file(&plist);
        if !login_item_enabled(app) {
            let _ = set_login_item(app, true);
        }
    }
}

/// `<dir>/Shotseer.plist` if it is the LaunchAgent an older Shotseer wrote.
fn our_launch_agent(dir: &Path) -> Option<PathBuf> {
    let p = dir.join("Shotseer.plist");
    let text = std::fs::read_to_string(&p).ok()?;
    (text.contains("<string>Shotseer</string>") && text.contains("Shotseer.app/Contents/MacOS/Shotseer")).then_some(p)
}

// ---------- privacy: Removable Volumes (M16) ----------

static WINDOW_SHOWN: AtomicBool = AtomicBool::new(false);

/// May the card watcher look inside volumes yet? Reading a card's folders is what makes macOS ask
/// for *Removable Volumes*; a prompt from an app with no window is confusing. So: once the window
/// has been shown, or straight away when this library has imported before (the user has already
/// answered). Not during the first-run setup either: the prompt would land on top of it, and a
/// refusal's note would hide behind the sheet (stream ONBOARD, J1-10; the setup says it will ask).
pub(crate) fn may_read_cards() -> bool {
    static IMPORTED_BEFORE: OnceLock<bool> = OnceLock::new();
    (WINDOW_SHOWN.load(Ordering::SeqCst) && Settings::path().exists())
        || *IMPORTED_BEFORE.get_or_init(|| {
            let s = Settings::load();
            [s.photos.dest, s.videos.dest]
                .into_iter()
                .flatten()
                .any(|d| d.join(shotseer::library::STATE_DIR).join("imported.tsv").is_file())
        })
}

/// The volume macOS refuses to let Shotseer read (privacy, not file permissions), if any.
fn blocked_volume(roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().find(|r| std::fs::read_dir(r).is_err_and(|e| tcc_denied(&e))).cloned()
}

/// Privacy (TCC) refusals are EPERM; plain permission bits give EACCES.
fn tcc_denied(e: &std::io::Error) -> bool {
    const EPERM: i32 = 1;
    e.raw_os_error() == Some(EPERM)
}

/// Tell the UI when Shotseer isn't allowed to read cards (and when it is again).
pub(crate) fn check_card_access(app: &AppHandle) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let now = blocked_volume(&card::candidate_roots()).map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if *last != now {
        last.clone_from(&now);
        let _ = CardsBlockedEvent(now).emit(app);
    }
}

/// Opens System Settings › Privacy & Security › Files & Folders on a Mac; elsewhere nothing asks for
/// permission to read cards. (Same words on every OS: they go into bindings.ts.)
#[tauri::command]
#[specta::specta]
pub(crate) fn open_privacy_settings() -> Res<()> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders")
        .status()
        .map_err(err)
        .map(|_| ())
}

/// The screen's HDR headroom (ADR 0029): how far above SDR white it can show, as a factor (1: SDR), or
/// None where it can't be read. Only macOS reports it; elsewhere the preview stays SDR. (Same words on
/// every OS: they go into bindings.ts.)
// The main screen's EDR potential maximum (what it reaches once HDR content asks; the current value is
// 1 until then), else the current one. AppKit wants the main thread: asked there, answered here.
#[tauri::command]
#[specta::specta]
pub(crate) async fn display_headroom(app: AppHandle) -> Option<f32> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let h = MainThreadMarker::new().and_then(objc2_app_kit::NSScreen::mainScreen).map(|s| {
            let potential = s.maximumPotentialExtendedDynamicRangeColorComponentValue();
            potential.max(s.maximumExtendedDynamicRangeColorComponentValue()) as f32
        });
        let _ = tx.send(h);
    })
    .ok()?;
    rx.recv_timeout(Duration::from_secs(2)).ok().flatten().filter(|h| h.is_finite() && *h >= 1.0)
}

/// Wait for a card to come or go (DiskArbitration), at most `limit` (the poll).
pub(crate) fn wait_for_cards(seen: &mut u64, limit: Duration) {
    shotseer::apple::volumes::wait(seen, limit);
}

// ---------- Finder service and Dock menu (M20, M29) ----------

define_class!(
    // SAFETY: NSObject has no subclassing requirements; MacHooks has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ShotseerMacHooks"]
    struct MacHooks;

    // SAFETY: MacHooks is a plain NSObject subclass with no ivars: NSObjectProtocol holds for it.
    unsafe impl NSObjectProtocol for MacHooks {}

    impl MacHooks {
        /// Finder › right-click › Quick Actions/Services › Open in Shotseer (NSServices in Info.plist).
        #[unsafe(method(openInShotseer:userData:error:))]
        fn open_in_shotseer(&self, pb: &NSPasteboard, _data: Option<&NSString>, _error: *mut *mut NSString) {
            let classes = NSArray::from_slice(&[NSURL::class()]);
            // SAFETY: reading file URLs off the service's pasteboard.
            let urls = unsafe { pb.readObjectsForClasses_options(&classes, None) };
            let paths: Vec<PathBuf> = urls
                .into_iter()
                .flatten()
                .filter_map(|o| o.downcast::<NSURL>().ok())
                .filter_map(|u| u.to_file_path())
                .collect();
            if let (Some(app), Some(p)) = (APP.get().cloned(), paths.into_iter().next()) {
                // Checking the path touches the disk: off the main thread.
                std::thread::spawn(move || request_open(&app, p, None));
            }
        }

        /// A Dock menu item: its id is the item's represented object.
        #[unsafe(method(dockItem:))]
        fn dock_item(&self, item: &NSMenuItem) {
            let id = item.representedObject().and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string());
            if let (Some(app), Some(id)) = (APP.get(), id) {
                on_tray_menu(app, &id);
            }
        }
    }
);

thread_local! {
    static HOOKS: std::cell::OnceCell<Retained<MacHooks>> = const { std::cell::OnceCell::new() };
}

fn hooks(mtm: MainThreadMarker) -> Retained<MacHooks> {
    // SAFETY: `init` on a freshly allocated MacHooks (NSObject's initialiser), on the main thread (`mtm`).
    HOOKS.with(|h| h.get_or_init(|| unsafe { msg_send![MacHooks::alloc(mtm), init] }).clone())
}

/// The Dock icon's menu (right-click), at parity with the Windows tray menu: each inserted card,
/// Main Library and Travel, Settings. Built each time the Dock asks, so cards are current.
fn dock_menu(mtm: MainThreadMarker) -> Option<Retained<NSMenu>> {
    let app = APP.get()?;
    let target = hooks(mtm);
    let menu = NSMenu::new(mtm);
    let add = |title: &str, id: &str| {
        // SAFETY: plain NSMenuItem setup on the main thread.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(sel!(dockItem:)),
                &NSString::new(),
            );
            item.setTarget(Some(&target));
            item.setRepresentedObject(Some(&NSString::from_str(id)));
            menu.addItem(&item);
        }
    };
    let cards: Vec<PathBuf> = app.state::<AppState>().cards.lock().unwrap_or_else(|p| p.into_inner()).clone();
    for c in &cards {
        add(&format!("Import from {}…", card_info(c).label), &format!("card:{}", c.display()));
    }
    if !cards.is_empty() {
        menu.addItem(&NSMenuItem::separatorItem(mtm));
    }
    add("Main Library and Travel…", "tray-sync");
    add("Check for Updates…", "tray-updates");
    add("Settings…", "tray-settings");
    Some(menu)
}

/// `applicationDockMenu:` added to the app delegate (Tao's), which doesn't implement it.
unsafe extern "C-unwind" fn application_dock_menu(_this: *mut AnyObject, _sel: Sel, _app: *mut AnyObject) -> *mut NSMenu {
    let Some(mtm) = MainThreadMarker::new() else { return std::ptr::null_mut() };
    match dock_menu(mtm) {
        Some(m) => Retained::autorelease_return(m),
        None => std::ptr::null_mut(),
    }
}

/// Register the Finder service provider and the Dock menu. Call once the app is running (Ready).
pub(crate) fn install_mac_hooks(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let Some(mtm) = MainThreadMarker::new() else { return };
    let ns_app = NSApplication::sharedApplication(mtm);
    let target = hooks(mtm);
    // SAFETY: AppKit on the main thread. The provider is kept alive in HOOKS.
    unsafe {
        ns_app.setServicesProvider(Some(&target));
        objc2_app_kit::NSUpdateDynamicServices();
        if let Some(delegate) = ns_app.delegate() {
            let cls = (*Retained::as_ptr(&delegate).cast::<AnyObject>()).class();
            type DockMenuFn = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut NSMenu;
            let imp: DockMenuFn = application_dock_menu;
            objc2::ffi::class_addMethod(
                (cls as *const objc2::runtime::AnyClass).cast_mut(),
                sel!(applicationDockMenu:),
                std::mem::transmute::<DockMenuFn, objc2::runtime::Imp>(imp),
                c"@@:@".as_ptr(),
            );
        }
    }
}

/// Time Machine: keep re-downloadable components and models out of backups (M18).
pub(crate) fn exclude_downloads_from_backup() {
    std::thread::spawn(shotseer::apple::backup::exclude_downloads);
}

// The log file moved to logging.rs (stream ONBOARD: every OS has one now).

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_refusal_is_eperm_not_eacces() {
        assert!(tcc_denied(&std::io::Error::from_raw_os_error(1)));
        assert!(!tcc_denied(&std::io::Error::from_raw_os_error(13)), "a chmod 000 folder isn't a privacy refusal");
        assert!(!tcc_denied(&std::io::Error::from_raw_os_error(2)));
        // An unreadable folder by permission bits is not reported as blocked.
        let dir = tempfile_dir();
        let locked = dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(blocked_volume(&[locked.clone(), dir.clone()]), None);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retires_only_our_own_launch_agent() {
        let dir = tempfile_dir();
        assert_eq!(our_launch_agent(&dir), None);
        // What tauri-plugin-autostart (auto-launch) wrote for Shotseer.
        let ours = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>Label</key><string>Shotseer</string>
<key>ProgramArguments</key><array><string>/Applications/Shotseer.app/Contents/MacOS/Shotseer</string><string>--hidden</string></array>
<key>RunAtLoad</key><true/></dict></plist>"#;
        std::fs::write(dir.join("Shotseer.plist"), ours).unwrap();
        assert_eq!(our_launch_agent(&dir), Some(dir.join("Shotseer.plist")));
        // Someone else's file of the same name is left alone.
        std::fs::write(dir.join("Shotseer.plist"), ours.replace("Shotseer.app", "Other.app")).unwrap();
        assert_eq!(our_launch_agent(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn login_item_states_in_words() {
        assert!(login_item_note(SMAppServiceStatus::RequiresApproval).is_some_and(|s| s.contains("Login Items")));
        assert_eq!(login_item_note(SMAppServiceStatus::Enabled), None);
        assert_eq!(login_item_note(SMAppServiceStatus::NotRegistered), None);
    }

    fn tempfile_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("shotseer-mac-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

// ---------- Share… (stream G, J5-03) ----------

thread_local! {
    /// The share sheet on screen: AppKit doesn't keep the picker alive while it shows.
    static PICKER: std::cell::RefCell<Option<Retained<objc2_app_kit::NSSharingServicePicker>>> = const { std::cell::RefCell::new(None) };
}

/// Show the system share sheet (AirDrop, Mail, Messages, Photos…) for these files, anchored at the
/// middle of the window.
pub(crate) fn share(app: &AppHandle, files: Vec<PathBuf>) -> Result<(), String> {
    let w = app.get_webview_window("main").ok_or("The window isn't open")?;
    let ns_window = w.ns_window().map_err(|e| e.to_string())? as usize;
    app.run_on_main_thread(move || {
        use objc2::AnyThread;
        use objc2_app_kit::{NSSharingServicePicker, NSWindow};
        use objc2_foundation::{NSArray, NSPoint, NSRect, NSRectEdge, NSSize, NSString, NSURL};
        let Some(mtm) = MainThreadMarker::new() else { return };
        // SAFETY: Tauri's NSWindow pointer for the live main window, used on the main thread.
        let window: &NSWindow = unsafe { &*(ns_window as *const NSWindow) };
        let Some(view) = window.contentView() else { return };
        let urls: Vec<Retained<NSURL>> = files.iter().map(|p| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))).collect();
        let items: Retained<NSArray<objc2::runtime::AnyObject>> =
            NSArray::from_retained_slice(&urls.into_iter().map(|u| Retained::into_super(Retained::into_super(u))).collect::<Vec<_>>());
        // SAFETY: the items are file URLs, which the picker takes.
        let picker = unsafe { NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items) };
        let b = view.bounds();
        let at = NSRect::new(NSPoint::new(b.size.width / 2.0, b.size.height / 2.0), NSSize::new(1.0, 1.0));
        picker.showRelativeToRect_ofView_preferredEdge(at, &view, NSRectEdge::MinY);
        let _ = mtm;
        PICKER.with(|p| *p.borrow_mut() = Some(picker));
    })
    .map_err(|e| e.to_string())
}
