//! Keep the computer from idle-sleeping while something long must finish (a sync send on the
//! travel machine, receiving on the main library). Held while any [`KeepAwake`] lives; the
//! display may still turn off. macOS: an IOKit power assertion (`PreventUserIdleSystemSleep`);
//! Windows: a power request (`PowerRequestSystemRequired`); elsewhere nothing (degrades).
//! Closing a laptop's lid still sleeps it on macOS: the UI says to keep it open and plugged in.

use std::sync::Mutex;

static HELD: Mutex<(usize, Option<os::Handle>)> = Mutex::new((0, None));

/// While this lives, the system doesn't idle-sleep.
pub struct KeepAwake(());

impl KeepAwake {
    pub fn hold(reason: &str) -> KeepAwake {
        let mut h = HELD.lock().unwrap_or_else(|p| p.into_inner());
        if h.0 == 0 {
            h.1 = os::acquire(reason);
        }
        h.0 += 1;
        KeepAwake(())
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        let mut h = HELD.lock().unwrap_or_else(|p| p.into_inner());
        h.0 -= 1;
        if h.0 == 0
            && let Some(x) = h.1.take()
        {
            os::release(x);
        }
    }
}

/// Is an assertion held right now (tests)?
pub fn held() -> bool {
    HELD.lock().unwrap_or_else(|p| p.into_inner()).1.is_some()
}

#[cfg(target_os = "macos")]
mod os {
    use objc2_core_foundation::CFString;
    pub struct Handle(u32);
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: *const CFString, level: u32, name: *const CFString, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }
    pub fn acquire(reason: &str) -> Option<Handle> {
        let (kind, name) = (CFString::from_str("PreventUserIdleSystemSleep"), CFString::from_str(reason));
        let mut id = 0u32;
        // kIOPMAssertionLevelOn = 255; kIOReturnSuccess = 0.
        // SAFETY: both CFStrings live across the call and `id` is a writable u32.
        let r = unsafe { IOPMAssertionCreateWithName(&*kind, 255, &*name, &mut id) };
        (r == 0).then_some(Handle(id))
    }
    pub fn release(h: Handle) {
        // SAFETY: releases an assertion id IOPMAssertionCreateWithName gave us, once (Handle is consumed).
        unsafe { IOPMAssertionRelease(h.0) };
    }
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
    use windows_sys::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
    pub struct Handle(HANDLE);
    // SAFETY: a power request HANDLE may be used and closed from any thread.
    unsafe impl Send for Handle {}
    pub fn acquire(reason: &str) -> Option<Handle> {
        let mut wide: Vec<u16> = reason.encode_utf16().chain([0]).collect();
        let ctx = REASON_CONTEXT {
            Version: 0, // POWER_REQUEST_CONTEXT_VERSION
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: wide.as_mut_ptr() },
        };
        // SAFETY: `ctx` and the UTF-16 reason it points to live across the call.
        let h = unsafe { PowerCreateRequest(&ctx) };
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: `h` is the valid power request just created.
        if unsafe { PowerSetRequest(h, PowerRequestSystemRequired) } == 0 {
            // SAFETY: `h` is valid and closed once, here, on this failure path.
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(Handle(h))
    }
    pub fn release(h: Handle) {
        // SAFETY: `h.0` is a valid power request we own; Handle is consumed, so it's cleared and closed once.
        unsafe {
            PowerClearRequest(h.0, PowerRequestSystemRequired);
            CloseHandle(h.0);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    pub struct Handle;
    pub fn acquire(_: &str) -> Option<Handle> {
        None
    }
    pub fn release(_: Handle) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn held_while_any_guard_lives() {
        let a = super::KeepAwake::hold("siftshot test");
        let b = super::KeepAwake::hold("siftshot test");
        drop(a);
        if cfg!(any(target_os = "macos", windows)) {
            assert!(super::held(), "the OS assertion stays while one guard lives");
        }
        drop(b);
        assert!(!super::held());
    }
}
