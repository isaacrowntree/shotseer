//! The product was called Siftshot until 2026-12-05 (renamed from Siftshot to Shotseer). The build Mac's
//! signing record moves once, so every build keeps signing with the same identity (macOS keeps the app's
//! privacy permissions and keychain access only for a stable signature). The certificate itself (named
//! "Siftshot Local Build" if this Mac made one) stays: the record names it by its hash.
//!
//! This file names the old path on purpose: `scripts/rename-to-shotseer.py` leaves it alone.

use std::path::{Path, PathBuf};

/// `~/.shotseer-signing`, moved from `~/.siftshot-signing` when only that exists.
pub fn signing_record(home: &Path) -> PathBuf {
    let new = home.join(".shotseer-signing");
    let old = home.join(".siftshot-signing");
    if !new.exists() && old.is_file() {
        match std::fs::rename(&old, &new) {
            Ok(()) => eprintln!("moved {} to {} (renamed from Siftshot)", old.display(), new.display()),
            Err(e) => {
                eprintln!("couldn't move {} to {}: {e}; using it where it is", old.display(), new.display());
                return old;
            }
        }
    }
    new
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_signing_record_moves_once() {
        let d = std::env::temp_dir().join(format!("xtask-signing-record-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(".siftshot-signing"), "ABC\n").unwrap();
        let r = super::signing_record(&d);
        assert_eq!(r, d.join(".shotseer-signing"));
        assert_eq!(std::fs::read_to_string(&r).unwrap(), "ABC\n");
        assert!(!d.join(".siftshot-signing").exists());
        assert_eq!(super::signing_record(&d), r);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
