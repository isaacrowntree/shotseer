//! Card insert / remove events from DiskArbitration, so a card is listed as soon as it mounts
//! (instead of within the 2 s mount-table poll, which stays as the fallback).

use objc2_core_foundation::CFArray;
use objc2_disk_arbitration::{
    DADisk, DARegisterDiskAppearedCallback, DARegisterDiskDescriptionChangedCallback, DARegisterDiskDisappearedCallback, DASession,
};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

/// Bumped on every disk event; waiters wake when it changes.
static EVENTS: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

fn bump() {
    let (m, cv) = &EVENTS;
    *m.lock().unwrap_or_else(|p| p.into_inner()) += 1;
    cv.notify_all();
}

unsafe extern "C-unwind" fn appeared(_d: NonNull<DADisk>, _c: *mut c_void) {
    bump();
}
unsafe extern "C-unwind" fn changed(_d: NonNull<DADisk>, _keys: NonNull<CFArray>, _c: *mut c_void) {
    bump(); // a volume mounted or unmounted (its volume path changed), or was renamed
}

/// Start listening (once). False if DiskArbitration isn't available: callers keep polling.
pub fn start() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        if !super::enabled() {
            return false;
        }
        // SAFETY: the session lives for the whole process (leaked below) on its own serial queue;
        // the callbacks only touch the static above.
        unsafe {
            let Some(session) = DASession::new(None) else { return false };
            DARegisterDiskAppearedCallback(&session, None, Some(appeared), std::ptr::null_mut());
            DARegisterDiskDisappearedCallback(&session, None, Some(appeared), std::ptr::null_mut());
            DARegisterDiskDescriptionChangedCallback(&session, None, None, Some(changed), std::ptr::null_mut());
            let queue = dispatch2::DispatchQueue::new("io.github.siftshot.volumes", dispatch2::DispatchQueueAttr::SERIAL);
            session.set_dispatch_queue(Some(&queue));
            std::mem::forget(session);
            std::mem::forget(queue);
        }
        true
    })
}

/// Wait until a disk appears, disappears, mounts or unmounts after the event count `seen` (then
/// `seen` moves on), or `limit` passes. With DiskArbitration off this is a plain sleep (the poll).
pub fn wait(seen: &mut u64, limit: Duration) {
    if !start() {
        std::thread::sleep(limit);
        return;
    }
    let (m, cv) = &EVENTS;
    let g = m.lock().unwrap_or_else(|p| p.into_inner());
    let (g, _) = cv.wait_timeout_while(g, limit, |n| *n == *seen).unwrap_or_else(|p| p.into_inner());
    *seen = *g;
}

/// Events seen so far (tests).
pub fn events() -> u64 {
    *EVENTS.0.lock().unwrap_or_else(|p| p.into_inner())
}
