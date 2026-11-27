//! Time Machine: re-downloadable things (components, models) stay out of backups. The exclusion is
//! the sticky per-item flag (`NSURLIsExcludedFromBackupKey`, what `tmutil addexclusion` sets without
//! `-p`): it travels with the folder, needs no administrator and isn't a system-wide setting.
//! Never used on library data.

use objc2_foundation::{NSNumber, NSURL, NSURLIsExcludedFromBackupKey};
use std::path::Path;

/// Exclude `path` (a file or folder that exists) from Time Machine backups.
pub fn exclude(path: &Path) -> std::io::Result<()> {
    let url = NSURL::from_file_path(path).ok_or_else(|| std::io::Error::other("not a file path"))?;
    // SAFETY: NSURL resource value with the documented key and an NSNumber(bool) value.
    unsafe { url.setResourceValue_forKey_error(Some(&NSNumber::new_bool(true)), NSURLIsExcludedFromBackupKey) }
        .map_err(|e| std::io::Error::other(e.localizedDescription().to_string()))
}

/// Is `path` excluded from Time Machine backups?
pub fn is_excluded(path: &Path) -> bool {
    let Some(url) = NSURL::from_file_path(path) else { return false };
    let mut v: Option<objc2::rc::Retained<objc2::runtime::AnyObject>> = None;
    // SAFETY: as above; the value is an NSNumber when present.
    let ok = unsafe { url.getResourceValue_forKey_error(&mut v, NSURLIsExcludedFromBackupKey) }.is_ok();
    ok && v.and_then(|v| v.downcast::<NSNumber>().ok()).is_some_and(|n| n.boolValue())
}

/// Exclude the components and models folders (what `components` and `ml` download) if they exist.
pub fn exclude_downloads() {
    for d in [crate::components::root(), crate::ml::models_dir()] {
        if d.is_dir() && !is_excluded(&d) {
            let _ = exclude(&d);
        }
    }
}
