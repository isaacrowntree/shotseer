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

/// Safely eject a card. Returns true once the volume is gone.
///
/// Windows: card readers that report as removable get the shell's Eject verb; readers that
/// report as fixed disks (e.g. ProGrade CFexpress/SD) have no Eject verb, so eject.ps1 asks Plug
/// and Play to eject the reader's USB device instead, as "Safely Remove Hardware" does.
pub(crate) fn eject(root: &Path) -> bool {
    EJECTING.store(true, Ordering::SeqCst);
    leave_cards();
    let ok = eject_volume(root);
    EJECTING.store(false, Ordering::SeqCst);
    ok
}
