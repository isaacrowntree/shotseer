//! Which paths the webview (or a siftshot:// link) may make us touch.
//!
//! Only local absolute paths. On Windows, merely opening `\\server\share\x` (or any of its
//! spellings: `//server`, `/\server`, `\\?\UNC\server`, `\??\UNC\server`, `\\.\…` devices) makes
//! Windows sign in to that server with the user's NTLM hash, so anything that isn't a plain drive
//! path (`C:\…`, `\\?\C:\…`) is refused before it reaches the file system.

use std::path::{Path, PathBuf};

/// `s` as a path, if it's a local absolute path on this OS (see the module docs).
pub(crate) fn local_path(s: &str) -> Option<PathBuf> {
    if !is_local_abs(s, cfg!(windows)) {
        return None;
    }
    let p = PathBuf::from(s);
    // Belt and braces: the standard library's own reading of the prefix must agree.
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        match p.components().next() {
            Some(Component::Prefix(pre)) if matches!(pre.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) => {}
            _ => return None,
        }
    }
    Some(p)
}

/// The rule itself, as a pure function of the string (so both platforms' rules are tested anywhere).
/// Windows: `X:\…` or `X:/…`, or verbatim `\\?\X:\…`; nothing else. Unix: starts with `/`.
pub(crate) fn is_local_abs(s: &str, windows: bool) -> bool {
    if s.contains('\0') {
        return false;
    }
    if !windows {
        return s.starts_with('/');
    }
    let sep = |c: u8| c == b'\\' || c == b'/';
    let drive = |b: &[u8]| b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && sep(b[2]);
    let b = s.as_bytes();
    if drive(b) {
        return true;
    }
    // Verbatim disk: exactly `\\?\` (backslashes only) then a drive. Every other form that starts
    // with a separator (UNC, `\??\`, `\\.\` devices, rooted `\x`) is refused.
    s.strip_prefix(r"\\?\").is_some_and(|rest| {
        let r = rest.as_bytes();
        r.len() >= 3 && r[0].is_ascii_alphabetic() && r[1] == b':' && r[2] == b'\\'
    })
}

/// Is `p` on the volume (or inside the folder) `root`? Windows compares without case.
pub(crate) fn is_under(p: &Path, root: &Path) -> bool {
    if cfg!(windows) {
        let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
        let (p, r) = (norm(p), norm(root));
        let r = r.trim_end_matches('\\');
        p == r || p.starts_with(&format!("{r}\\"))
    } else {
        p.starts_with(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_rules() {
        for ok in [r"C:\x\DSC1.ARW", "D:/Photos", r"c:\", r"\\?\C:\x", r"\\?\d:\"] {
            assert!(is_local_abs(ok, true), "{ok}");
        }
        for bad in [
            r"\\server\share\x",
            "//server/share/x",
            r"/\server\share",
            r"\/server/share",
            r"\\?\UNC\server\share",
            r"\??\UNC\server\share",
            r"\??\C:\x",
            r"\\.\C:\x",
            r"\\.\pipe\x",
            "//?/C:/x",
            r"\\?\Volume{1234}\x",
            r"\\?\GLOBALROOT\Device\x",
            r"\x\y",
            "/x/y",
            "C:x",
            "C:",
            "x",
            "",
            "C:\\x\0",
        ] {
            assert!(!is_local_abs(bad, true), "{bad}");
        }
    }

    #[test]
    fn unix_rules() {
        assert!(is_local_abs("/Volumes/Card/DCIM", false));
        assert!(!is_local_abs("relative/x", false));
        assert!(!is_local_abs("", false));
        assert!(!is_local_abs(r"C:\x", false));
    }

    #[test]
    fn this_platform() {
        if cfg!(windows) {
            assert!(local_path(r"C:\x\y.jpg").is_some());
            assert!(local_path(r"\\?\C:\x").is_some());
            assert!(local_path(r"\\server\share").is_none());
            assert!(local_path(r"/\server\share").is_none());
            assert!(is_under(Path::new(r"h:\DCIM\x.jpg"), Path::new(r"H:\")));
            assert!(!is_under(Path::new(r"H:\x.jpg"), Path::new(r"G:\")));
        } else {
            assert!(local_path("/x/y.jpg").is_some());
            assert!(local_path("x/y.jpg").is_none());
        }
    }

    #[test]
    fn under() {
        assert!(is_under(Path::new("/Volumes/Card/DCIM/x.jpg"), Path::new("/Volumes/Card")));
        assert!(!is_under(Path::new("/Volumes/Card2/x.jpg"), Path::new("/Volumes/Card")));
    }
}
