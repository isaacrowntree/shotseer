// Shotseer desktop app: tray + one window (import view, library browser, settings).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod cull;
mod develop;
#[cfg(feature = "e2e")]
mod e2e_bridge;
mod events;
mod find;
mod import;
mod lens;
mod library;
mod logging;
mod looks;
mod media;
mod mobile;
mod open;
mod paths;
mod people;
mod perf;
mod places;
mod platform;
mod prelude;
mod publish;
mod settings;
mod share;
mod sync;
mod tether;
mod thumbs;
mod tidy;
mod tools;
mod tray;
mod update;
mod updates;

use prelude::*;

/// Started as `shotseer` (lowercase) means the CLI was wanted: on a case-insensitive disk (macOS,
/// Windows) a build's `target/release/shotseer` and this app's `Shotseer` are one file, so building
/// the app replaces the CLI there, and running it would open the app (and start tethering) instead
/// of answering. The installed app is always started as `Shotseer`. Hand over to the CLI the build
/// sets aside (`target/shotseer-cli`, see xtask) when it's there; else say what happened.
fn cli_by_mistake() {
    let Some(arg0) = std::env::args_os().next() else { return };
    let p = std::path::PathBuf::from(&arg0);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if stem != "shotseer" {
        return;
    }
    let exe = std::env::current_exe().unwrap_or(p);
    let aside = exe.parent().and_then(|d| d.parent()).map(|t| t.join(if cfg!(windows) { "shotseer-cli.exe" } else { "shotseer-cli" }));
    if let Some(cli) = aside.filter(|c| c.is_file()) {
        let status = std::process::Command::new(&cli).args(std::env::args_os().skip(1)).status();
        match status {
            Ok(s) => std::process::exit(s.code().unwrap_or(1)),
            Err(e) => eprintln!("shotseer: couldn't run {}: {e}", cli.display()),
        }
    } else {
        eprintln!(
            "shotseer: this is the Shotseer app, not the CLI: on this disk the two share a file name, and building the \
             app replaced the CLI. Run `cargo build --release --bin shotseer` again, or use target/shotseer-cli after \
             `cargo xtask mac-install`."
        );
    }
    std::process::exit(2);
}

/// One card's scan: its photos and clips, and everything else on it.
pub(crate) type CardScan = (Vec<Item>, Vec<card::Leftover>);

#[derive(Default)]
pub(crate) struct AppState {
    pub(crate) cards: Mutex<Vec<PathBuf>>,
    /// Each card's photos and clips, and everything else on it (stream SAFE-CARD), by mount path:
    /// dropped when that card leaves or another card takes its place.
    pub(crate) scans: Mutex<HashMap<PathBuf, CardScan>>,
    pub(crate) progress: Mutex<Option<Arc<Progress>>>,
    pub(crate) merge_plan: Mutex<Option<(shotseer::merge::MergePlan, shotseer::merge::MergeOptions, Option<PathBuf>)>>,
    /// A file/folder asked to be opened (Explorer menu, shotseer:// link) before the UI was ready.
    pub(crate) pending_open: Mutex<Option<open::OpenRequest>>,
    pub(crate) cull_cache: Mutex<Option<shotseer::cull::Cache>>,
    /// Main library: the pairing code window and the Bonjour advertisement (kept alive while main).
    pub(crate) pair: Arc<Mutex<shotseer::sync::PairWindow>>,
    pub(crate) mdns: Mutex<Option<mdns_sd_handle::Handle>>,
    pub(crate) sync_cancel: Arc<std::sync::atomic::AtomicBool>,
    /// The camera FTP receiver (tethered shooting).
    pub(crate) tether: tether::Tether,
}

/// Holds the Bonjour advertisement; dropping it stops advertising.
pub(crate) mod mdns_sd_handle {
    pub struct Handle(pub mdns_sd::ServiceDaemon);
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = self.0.shutdown();
        }
    }
}

/// Every command's result: a failure is a [`Problem`] (ADR 0030), worded by the UI's messages table.
pub(crate) type Res<T> = Result<T, Problem>;
pub(crate) use shotseer::problem::{Problem, ProblemKind};
/// Any error as a [`Problem`]: classified by its kind, the raw chain kept for Details.
pub(crate) fn err<E: Into<anyhow::Error>>(e: E) -> Problem {
    Problem::of(&e.into())
}

