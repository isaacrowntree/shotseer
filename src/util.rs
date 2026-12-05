//! Small helpers that replace `unwrap()` in the library (clippy's `unwrap_used` is denied outside tests).

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// A process-wide callback the app installs once (`xmp::on_failed`, `xmp::on_held`): the first `set`
/// wins, later ones are ignored; `call` does nothing until one is set. `F` is the callback's `dyn Fn`.
pub struct Hook<F: ?Sized>(OnceLock<Box<F>>);

impl<F: ?Sized> Hook<F> {
    pub const fn new() -> Self {
        Hook(OnceLock::new())
    }

    /// Install the callback (only the first one counts).
    pub fn set(&self, f: Box<F>) {
        let _ = self.0.set(f);
    }

    /// The callback, if one was installed.
    pub fn get(&self) -> Option<&F> {
        self.0.get().map(|b| &**b)
    }
}

impl<F: ?Sized> Default for Hook<F> {
    fn default() -> Self {
        Self::new()
    }
}

/// Lock `m` even if another thread panicked while holding it: the data is plain state we can keep
/// using, and one panic must not take every later call down with it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The folder `p` is in (an error for a root or an empty path, which have none).
pub fn parent(p: &Path) -> anyhow::Result<&Path> {
    p.parent().ok_or_else(|| anyhow::anyhow!("{} has no parent folder", p.display()))
}

/// `p`'s file name for messages and derived names (empty for a root or `..`).
pub fn name(p: &Path) -> std::borrow::Cow<'_, str> {
    p.file_name().unwrap_or_default().to_string_lossy()
}

/// `p` relative to `base`, or `p` itself when it isn't under `base` (callers walk `base`, so it always is).
pub fn rel<'a>(p: &'a Path, base: &Path) -> &'a Path {
    p.strip_prefix(base).unwrap_or(p)
}

/// An OS file lock that is released the moment it's dropped. Closing the file isn't enough: a
/// process being spawned on another thread holds a copy of every open descriptor until it execs,
/// and the lock belongs to the shared open file, so a plain close can leave it held for a moment
/// and the next attempt is told another shotseer is busy. Released by the OS if the process dies.
pub struct FileLock(std::fs::File);

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Take `path`'s lock without waiting: `None` while someone else holds it.
pub fn try_lock_file(path: &Path) -> std::io::Result<Option<FileLock>> {
    let f = std::fs::File::create(path)?;
    Ok(f.try_lock().is_ok().then_some(FileLock(f)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_never_panic() {
        let m = std::sync::Arc::new(Mutex::new(1));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _g = m2.lock();
            panic!("poison it");
        })
        .join();
        assert_eq!(*lock(&m), 1);
        assert!(parent(Path::new("/")).is_err());
        assert_eq!(parent(Path::new("/a/b")).unwrap(), Path::new("/a"));
        assert_eq!(name(Path::new("/")), "");
        assert_eq!(name(Path::new("/a/b.jpg")), "b.jpg");
        assert_eq!(rel(Path::new("/a/b/c"), Path::new("/a")), Path::new("b/c"));
        assert_eq!(rel(Path::new("/x/c"), Path::new("/a")), Path::new("/x/c"));
    }

    /// Free as soon as it's dropped, even while another copy of the descriptor is open (as in a
    /// process being spawned on another thread). A plain close left it held and the next run said
    /// "another shotseer is already finding people" (seen in `index_a_library_then_switch_models`).
    #[test]
    fn a_file_lock_is_released_while_a_copy_of_it_is_open() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("x.lock");
        let held = try_lock_file(&path).unwrap().unwrap();
        assert!(try_lock_file(&path).unwrap().is_none(), "a second taker waits");
        let copy = held.0.try_clone().unwrap(); // what a child holds between fork and exec
        drop(held);
        assert!(try_lock_file(&path).unwrap().is_some(), "the lock outlived its holder");
        drop(copy);
    }

    #[test]
    fn a_hook_runs_the_first_callback_set() {
        static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let h: Hook<dyn Fn(&str) + Send + Sync> = Hook::new();
        assert!(h.get().is_none());
        h.set(Box::new(|s| lock(&SEEN).push(format!("first {s}"))));
        h.set(Box::new(|s| lock(&SEEN).push(format!("second {s}"))));
        if let Some(f) = h.get() {
            f("call");
        }
        assert_eq!(*lock(&SEEN), ["first call"]);
    }
}
