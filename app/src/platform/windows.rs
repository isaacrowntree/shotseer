//! Windows: Explorer integration and ejecting card readers.

use crate::prelude::*;

/// Per-user Explorer entries: "Open in Siftshot" on photos/clips, "Open folder in Siftshot" on folders.
pub(crate) fn register_explorer_menu() {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let add = |base: &str, label: &str, arg: &str| {
        if let Ok((k, _)) = hkcu.create_subkey(format!(r"Software\Classes\{base}\shell\Siftshot")) {
            let _ = k.set_value("", &label.to_string());
            let _ = k.set_value("Icon", &format!("\"{exe}\",0"));
            if let Ok((cmd, _)) = k.create_subkey("command") {
                let _ = cmd.set_value("", &format!("\"{exe}\" \"{arg}\""));
            }
        }
    };
    // Right-click "Open in Siftshot" on photos and clips…
    for ext in [".arw", ".dng", ".jpg", ".jpeg", ".hif", ".heic", ".mp4", ".cr3", ".nef", ".raf"] {
        add(&format!(r"SystemFileAssociations\{ext}"), "Open in Siftshot", "%1");
    }
    // …but only offer to be the "Open with" app for camera originals (JPEGs stay with your viewer).
    let exts = [".arw", ".dng", ".hif", ".cr3", ".nef", ".raf"];
    add("Directory", "Open folder in Siftshot", "%V");
    add(r"Directory\Background", "Open folder in Siftshot", "%V");

    // Be a proper "Open with" app, so Windows lists Siftshot under Open with and Settings › Default apps.
    // (Windows lets only the user make an app the default; this just makes Siftshot a choice.)
    let set = |path: &str, name: &str, val: &str| {
        if let Ok((k, _)) = hkcu.create_subkey(path) {
            let _ = k.set_value(name, &val.to_string());
        }
    };
    let prog = r"Software\Classes\Siftshot.Photo";
    set(prog, "", "Siftshot photo");
    set(prog, "FriendlyTypeName", "Photo (Siftshot)");
    set(&format!(r"{prog}\DefaultIcon"), "", &format!("\"{exe}\",0"));
    set(&format!(r"{prog}\shell\open"), "FriendlyAppName", "Siftshot");
    set(&format!(r"{prog}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""));
    let app_key = r"Software\Classes\Applications\Siftshot.exe";
    set(app_key, "FriendlyAppName", "Siftshot");
    set(&format!(r"{app_key}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""));
    let caps = r"Software\Siftshot\Capabilities";
    set(caps, "ApplicationName", "Siftshot");
    set(caps, "ApplicationDescription", "Import camera cards and browse your photo library");
    for ext in exts {
        set(&format!(r"Software\Classes\{ext}\OpenWithProgids"), "Siftshot.Photo", "");
        set(&format!(r"{app_key}\SupportedTypes"), ext, "");
        set(&format!(r"{caps}\FileAssociations"), ext, "Siftshot.Photo");
    }
    // Older builds offered Siftshot for JPEG/HEIC/MP4: withdraw that.
    for ext in [".jpg", ".jpeg", ".heic", ".mp4"] {
        if let Ok(k) = hkcu.open_subkey_with_flags(format!(r"Software\Classes\{ext}\OpenWithProgids"), winreg::enums::KEY_SET_VALUE) {
            let _ = k.delete_value("Siftshot.Photo");
        }
        for sub in [format!(r"{app_key}\SupportedTypes"), format!(r"{caps}\FileAssociations")] {
            if let Ok(k) = hkcu.open_subkey_with_flags(sub, winreg::enums::KEY_SET_VALUE) {
                let _ = k.delete_value(ext);
            }
        }
    }
    set(r"Software\RegisteredApplications", "Siftshot", caps);
    // Tell Explorer the associations changed.
    // SAFETY: SHChangeNotify with SHCNE_ASSOCCHANGED takes no item pointers (both null, as documented).
    unsafe {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
}

/// Undo [`register_explorer_menu`] (the uninstaller calls this).
pub(crate) fn unregister_explorer_menu() {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
    };
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for ext in [".arw", ".dng", ".jpg", ".jpeg", ".hif", ".heic", ".mp4", ".cr3", ".nef", ".raf"] {
        let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\Siftshot"));
        if let Ok(k) = hkcu.open_subkey_with_flags(format!(r"Software\Classes\{ext}\OpenWithProgids"), KEY_SET_VALUE) {
            let _ = k.delete_value("Siftshot.Photo");
        }
    }
    for k in [
        r"Software\Classes\Directory\shell\Siftshot",
        r"Software\Classes\Directory\Background\shell\Siftshot",
        r"Software\Classes\Siftshot.Photo",
        r"Software\Classes\Applications\Siftshot.exe",
        r"Software\Siftshot",
        r"Software\Classes\siftshot", // the siftshot:// link scheme
    ] {
        let _ = hkcu.delete_subkey_all(k);
    }
    if let Ok(k) = hkcu.open_subkey_with_flags(r"Software\RegisteredApplications", KEY_SET_VALUE) {
        let _ = k.delete_value("Siftshot");
    }
}

/// Put (or take) the install folder on the user's PATH, so `siftshot-cli` works in any new terminal.
/// The folder (`%LOCALAPPDATA%\SiftshotApp\current`) stays the same across updates.
pub(crate) fn cli_on_path(add: bool) {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE},
    };
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.display().to_string())) else { return };
    let Ok(env) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_SET_VALUE) else { return };
    // Only "not there yet" means empty; any other read failure must never lead to a write
    // (that would replace the user's whole PATH).
    let cur: String = match env.get_value("Path") {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let mut parts: Vec<&str> = cur.split(';').filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case(&dir)).collect();
    if add {
        parts.push(&dir);
    }
    let new = parts.join(";");
    if new != cur {
        // REG_EXPAND_SZ, like Windows writes it, so %VARIABLES% in other entries keep working.
        let _ = env.set_raw_value(
            "Path",
            &winreg::RegValue {
                bytes: new.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect(),
                vtype: winreg::enums::RegType::REG_EXPAND_SZ,
            },
        );
        // Tell Explorer (and terminals it starts) that the environment changed.
        // SAFETY: `s` is a NUL-terminated UTF-16 string alive for the call; the result pointer may be null.
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
            let s: Vec<u16> = "Environment\0".encode_utf16().collect();
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, s.as_ptr() as isize, SMTO_ABORTIFHUNG, 2000, std::ptr::null_mut());
        }
    }
}

/// Eject the volume at `root` (see eject.ps1).
pub(crate) fn eject_volume(root: &Path) -> Result<(), EjectRefused> {
    if eject_drive(root) { Ok(()) } else { Err(EjectRefused::default()) }
}

fn eject_drive(root: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    // Only a plain drive root ("H:\\") is ever ejected; the letter goes into a script.
    let s = root.display().to_string();
    let mut c = s.chars();
    let (Some(letter), Some(':')) = (c.next(), c.next()) else { return false };
    if !letter.is_ascii_alphabetic() || c.any(|ch| ch != '\\' && ch != '/') {
        return false;
    }
    let script = include_str!("eject.ps1").replace("__LETTER__", &letter.to_string());
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("ejected"))
}
