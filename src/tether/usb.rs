//! Receiving shots over USB from any camera that speaks PTP, without controlling it and without
//! replacing drivers: the operating system's own camera stack tells shotseer when the camera adds a
//! file (a new shot) and shotseer downloads it into the same staging folder the FTP receiver uses,
//! so the same [`super::Importer`] files it (segments, RAW+JPEG rules, the ledger).
//!
//! - Windows: Windows Portable Devices (`windows.rs`): `WPD_EVENT_OBJECT_ADDED`, read through
//!   `IPortableDeviceResources`. The PTP driver only reports events while an app has the camera open.
//! - macOS: ImageCaptureCore (`macos.rs`): `cameraDevice:didAddItems:` after the content catalog is
//!   complete, downloaded with `requestDownloadWithOptions:completion:`. Its callbacks arrive on the
//!   main thread, so the main thread must run a run loop (the app's does; the CLI calls [`run_main_loop`]).
//! - Elsewhere: not available (the receiver reports why; FTP still works).
//!
//! The platform part only reports [`UsbEvent`]s and fetches objects ([`Backend`]); everything else
//! (bookkeeping per camera, dedupe, `.part` files, fsync, rename) is here and tested with a fake camera.

use anyhow::{Result, anyhow};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// What the camera stack reports. Device ids are the platform's (WPD PnP id, ImageCaptureCore UUID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbEvent {
    Connected {
        device: String,
        name: String,
    },
    Disconnected {
        device: String,
    },
    /// The camera added an object (a new shot, or a folder for it).
    Added {
        device: String,
        object: String,
    },
    /// Something the user should see (no permission, the camera stack failed).
    Problem(String),
}

/// The platform side: fetch one object the camera reported.
pub trait Backend: Send {
    /// Write `object`'s contents to `to` (a new file). Returns its file name on the camera, or
    /// `None` when it isn't a file to keep (a folder, an object with no data).
    fn download(&self, device: &str, object: &str, to: &Path) -> Result<Option<String>>;
}

/// One connected camera, for the Settings status line and the tether bar.
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct UsbCamera {
    pub name: String,
    /// Shots received from it since it was connected.
    pub received: u32,
    /// The last download that failed, if any.
    pub error: Option<String>,
}

/// The USB receiver's state.
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct UsbStatus {
    /// The receiver is running on this computer (Windows, macOS).
    pub available: bool,
    /// Why it isn't, or the last problem the camera stack reported.
    pub error: Option<String>,
    pub cameras: Vec<UsbCamera>,
}

/// Receives shots from every connected camera until dropped (the platform part lives as long as the
/// process). `on` gates it like the FTP switch: while false, new objects are ignored.
pub struct UsbReceiver {
    status: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    available: bool,
    error: Option<String>,
    /// In connection order.
    cameras: Vec<(String, UsbCamera)>,
}

impl UsbReceiver {
    /// Start on this platform's camera stack.
    pub fn start(staging: PathBuf, on: Arc<AtomicBool>, on_file: impl Fn(PathBuf) + Send + 'static) -> UsbReceiver {
        let (tx, rx) = mpsc::channel();
        match watch(tx) {
            Ok(backend) => UsbReceiver::with_backend(staging, backend, rx, on, on_file),
            Err(e) => {
                let r = UsbReceiver { status: Arc::default() };
                r.lock().error = Some(format!("{e:#}"));
                r
            }
        }
    }

