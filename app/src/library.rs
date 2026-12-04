//! Browsing the library: years, days and the shots in a day; pick/reject flags, stars and colour labels.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! library_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            library::library_days,
            library::library_day,
            library::day_rename,
            library::set_flag,
            library::set_rating,
            library::set_label,
        ] $($rest)*)
    };
}
pub(crate) use library_commands;

// ---------- commands: library ----------

#[tauri::command]
#[specta::specta]
pub(crate) async fn library_days(root: String) -> Res<Vec<siftshot::browse::Day>> {
    tauri::async_runtime::spawn_blocking(move || days_of(Path::new(&root))).await.map_err(err)?
}

/// A library's days, or an error when it can't be reached (a drive asleep or unplugged, a share offline):
/// the UI then keeps the days it last saw instead of showing an empty library (R16). A library folder
/// that simply isn't made yet (its parent is there) has no days.
pub(crate) fn days_of(root: &Path) -> Res<Vec<siftshot::browse::Day>> {
    if root.is_dir() {
        std::fs::read_dir(root).map_err(|e| unreadable(root, &e))?;
        return Ok(siftshot::browse::days(root));
    }
    // stream ONBOARD (J12-10): a library at a drive's top (/Volumes/Photos) whose drive is gone is
    // unreachable, not "not made yet", although its parent (/Volumes) is there.
    if root.parent().is_some_and(Path::is_dir) && !is_volume_root(root) {
        return Ok(vec![]);
    }
    Err(Problem::said(format!(
        "{} isn't reachable: its drive may be asleep, unplugged or renamed. Connect it and Try again, or Choose the folder if it has moved.",
        root.display()
    )))
}

/// A folder that is a whole drive where the OS mounts them (macOS /Volumes/X, Linux /media/<user>/X).
pub(crate) fn is_volume_root(p: &Path) -> bool {
    let parent = p.parent().map(|q| q.display().to_string()).unwrap_or_default();
    parent == "/Volumes"
        || parent == "/mnt"
        || (parent.starts_with("/media/") || parent.starts_with("/run/media/")) && parent.matches('/').count() <= 3
}

/// A folder that exists but can't be read, in words: macOS privacy (EPERM) names the setting (J12-06).
pub(crate) fn unreadable(p: &Path, e: &std::io::Error) -> Problem {
    // ADR 0030: the words say what to do; the raw error stays behind Details.
    let raw = Problem::of(&std::io::Error::new(e.kind(), e.to_string()).into());
    let (sentence, todo) = if cfg!(target_os = "macos") && e.raw_os_error() == Some(1) {
        (
            format!("macOS isn't letting Siftshot read {}.", p.display()),
            "Allow it for Siftshot in System Settings › Privacy & Security › Files & Folders, then Try again.",
        )
    } else if e.kind() == std::io::ErrorKind::NotFound {
        (format!("Siftshot can't read {}.", p.display()), "Is its drive connected?")
    } else {
        (format!("Siftshot can't read {}.", p.display()), "")
    };
    raw.worded(sentence, todo)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn library_day(path: String) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || shots_of(Path::new(&path))).await.map_err(err)?
}

/// A day's shots with your marks; an error (never an empty day) when its folder can't be read.
pub(crate) fn shots_of(dir: &Path) -> Res<Vec<Shot>> {
    std::fs::read_dir(dir).map_err(|e| unreadable(dir, &e))?;
    Ok(siftshot::browse::shots_in(dir))
}

