// Siftshot desktop app: tray + one window (import view, library browser, settings).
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
mod media;
mod open;
mod paths;
mod people;
mod perf;
mod platform;
mod prelude;
mod settings;
mod sync;
mod tether;
mod thumbs;
mod tidy;
mod tray;
mod update;
mod updates;

use prelude::*;

/// One card's scan: its photos and clips, and everything else on it.
pub(crate) type CardScan = (Vec<Item>, Vec<card::Leftover>);

#[derive(Default)]
pub(crate) struct AppState {
    pub(crate) cards: Mutex<Vec<PathBuf>>,
    /// Each card's photos and clips, and everything else on it (stream SAFE-CARD), by mount path:
    /// dropped when that card leaves or another card takes its place.
    pub(crate) scans: Mutex<HashMap<PathBuf, CardScan>>,
    pub(crate) progress: Mutex<Option<Arc<Progress>>>,
    pub(crate) merge_plan: Mutex<Option<(siftshot::merge::MergePlan, siftshot::merge::MergeOptions, Option<PathBuf>)>>,
    /// A file/folder asked to be opened (Explorer menu, siftshot:// link) before the UI was ready.
    pub(crate) pending_open: Mutex<Option<String>>,
    pub(crate) cull_cache: Mutex<Option<siftshot::cull::Cache>>,
    /// Main library: the pairing code window and the Bonjour advertisement (kept alive while main).
    pub(crate) pair: Arc<Mutex<siftshot::sync::PairWindow>>,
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

pub(crate) type Res<T> = Result<T, String>;
pub(crate) fn err<E: std::fmt::Display>(e: E) -> String {
    format!("{e:#}")
}

/// Every command and event the UI uses. `cargo test` writes their TypeScript (and every type they
/// carry) into `frontend/src/lib/bindings.ts`: see the `bindings` test below.
fn specta() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::new()
        .commands(tauri_specta::collect_commands![
            app_info,
            components_check,
            media::video_source,
            media::video_storyboard,
            sync_status,
            tether::tether_info,
            tether::tether_new_segment,
            tether::tether_name_segment,
            tether::tether_end_segments,
            tether::segment_rename,
            set_sync,
            pair_code,
            pair_code_left,
            list_merges,
            lightroom_catalogs,
            pick_catalog,
            lightroom_held_choice,
            rejects_to_trash_preview,
            rejects_to_trash,
            put_back,
            sidecars_preview,
            sidecars_write,
            storage_report,
            clear_cache,
            sync_forget,
            pair_with,
            sync_push,
            sync_cancel,
            sync_free,
            updates_check,
            updates::updates_pending,
            app_update_install,
            components_install,
            updates::components_cancel,
            updates::components_remove,
            updates::components_later,
            restart_app,
            settings::first_close_answer,
            settings::inspect_library,
            settings::lightroom_libraries,
            settings::export_settings,
            settings::import_settings,
            logging::problem_report,
            logging::open_problem_report,
            logging::show_logs,
            logging::show_data_folder,
            logging::crash_seen,
            save_settings,
            set_autostart,
            open_privacy_settings,
            pick_folder,
            free_space,
            reveal,
            open_path,
            exif,
            preview_import,
            start_import,
            cancel_import,
            save_import_log,
            eject_card,
            library_days,
            library_day,
            find_old_imports,
            plan_old_imports,
            run_merge,
            undo_merge,
            take_pending_open,
            ack_open,
            cull_day,
            cull_cancel,
            day_rename,
            set_flag,
            set_rating,
            set_label,
            ai_status,
            shot_tags,
            search_tag,
            find::search_any,
            find::find_similar,
            find::near_duplicates,
            find::collections_list,
            find::collection_save,
            find::collection_remove,
            find::collection_shots,
            find::photo_info,
            find::edit_keywords,
            find::set_iptc,
            find::offline_libraries,
            find::offline_day,
            develop_preview,
            get_edit,
            save_edit,
            auto_straighten,
            export_photos,
            lens_report,
            lens_correction,
            library_lenses,
            perf::perf_marks,
            develop::dust_photo,
            develop::remove_dust,
            develop::remove_dust_day,
            develop::dust_day,
            develop::dust_body_maps,
            thumbs::thumbs_leave,
            people::people_status,
            people::people_setup,
            people::people_list,
            people::person_faces,
            people::people_photos,
            people::people_shots,
            people::person_rename,
            people::person_hide,
            people::person_cover,
            people::people_merge,
            people::people_split,
            people::person_not,
            people::person_forget,
            people::people_forget_all,
        ])
        .events(events::all())
        // Sizes and counts are far below 2^53; they've always been plain numbers in the UI.
        .dangerously_cast_bigints_to_number()
        // Floats as `number`: siftshot never sends NaN or infinity (serde_json would make them null).
        .semantic_types(specta_typescript::semantic::Configuration::empty().enable_lossless_floats())
}