/// Every module's commands, in one line: each module lists its own (`<module>_commands!`, next to the
/// commands), so adding a command never edits a shared list. The `commands_registered` test checks
/// that every `#[tauri::command]` in app/src is in one of them.
macro_rules! every_command {
    ($end:ident) => {
        join_commands!($end [] settings::settings_commands updates::updates_commands media::media_commands sync::sync_commands tether::tether_commands tidy::tidy_commands logging::logging_commands platform::platform_commands import::import_commands library::library_commands open::open_commands cull::cull_commands ai::ai_commands find::find_commands develop::develop_commands lens::lens_commands perf::perf_commands thumbs::thumbs_commands people::people_commands places::places_commands tools::tools_commands publish::publish_commands looks::looks_commands share::share_commands mobile::mobile_commands)
    };
}

/// Hands the list built so far to the next module's macro, which appends its commands; at the end,
/// gives the whole list to `$end`.
macro_rules! join_commands {
    ($end:ident [$($done:tt)*]) => {
        $end!($($done)*)
    };
    ($end:ident [$($done:tt)*] $m:ident::$list:ident $($rest:tt)*) => {
        crate::$m::$list!(join_commands $end [$($done)*] $($rest)*)
    };
}

macro_rules! collect_commands {
    ($($t:tt)*) => {
        tauri_specta::collect_commands![$($t)*]
    };
}

/// Every command and event the UI uses. `cargo test` writes their TypeScript (and every type they
/// carry) into `frontend/src/lib/bindings.ts`: see the `bindings` test below.
fn specta() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::new()
        .commands(every_command!(collect_commands))
        .events(events::all())
        // Tables defined once in Rust (stream D): the develop panel's sliders, the process versions
        // gldevelop.ts mirrors, the export presets and the copy dialog's tools.
        .constant("SLIDERS", shotseer::develop::SLIDERS)
        .constant("PROCESSES", shotseer::develop::PROCESSES)
        .constant("PROCESS", shotseer::develop::PROCESS)
        .constant("EXPORT_PRESETS", shotseer::develop::export::PRESETS)
        .constant("COPY_TOOLS", shotseer::develop::history::COPY_TOOLS)
        // The file formats Shotseer knows, by extension (media::FORMATS).
        .constant("MEDIA_FORMATS", shotseer::media::FORMATS)
        // Sizes and counts are far below 2^53; they've always been plain numbers in the UI.
        .dangerously_cast_bigints_to_number()
        // Floats as `number`: shotseer never sends NaN or infinity (serde_json would make them null).
        .semantic_types(specta_typescript::semantic::Configuration::empty().enable_lossless_floats())
}