    /// Run on `backend`, whose events arrive on `events` (tests pass a fake camera).
    pub fn with_backend(
        staging: PathBuf,
        backend: Box<dyn Backend>,
        events: mpsc::Receiver<UsbEvent>,
        on: Arc<AtomicBool>,
        on_file: impl Fn(PathBuf) + Send + 'static,
    ) -> UsbReceiver {
        let status = Arc::new(Mutex::new(State { available: true, ..Default::default() }));
        let st = status.clone();
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&staging);
            // Objects already fetched, per camera connection (object ids are only unique per session).
            let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
            for ev in events {
                let lock = || st.lock().unwrap_or_else(|p| p.into_inner());
                match ev {
                    UsbEvent::Connected { device, name } => {
                        seen.insert(device.clone(), HashSet::new());
                        let mut s = lock();
                        s.cameras.retain(|(d, _)| *d != device);
                        s.cameras.push((device, UsbCamera { name, ..Default::default() }));
                    }
                    UsbEvent::Disconnected { device } => {
                        seen.remove(&device);
                        lock().cameras.retain(|(d, _)| *d != device);
                    }
                    UsbEvent::Problem(e) => lock().error = Some(e),
                    UsbEvent::Added { device, object } => {
                        if !on.load(Ordering::Relaxed) || !seen.entry(device.clone()).or_default().insert(object.clone()) {
                            continue;
                        }
                        let r = receive(&staging, &*backend, &device, &object);
                        let mut s = lock();
                        if let Some((_, c)) = s.cameras.iter_mut().find(|(d, _)| *d == device) {
                            match &r {
                                Ok(Some(_)) => {
                                    c.received += 1;
                                    c.error = None;
                                }
                                Ok(None) => {}
                                Err(e) => c.error = Some(format!("{e:#}")),
                            }
                        }
                        drop(s);
                        if let Ok(Some(p)) = r {
                            on_file(p);
                        }
                    }
                }
            }
        });
        UsbReceiver { status }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn status(&self) -> UsbStatus {
        let s = self.lock();
        UsbStatus { available: s.available, error: s.error.clone(), cameras: s.cameras.iter().map(|(_, c)| c.clone()).collect() }
    }
}

/// Apple's vendor id: iPhones, iPads and iPods present themselves as PTP cameras.
pub const APPLE_USB_VENDOR: u32 = 0x05AC;

/// Devices shotseer never opens (M17): iPhones, iPads and iPods look like cameras to both camera
/// stacks, but they belong to Photos / Image Capture / the Photos app, and holding them open blocks
/// those. Decided from what the platform reports: the USB vendor id, the maker, the product kind
/// (macOS: "iPhone", "iPad", "iPod", "Camera") or the name.
pub fn not_a_camera(vendor: Option<u32>, maker: Option<&str>, kind: Option<&str>, name: &str) -> bool {
    let apple_word = |s: &str| {
        let s = s.to_ascii_lowercase();
        ["iphone", "ipad", "ipod"].iter().any(|w| s.contains(w))
    };
    vendor == Some(APPLE_USB_VENDOR)
        || maker.is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("apple"))
        || kind.is_some_and(apple_word)
        || apple_word(name)
}

/// Fetch one object into staging: written under a hidden `.part` name, synced, then renamed to the
/// camera's file name (`_1` added if a different file of that name is still waiting).
fn receive(staging: &Path, backend: &dyn Backend, device: &str, object: &str) -> Result<Option<PathBuf>> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let part = staging.join(format!(".usb-{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let name = match backend.download(device, object, &part) {
        Ok(n) => n,
        Err(e) => {
            // Unplugged mid-file: nothing half-received stays.
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    let Some(name) = name.as_deref().and_then(super::file_name) else {
        let _ = std::fs::remove_file(&part);
        return Ok(None);
    };
    let synced = std::fs::OpenOptions::new().write(true).open(&part).and_then(|f| f.sync_all());
    if let Err(e) = synced {
        let _ = std::fs::remove_file(&part);
        return Err(anyhow!("{name}: {e}"));
    }
    let to = super::free_name(staging, &name);
    std::fs::rename(&part, &to)?;
    Ok(Some(to))
}

/// Start this platform's camera stack: events go to `tx` until the process ends. On macOS they only
/// flow while the main thread runs its run loop (the app's does; otherwise see [`run_main_loop`]).
/// `examples/usbcams.rs` uses this alone to list cameras and print what they report.
#[cfg(windows)]
pub fn watch(tx: mpsc::Sender<UsbEvent>) -> Result<Box<dyn Backend>> {
    windows::start(tx)
}
#[cfg(target_os = "macos")]
pub fn watch(tx: mpsc::Sender<UsbEvent>) -> Result<Box<dyn Backend>> {
    macos::start(tx)
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn watch(_tx: mpsc::Sender<UsbEvent>) -> Result<Box<dyn Backend>> {
    Err(anyhow!("receiving over USB needs Windows or macOS (use the camera's FTP transfer)"))
}

/// macOS: ImageCaptureCore calls back on the main thread, so a command-line program hands its main
/// thread over to the run loop here (never returns). Elsewhere: parks the thread forever.
pub fn run_main_loop() -> ! {
    #[cfg(target_os = "macos")]
    macos::run_main_loop();
    #[allow(unreachable_code)]
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
mod tests;