#[cfg(test)]
#[test]
fn unreachable_libraries_and_days_are_errors() {
    let tmp = std::env::temp_dir().join(format!("siftshot-unreachable-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let lib = tmp.join("Photos");
    // Not made yet (its folder is there): simply no days.
    assert_eq!(days_of(&lib).map(|d| d.len()), Ok(0));
    std::fs::create_dir_all(lib.join("2026").join("2026-11-08")).unwrap();
    assert!(days_of(&lib).is_ok());
    assert!(shots_of(&lib.join("2026").join("2026-11-08")).is_ok_and(|s| s.is_empty()));
    // The drive is gone: the library and its days are errors, not empty.
    let gone = tmp.join("Drive").join("Photos");
    assert!(days_of(&gone).is_err());
    assert!(shots_of(&gone.join("2026").join("2026-11-08")).is_err());
    let _ = std::fs::remove_dir_all(&tmp);
    // J12-10: a library at the top of a drive that isn't plugged in is unreachable, not empty.
    assert!(is_volume_root(Path::new("/Volumes/Photos")) && is_volume_root(Path::new("/media/ana/Photos")));
    assert!(!is_volume_root(Path::new("/Users/ana/Pictures/Siftshot")));
    if Path::new("/Volumes").is_dir() {
        assert!(days_of(Path::new("/Volumes/siftshot-test-drive-not-plugged-in")).is_err());
    }
    // J12-06: a privacy refusal names the setting to change.
    if cfg!(target_os = "macos") {
        let w = unreadable(Path::new("/Volumes/Photos"), &std::io::Error::from_raw_os_error(1)).to_string();
        assert!(w.contains("Privacy & Security") && w.contains("Try again"), "{w}");
    }
}

// ---------- ordered writes ----------

/// Commands whose writes must land in the order they were made (a flag toggled twice, two quick
/// edits of one photo). Tauri runs plain commands on the main thread (a slow disk would freeze
/// the window) and async ones in no fixed order, so these run on one writer thread, in arrival
/// order; each still answers its own call, errors included.
const ORDERED: &[&str] = &[
    "set_flag",
    "set_rating",
    "set_label",
    "save_edit",
    "save_edits",
    "paste_edit",
    "day_rename",
    "apply_suggestion",
    "apply_suggestions_day",
    "dismiss_suggestion",
    "restore_suggestion",
    "set_subjects",
];

/// Wrap the app's command handler so [`ORDERED`] commands go through the writer thread.
pub(crate) fn serial_writes<F>(handler: F) -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static
where
    F: Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let (tx, rx) = std::sync::mpsc::channel::<tauri::ipc::Invoke<tauri::Wry>>();
    let writer = handler.clone();
    let spawned = std::thread::Builder::new().name("writer".into()).spawn(move || {
        for invoke in rx {
            // A panic costs that one write, never the writer (and so every later write).
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| writer(invoke)));
        }
    });
    let tx = spawned.is_ok().then_some(tx);
    move |invoke| match &tx {
        Some(tx) if ORDERED.contains(&invoke.message.command()) => match tx.send(invoke) {
            Ok(()) => true,
            Err(back) => handler(back.0),
        },
        _ => handler(invoke),
    }
}

/// Rename a library day to `<its date> <name>` (J10-01). Flags, stars, labels, keywords, captions,
/// edits, the AI index, thumbnails and the Lightroom catalog (Settings › Lightroom) follow. With
/// `videos`, the video library's day for the same date is renamed too (when there's exactly one).
/// Runs on the writer thread, so no mark write lands half-way through. Returns the new folders.
#[tauri::command]
#[specta::specta]
pub(crate) fn day_rename(day: String, name: Option<String>, videos: bool) -> Res<Vec<String>> {
    let day = local_path(&day).ok_or("Not a local folder.")?;
    let library = siftshot::library::root_of(&day.join("x")).ok_or("That folder isn't in a Siftshot library.")?;
    let s = Settings::load();
    let catalog = siftshot::config::lightroom_catalog(&s);
    let to = siftshot::segments::rename_day(&library, &day, name.as_deref(), catalog.as_deref()).map_err(err)?;
    let mut out = vec![to.display().to_string()];
    if videos
        && let Some(vlib) = s.videos.dest.as_deref().filter(|v| v.is_dir() && *v != library.as_path())
        && let Some(date) = day.file_name().map(|n| n.to_string_lossy().chars().take(10).collect::<String>())
    {
        let same: Vec<PathBuf> = walkdir::WalkDir::new(vlib)
            .max_depth(3)
            .into_iter()
            .filter_entry(|e| !siftshot::library::skip_dir(e))
            .flatten()
            .filter(|e| e.file_type().is_dir() && e.file_name().to_string_lossy().starts_with(&date))
            .map(|e| e.into_path())
            .collect();
        if let [v] = same.as_slice() {
            let v = siftshot::segments::rename_day(vlib, v, name.as_deref(), catalog.as_deref())
                .map_err(|e| format!("The photos' day was renamed; the clips' day wasn't: {e:#}"))?;
            out.push(v.display().to_string());
        }
    }
    Ok(out)
}

/// Runs on the writer thread (see [`serial_writes`]).
#[tauri::command]
#[specta::specta]
pub(crate) fn set_flag(path: String, flag: Option<String>) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    siftshot::library::set_flag(&p, flag.as_deref()).map_err(err)?;
    crate::publish::live_recheck(); // stream LIVEPUB: a pick may send a tethered frame
    Ok(())
}

/// 0–5 stars (0 removes them). Runs on the writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_rating(path: String, stars: u8) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    siftshot::library::set_rating(&p, stars).map_err(err)
}

/// A Lightroom colour label ("Red" … "Purple") or none. Runs on the writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_label(path: String, label: Option<String>) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    siftshot::library::set_label(&p, label.as_deref()).map_err(err)
}