fn main() {
    cli_by_mistake();
    perf::init(); // SHOTSEER_PERF trace (no-op when unset)
    // Velopack's install / update / uninstall hooks run (and exit) here, before anything else.
    update::velopack_hooks(unregister_explorer_menu, cli_on_path);
    if std::env::args().any(|a| a == "--update-now") {
        update::update_now_and_exit();
    }
    #[cfg(windows)]
    // SAFETY: SetErrorMode only changes this process's error-dialog flags; no pointers.
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode};
        // Never pop "There is no disk in the drive" while probing card readers.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
    // The product's old name (shotseer::old_name): settings, data, caches, logs, keychain entries and the
    // libraries in Settings move once, before anything opens them (an installed release build only).
    let renamed = shotseer::old_name::at_start();
    // stream ONBOARD: stderr into the log file on every OS when nothing else takes it (Windows had
    // none), and a crash report for any panic.
    logging::start_log();
    logging::install_crash_handler();
    if let Some(m) = &renamed {
        shotseer::old_name::log_user(m);
    }
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    leave_cards();
    let pool = thumbs::Pool::new();
    let specta = specta();

    let mut builder = tauri::Builder::default();
    // One Shotseer at a time, except under test (SHOTSEER_TEST_INSTANCE), so UI tests never touch the user's running app.
    if std::env::var_os("SHOTSEER_TEST_INSTANCE").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A second launch (Explorer menu, link) hands its arguments to the running Shotseer.
            // shotseer:// links also reach the deep-link plugin's on_open_url (single-instance's
            // deep-link feature), which handles them: skip them here so a link opens once.
            let is_link = |a: &String| a.trim().trim_matches('"').get(..9).is_some_and(|s| s.eq_ignore_ascii_case("shotseer:"));
            let had_link = args.iter().skip(1).any(is_link);
            let args: Vec<String> = args.into_iter().skip(1).filter(|a| !is_link(a)).collect();
            // Checking a path touches the disk (a sleeping drive takes seconds): off the main thread.
            let app = app.clone();
            std::thread::spawn(move || match args.iter().find_map(|a| resolve_open(a)) {
                Some((p, v)) => request_open(&app, p, v),
                None if !had_link => show_main(&app),
                None => {}
            });
        }));
    }
    // "Start with Windows" through the Run key; macOS uses Login Items (SMAppService, platform/macos.rs).
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])));
    }
    if let Some(p) = perf::plugin() {
        builder = builder.plugin(p);
    }
    // Shotseer can't run without its window: a failure here panics into the crash report (logging.rs).
    #[expect(clippy::expect_used, reason = "nothing to fall back to: the crash handler reports it")]
    builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_decorum::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, request, responder| pool.serve(request, responder))
        .register_asynchronous_uri_scheme_protocol("tile", |_ctx, request, responder| places::serve_tile(request, responder))
        .invoke_handler(serial_writes(specta.invoke_handler()))
        .setup(move |app| {
            specta.mount_events(app);
            media::start();
            update::spawn_checker(app.handle().clone());
            // Every start puts the CLI folder on PATH (idempotent; takes an older install's app folder off).
            #[cfg(windows)]
            if update::installed() {
                cli_on_path(true);
            }
            apply_role(app.handle());
            spawn_home_watch(app.handle().clone());
            tether::apply_tether(app.handle());
            mobile::start(app.handle()); // stream PHONE: serves the phone library while it's on
            tidy::watch_lightroom_held(app.handle());
            develop::watch_saved_edits(app.handle());
            develop::watch_mattes(app.handle());
            // Test builds only (feature `e2e`): the UI test's bridge, when the test asks for it.
            #[cfg(feature = "e2e")]
            e2e_bridge::start(app.handle());
            // Only a real install registers itself with the OS (a dev build or a test run must never
            // repoint the user's links, menus or login item at itself).
            let real = update::installed() && std::env::var_os("SHOTSEER_TEST_INSTANCE").is_none();
            // Keep "Start with Windows" pointing at this install (the installer's path, kept across updates).
            #[cfg(not(target_os = "macos"))]
            if real {
                use tauri_plugin_autostart::ManagerExt;
                let al = app.autolaunch();
                if al.is_enabled().unwrap_or(false) {
                    let _ = al.enable();
                }
            }
            // stream MAC: the old LaunchAgent becomes a Login Item; downloads stay out of Time Machine.
            #[cfg(target_os = "macos")]
            if real {
                retire_launch_agent(app.handle());
                exclude_downloads_from_backup();
            }
            // Windows 11: our own title bar with native-style caption buttons (Snap Layouts) over Mica.
            // macOS: traffic lights inset into our bar. Linux keeps its native frame.
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(w) = app.get_webview_window("main") {
                use tauri_plugin_decorum::WebviewWindowExt;
                #[cfg(windows)]
                let _ = w.create_overlay_titlebar();
                #[cfg(target_os = "macos")]
                let _ = w.set_traffic_lights_inset(14.0, 20.0);
            }
            #[cfg(target_os = "macos")]
            mac_menu(app)?;
            // No cards yet: looking would wait on every drive (a sleeping one takes seconds). The
            // card watcher's first pass, a moment later, fills them in.
            let menu = tray_menu(app.handle(), &[])?;
            // macOS: a monochrome "template" icon the menu bar tints for light/dark; elsewhere the app icon.
            // With a dot while an update waits (stream ONBOARD, J12-02).
            let tray_icon = tray_icon_now(app.handle()).ok_or("the tray icon didn't decode")?;
            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(cfg!(target_os = "macos"))
                .tooltip(if update::pending() == Default::default() {
                    "Shotseer: waiting for a camera card"
                } else {
                    "Shotseer: updates available"
                })
                .menu(&menu)
                // macOS: a menu bar extra opens its menu on click. Windows: click opens the window, right-click the menu.
                .show_menu_on_left_click(cfg!(target_os = "macos"))
                .on_menu_event(|app, e| on_tray_menu(app, e.id.as_ref()))
                .on_tray_icon_event(|tray, e| {
                    #[cfg(target_os = "macos")]
                    let _ = (&tray, &e);
                    #[cfg(not(target_os = "macos"))]
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            if start_hidden && let Some(w) = app.get_webview_window("main") {
                let _ = w.hide();
            }
            spawn_card_watcher(app.handle().clone(), start_hidden);
            if let Some(lib) = Settings::load().photos.dest.filter(|d| d.is_dir()) {
                thumbs::warm_library(lib);
            }
            spawn_indexer(app.handle().clone());
            // Opened with a file/folder/link on the command line?
            // Checking the path touches the disk: off the main thread (request_open stores it for
            // a UI that isn't listening yet).
            let args: Vec<String> = std::env::args().skip(1).collect();
            if !args.is_empty() {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    if let Some((p, v)) = args.iter().find_map(|a| resolve_open(a)) {
                        request_open(&handle, p, v);
                    }
                });
            }
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                if real {
                    let _ = app.deep_link().register_all();
                }
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |e| {
                    // Checking the path touches the disk: off the main thread.
                    let (handle, urls) = (handle.clone(), e.urls().iter().map(|u| u.to_string()).collect::<Vec<_>>());
                    std::thread::spawn(move || {
                        if let Some((p, v)) = urls.iter().find_map(|u| resolve_open(u)) {
                            request_open(&handle, p, v);
                        }
                    });
                });
            }
            #[cfg(windows)]
            if real {
                register_explorer_menu();
            }
            perf::mark("setup_done", &[]);
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the window keeps shotseer in the tray, watching for cards.
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                // The first time, the window stays and says so (stream ONBOARD, J1-07).
                if settings::first_close(w.app_handle()) {
                    return;
                }
                let _ = w.hide();
                window_hidden(w.app_handle()); // macOS: out of the Dock and ⌘Tab until shown again
            }
        })
        .build(perf::context(tauri::generate_context!()))
        .expect("error while building shotseer")
        .run(move |_app, _event| {
            // Quitting mid-import lets the file being copied finish (no half file, a correct ledger):
            // Shotseer's own Quit and app.exit arrive as ExitRequested (held while it finishes);
            // macOS's terminate (⌘Q, Dock › Quit, logout, restart) and Windows' session end arrive
            // only as Exit, just before the process ends, so that one waits right there.
            match &_event {
                tauri::RunEvent::ExitRequested { api, .. } => on_exit_requested(_app, api),
                tauri::RunEvent::Exit => {
                    mobile::stop_for_exit(); // cloudflared ends with Shotseer
                    finish_for_exit(_app)
                }
                _ => {}
            }
            // stream MAC: once launched, the Finder service and Dock menu, then show the window
            // (macOS keeps it hidden until here) unless started hidden or as a login item.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Ready = &_event {
                install_mac_hooks(_app);
                finish_launch(_app, start_hidden);
            }
            // macOS: clicking the Dock icon with the window closed brings it back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = &_event {
                show_main(_app);
            }
            // macOS delivers Finder "Open With" and double-clicks as Opened events, not arguments.
            // Only file:// here: shotseer:// links arrive as Opened too, and the deep-link plugin
            // already hands those to on_open_url.
            // As on Windows' command line: checked off the main thread (a sleeping drive takes seconds).
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &_event {
                let paths: Vec<String> = urls
                    .iter()
                    .filter(|u| u.scheme() == "file")
                    .filter_map(|u| u.to_file_path().ok())
                    .map(|p| p.display().to_string())
                    .collect();
                let app = _app.clone();
                std::thread::spawn(move || {
                    if let Some((p, v)) = paths.iter().find_map(|a| resolve_open(a)) {
                        request_open(&app, p, v);
                    }
                });
            }
        });
}