fn main() {
    perf::init(); // SIFTSHOT_PERF trace (no-op when unset)
    // Velopack's install / update / uninstall hooks run (and exit) here, before anything else.
    update::velopack_hooks(unregister_explorer_menu, cli_on_path);
    if std::env::args().any(|a| a == "--update-now") {
        update::update_now_and_exit();
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode};
        // Never pop "There is no disk in the drive" while probing card readers.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
    // stream ONBOARD: stderr into the log file on every OS when nothing else takes it (Windows had
    // none), and a crash report for any panic.
    logging::start_log();
    logging::install_crash_handler();
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    leave_cards();
    let pool = thumbs::Pool::new();
    let specta = specta();

    let mut builder = tauri::Builder::default();
    // One Siftshot at a time, except under test (SIFTSHOT_TEST_INSTANCE), so UI tests never touch the user's running app.
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A second launch (Explorer menu, link) hands its arguments to the running Siftshot.
            // siftshot:// links also reach the deep-link plugin's on_open_url (single-instance's
            // deep-link feature), which handles them: skip them here so a link opens once.
            let is_link = |a: &String| a.trim().trim_matches('"').get(..9).is_some_and(|s| s.eq_ignore_ascii_case("siftshot:"));
            let had_link = args.iter().skip(1).any(is_link);
            let args: Vec<String> = args.into_iter().skip(1).filter(|a| !is_link(a)).collect();
            // Checking a path touches the disk (a sleeping drive takes seconds): off the main thread.
            let app = app.clone();
            std::thread::spawn(move || match args.iter().find_map(|a| resolve_open(a)) {
                Some(p) => request_open(&app, p),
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
    builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_decorum::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, request, responder| pool.serve(request, responder))
        .invoke_handler(serial_writes(specta.invoke_handler()))
        .setup(move |app| {
            specta.mount_events(app);
            media::start();
            update::spawn_checker(app.handle().clone());
            // Installs from before the PATH hook existed get siftshot-cli on PATH too (idempotent).
            #[cfg(windows)]
            if update::installed() {
                cli_on_path(true);
            }
            apply_role(app.handle());
            spawn_home_watch(app.handle().clone());
            tether::apply_tether(app.handle());
            tidy::watch_lightroom_held(app.handle());
            // Test builds only (feature `e2e`): the UI test's bridge, when the test asks for it.
            #[cfg(feature = "e2e")]
            e2e_bridge::start(app.handle());
            // Only a real install registers itself with the OS (a dev build or a test run must never
            // repoint the user's links, menus or login item at itself).
            let real = update::installed() && std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none();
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
            let tray_icon = tray_icon_now(app.handle()).expect("icon");
            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(cfg!(target_os = "macos"))
                .tooltip(if update::pending() == Default::default() {
                    "Siftshot: waiting for a camera card"
                } else {
                    "Siftshot: updates available"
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
                    if let Some(p) = args.iter().find_map(|a| resolve_open(a)) {
                        request_open(&handle, p);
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
                        if let Some(p) = urls.iter().find_map(|u| resolve_open(u)) {
                            request_open(&handle, p);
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
            // Closing the window keeps siftshot in the tray, watching for cards.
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
        .expect("error while building siftshot")
        .run(move |_app, _event| {
            // Quitting mid-import lets the file being copied finish (no half file, a correct ledger):
            // Siftshot's own Quit and app.exit arrive as ExitRequested (held while it finishes);
            // macOS's terminate (⌘Q, Dock › Quit, logout, restart) and Windows' session end arrive
            // only as Exit, just before the process ends, so that one waits right there.
            match &_event {
                tauri::RunEvent::ExitRequested { api, .. } => on_exit_requested(_app, api),
                tauri::RunEvent::Exit => finish_for_exit(_app),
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
            // Only file:// here: siftshot:// links arrive as Opened too, and the deep-link plugin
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
                    if let Some(p) = paths.iter().find_map(|a| resolve_open(a)) {
                        request_open(&app, p);
                    }
                });
            }
        });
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
