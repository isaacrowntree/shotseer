//! Linux: ejecting cards (through GIO, as file managers do).

use crate::prelude::*;

pub(crate) fn eject_volume(root: &Path) -> Result<(), EjectRefused> {
    let ok = std::process::Command::new("gio").args(["mount", "-e"]).arg(root).status().is_ok_and(|s| s.success());
    if ok { Ok(()) } else { Err(EjectRefused::default()) }
}

pub(crate) fn unregister_explorer_menu() {}

/// Windows only (macOS has Install Command Line Tool in the Siftshot menu).
pub(crate) fn cli_on_path(_add: bool) {}