#[cfg(test)]
mod commands {
    /// Every command's name, as registered.
    macro_rules! command_names {
        ($($($seg:ident)::+),* $(,)?) => {
            [$(stringify!($($seg)::+)),*]
        };
    }

    /// Every `#[tauri::command]` in app/src (any OS's file) is in a module's command list, once.
    #[test]
    fn commands_registered() {
        let registered: Vec<&str> = every_command!(command_names).iter().map(|p| p.rsplit("::").next().unwrap_or(p).trim()).collect();
        let mut seen = std::collections::BTreeSet::new();
        for name in &registered {
            assert!(seen.insert(*name), "{name} is registered twice");
        }
        let mut declared = std::collections::BTreeSet::new();
        for f in walkdir::WalkDir::new("src").into_iter().filter_map(Result::ok) {
            if f.path().extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(f.path()).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                if !l.trim_start().starts_with("#[tauri::command") {
                    continue;
                }
                // The function after the attributes and doc comments.
                let name = lines[i + 1..].iter().find_map(|l| {
                    let rest = l.split_once("fn ")?.1;
                    Some(rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).next()?.to_string())
                });
                declared.insert(name.unwrap_or_default());
            }
        }
        let missing: Vec<_> = declared.iter().filter(|d| !seen.contains(d.as_str())).collect();
        assert!(missing.is_empty(), "commands not in any <module>_commands! list: {missing:?}");
        assert!(declared.len() > 100, "found only {} commands: is the scan still reading app/src?", declared.len());
    }
}

#[cfg(test)]
mod bindings {
    /// Writes the frontend's typed commands, events and types (`app/frontend/src/lib/bindings.ts`).
    /// `cargo xtask check` and CI fail if the committed file differs.
    #[test]
    fn bindings() {
        let ts = specta_typescript::Typescript::default()
            .header("// Generated from the Rust commands, events and types by `cargo test` (tauri-specta). Don't edit.");
        // Tests run in the crate's folder (also as a Windows binary under WSL, where absolute Linux paths don't exist).
        super::specta().export(ts, "frontend/src/lib/bindings.ts").expect("write bindings.ts");
    }
}
