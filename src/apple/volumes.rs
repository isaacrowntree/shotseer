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

/// Why macOS refused to eject a volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// DiskArbitration's status (`kDAReturnBusy` when something has a file open on it).
    pub status: i32,
    /// The process that said no, when DiskArbitration names it.
    pub pid: Option<i32>,
    /// That process in words: an app's name ("Photos"), "Spotlight" for its indexers, else the
    /// program's name.
    pub holder: Option<String>,
}

/// Eject the disk holding the volume mounted at `volume` (every volume on it, then the disk), as
/// Finder's Eject does. On refusal, says who refused when DiskArbitration knows (it names the
/// process, as `diskutil` prints "dissented by PID n"). Spotlight indexing a fresh card is the
/// usual refusal and lets go within seconds, so a refusal by Spotlight is retried once after 3 s.
pub fn eject(volume: &std::path::Path) -> Result<(), Refusal> {
    match eject_once(volume) {
        Err(r) if r.holder.as_deref() == Some("Spotlight") => {
            std::thread::sleep(Duration::from_secs(3));
            eject_once(volume)
        }
        r => r,
    }
}

/// DiskArbitration has no answer (or isn't available).
const NO_ANSWER: i32 = -1;

fn eject_once(volume: &std::path::Path) -> Result<(), Refusal> {
    use objc2_core_foundation::CFURL;
    use objc2_disk_arbitration::kDADiskUnmountOptionWhole;
    let refused = |status| Refusal { status, pid: None, holder: None };
    if !super::enabled() {
        return Err(refused(NO_ANSWER));
    }
    let (tx, rx) = std::sync::mpsc::channel::<Option<(i32, Option<i32>)>>();
    // SAFETY: the session and its queue outlive both requests (we wait for the answers below, and
    // a late callback after a timeout only finds a closed channel: the context box is leaked for
    // that case rather than freed under it).
    unsafe {
        let Some(session) = DASession::new(None) else { return Err(refused(NO_ANSWER)) };
        let queue = dispatch2::DispatchQueue::new("io.github.siftshot.eject", dispatch2::DispatchQueueAttr::SERIAL);
        session.set_dispatch_queue(Some(&queue));
        let Some(url) = CFURL::from_directory_path(volume) else { return Err(refused(NO_ANSWER)) };
        let Some(disk) = DADisk::from_volume_path(None, &session, &url) else { return Err(refused(NO_ANSWER)) };
        let whole = disk.whole_disk().unwrap_or(disk);
        let ctx = Box::into_raw(Box::new(tx)).cast::<c_void>();
        let wait = || rx.recv_timeout(Duration::from_secs(30)).unwrap_or(Some((NO_ANSWER, None)));
        whole.unmount(kDADiskUnmountOptionWhole, Some(answered), ctx);
        let unmounted = wait();
        let done = match unmounted {
            None => {
                whole.eject(0, Some(answered), ctx);
                wait()
            }
            r => r,
        };
        session.set_dispatch_queue(None);
        if done != Some((NO_ANSWER, None)) {
            drop(Box::from_raw(ctx.cast::<std::sync::mpsc::Sender<Option<(i32, Option<i32>)>>>()));
        }
        match done {
            None => Ok(()),
            Some((status, pid)) => Err(Refusal { status, pid, holder: pid.and_then(process_name) }),
        }
    }
}

/// DiskArbitration's answer to an unmount or eject: `None` = done, else the dissent's status and
/// the refusing process.
unsafe extern "C-unwind" fn answered(_d: NonNull<DADisk>, dissenter: *const objc2_disk_arbitration::DADissenter, ctx: *mut c_void) {
    // SAFETY: ctx is the Sender boxed in `eject_once`, alive until its answers are in.
    let tx = unsafe { &*ctx.cast::<std::sync::mpsc::Sender<Option<(i32, Option<i32>)>>>() };
    // SAFETY: DiskArbitration hands a valid dissenter or null.
    let answer = unsafe { dissenter.as_ref() }.map(|d| (unsafe { d.status() }, dissenter_pid(d)));
    let _ = tx.send(answer);
}

/// The refusing process: a dissenter is a dictionary, and DiskArbitration records the process
/// that dissented under "DAProcessID" (what `diskutil` prints as "dissented by PID n").
fn dissenter_pid(d: &objc2_disk_arbitration::DADissenter) -> Option<i32> {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType};
    // SAFETY: DADissenter is a CFDictionary (toll-free; DADissenter.c), only read here.
    let dict: &CFDictionary<CFString, CFType> = unsafe { &*(d as *const objc2_disk_arbitration::DADissenter).cast() };
    let key = CFString::from_static_str("DAProcessID");
    dict.get(&key)?.downcast::<CFNumber>().ok()?.as_i32().filter(|p| *p > 0)
}

/// A process in words: the app bundle it runs from ("Photos", "Adobe Lightroom Classic"),
/// "Spotlight" for its indexers, else its program name.
pub fn process_name(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; 4 * libc::PATH_MAX as usize];
    // SAFETY: the buffer is as long as we say.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let path = (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned());
    let program = path.as_deref().and_then(|p| p.rsplit('/').next()).map(str::to_string).or_else(|| {
        let mut b = [0u8; 256];
        // SAFETY: as above.
        let n = unsafe { libc::proc_name(pid, b.as_mut_ptr().cast(), b.len() as u32) };
        (n > 0).then(|| String::from_utf8_lossy(&b[..n as usize]).into_owned())
    })?;
    Some(holder_name(path.as_deref(), &program))
}

/// What to call the program at `path` (named `program`) in a sentence.
pub fn holder_name(path: Option<&str>, program: &str) -> String {
    if matches!(program, "mds" | "mds_stores" | "mdworker" | "mdworker_shared" | "mdsync" | "corespotlightd") {
        return "Spotlight".into();
    }
    // Background helpers of apps people know.
    match program {
        "photolibraryd" | "photoanalysisd" | "mediaanalysisd" => return "Photos".into(),
        "ptpcamerad" | "icdd" | "Image Capture Extension" => return "Image Capture".into(),
        _ => {}
    }
    // The outermost app bundle ("…/Adobe Lightroom Classic.app/Contents/…" → "Adobe Lightroom Classic").
    path.and_then(|p| p.split('/').find(|c| c.ends_with(".app")))
        .map(|app| app.trim_end_matches(".app").to_string())
        .unwrap_or_else(|| program.to_string())
}

/// The UUID DiskArbitration gives the volume mounted at (or holding) `volume`: a card's identity
/// across mounts (FAT and exFAT cards get one made from their serial number). Stream SAFE-CARD.
pub fn volume_uuid(volume: &std::path::Path) -> Option<String> {
    use objc2_core_foundation::{CFDictionary, CFString, CFType, CFURL, CFUUID};
    use objc2_disk_arbitration::kDADiskDescriptionVolumeUUIDKey;
    if !super::enabled() {
        return None;
    }
    // SAFETY: a fresh session with no queue (only synchronous calls); the description is a
    // CFDictionary of CFString keys (DADisk.h), only read here.
    unsafe {
        let session = DASession::new(None)?;
        let url = CFURL::from_directory_path(volume)?;
        let disk = DADisk::from_volume_path(None, &session, &url)?;
        let desc = disk.description()?;
        let dict: &CFDictionary<CFString, CFType> = &*(&*desc as *const CFDictionary).cast();
        let uuid = dict.get(kDADiskDescriptionVolumeUUIDKey)?.downcast::<CFUUID>().ok()?;
        Some(CFUUID::new_string(None, Some(&uuid))?.to_string())
    }
}
