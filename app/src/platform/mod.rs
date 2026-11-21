//! Per-platform integration. Each OS has its own file; this module holds what they share.

use crate::prelude::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
pub(crate) use linux::*;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;
#[cfg(windows)]
pub(crate) use windows::*;

/// Set while ejecting, so the card watcher doesn't mistake the vanishing card for a removal.
pub(crate) static EJECTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Keep the process's working directory off removable cards: Windows refuses to eject a
/// volume that a process is "standing in" (file dialogs and Explorer launches can put us there).
pub(crate) fn leave_cards() {
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let _ = std::env::set_current_dir(d);
    }
}

/// The card being ejected right now: thumbnails and the media server leave it alone meanwhile,
/// so Siftshot itself never holds a file open on it.
static EJECTING_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Is `p` on the card that's being ejected?
pub(crate) fn being_ejected(p: &Path) -> bool {
    EJECTING.load(Ordering::SeqCst)
        && EJECTING_ROOT.lock().unwrap_or_else(|p| p.into_inner()).as_deref().is_some_and(|r| crate::paths::is_under(p, r))
}

/// Safely eject a card. Returns true once the volume is gone.
///
/// Windows: card readers that report as removable get the shell's Eject verb; readers that
/// report as fixed disks (e.g. ProGrade CFexpress/SD) have no Eject verb, so eject.ps1 asks Plug
/// and Play to eject the reader's USB device instead, as "Safely Remove Hardware" does.
pub(crate) fn eject(root: &Path) -> bool {
    /// Clears the ejecting state however eject ends (even by a panic).
    struct Ejecting;
    impl Drop for Ejecting {
        fn drop(&mut self) {
            *EJECTING_ROOT.lock().unwrap_or_else(|p| p.into_inner()) = None;
            EJECTING.store(false, Ordering::SeqCst);
        }
    }
    *EJECTING_ROOT.lock().unwrap_or_else(|p| p.into_inner()) = Some(root.to_path_buf());
    EJECTING.store(true, Ordering::SeqCst);
    let _guard = Ejecting;
    leave_cards();
    crate::media::stop_live_under(root);
    // A thumbnail or storyboard that was mid-read when the eject began holds the card for a
    // moment longer: one retry a second later.
    eject_volume(root) || {
        std::thread::sleep(Duration::from_secs(1));
        crate::media::stop_live_under(root);
        eject_volume(root)
    }
}
