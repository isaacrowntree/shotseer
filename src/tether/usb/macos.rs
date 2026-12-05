//! ImageCaptureCore: an `ICDeviceBrowser` finds local cameras, shotseer opens a session on each and
//! downloads every file the camera adds once its content catalog is complete (items reported before
//! that are what's already on the card). Some bodies (Nikon) can take up to a minute before the
//! catalog completes and new shots are reported; nothing times out meanwhile.
//!
//! ImageCaptureCore calls its delegates on the main thread, so all of its objects live there (in
//! `MAIN`); the receiver's thread reaches them through the main dispatch queue. Download completions
//! arrive on any queue.

use super::{Backend, UsbEvent};
use anyhow::{Result, anyhow};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSNumber, NSObjectProtocol, NSRunLoop, NSString, NSURL};
use objc2_image_capture_core::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// A file that hasn't arrived after this long is given up on (a 100 MB RAW over USB 2 takes ~5 s).
const DOWNLOAD_WAIT: Duration = Duration::from_secs(600);

struct Cam {
    /// Kept open (ImageCaptureCore only holds it weakly through the browser).
    _dev: Retained<ICCameraDevice>,
    /// The content catalog is complete: items added from now on are new shots.
    ready: bool,
}

struct Main {
    _browser: Retained<ICDeviceBrowser>,
    delegate: Retained<Delegate>,
    cameras: HashMap<String, Cam>,
    /// New files waiting to be fetched, by the object id handed to the receiver.
    items: HashMap<String, Retained<ICCameraFile>>,
    next: u64,
}

thread_local! {
    static MAIN: RefCell<Option<Main>> = const { RefCell::new(None) };
}

struct Ivars {
    tx: mpsc::Sender<UsbEvent>,
}

fn id_of(d: &ICDevice) -> String {
    // SAFETY: ICDevice getters on a device the browser handed us; no preconditions.
    unsafe { d.UUIDString() }.map(|s| s.to_string()).unwrap_or_else(|| format!("{:p}", d as *const ICDevice))
}

fn name_of(d: &ICDevice) -> String {
    // SAFETY: ICDevice getters on a device the browser handed us; no preconditions.
    unsafe { d.name() }.map(|s| s.to_string()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Camera".into())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ShotseerTetherDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    // SAFETY: Delegate is a plain NSObject subclass whose only ivar is a channel sender: NSObjectProtocol holds.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the delegate methods below have the exact selectors and argument types ImageCaptureCore calls.
    unsafe impl ICDeviceBrowserDelegate for Delegate {
        #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
        fn did_add_device(&self, _b: &ICDeviceBrowser, device: &ICDevice, _more: bool) {
            let Some(cam) = device.downcast_ref::<ICCameraDevice>() else { return };
            // SAFETY: ICDevice getters on a device the browser handed us; no preconditions.
            let (vendor, kind) = unsafe { (device.usbVendorID(), device.productKind().map(|k| k.to_string())) };
            if super::not_a_camera(u32::try_from(vendor).ok(), None, kind.as_deref(), &name_of(device)) {
                return; // an iPhone or iPad: never opened (M17)
            }
            let cam = cam.retain();
            MAIN.with_borrow_mut(|m| {
                let Some(m) = m else { return };
                // SAFETY: an ImageCaptureCore call on objects we hold, on the main thread (every caller runs inside `on_main`).
                unsafe {
                    cam.setDelegate(Some(ProtocolObject::from_ref(&*m.delegate)));
                    cam.requestOpenSession();
                }
                m.cameras.insert(id_of(device), Cam { _dev: cam, ready: false });
            });
        }

        #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
        fn did_remove_device(&self, _b: &ICDeviceBrowser, device: &ICDevice, _more: bool) {
            self.gone(device);
        }
    }

    // SAFETY: the delegate methods below have the exact selectors and argument types ImageCaptureCore calls.
    unsafe impl ICDeviceDelegate for Delegate {
        #[unsafe(method(didRemoveDevice:))]
        fn did_remove(&self, device: &ICDevice) {
            self.gone(device);
        }

        #[unsafe(method(device:didOpenSessionWithError:))]
        fn did_open(&self, device: &ICDevice, error: Option<&NSError>) {
            match error {
                None => self.send(UsbEvent::Connected { device: id_of(device), name: name_of(device) }),
                Some(e) => self.send(UsbEvent::Problem(format!("can't open {}: {}", name_of(device), e.localizedDescription()))),
            }
        }

        #[unsafe(method(device:didCloseSessionWithError:))]
        fn did_close(&self, device: &ICDevice, _error: Option<&NSError>) {
            self.send(UsbEvent::Disconnected { device: id_of(device) });
        }
    }

    // SAFETY: the delegate methods below have the exact selectors and argument types ImageCaptureCore calls.
    unsafe impl ICCameraDeviceDelegate for Delegate {
        #[unsafe(method(cameraDevice:didAddItems:))]
        fn did_add_items(&self, camera: &ICCameraDevice, items: &NSArray<ICCameraItem>) {
            let device = id_of(camera);
            let added: Vec<String> = MAIN.with_borrow_mut(|m| {
                let Some(m) = m else { return vec![] };
                if !m.cameras.get(&device).is_some_and(|c| c.ready) {
                    return vec![]; // still cataloguing what's on the card
                }
                let mut ids = vec![];
                for item in items.iter() {
                    if let Some(f) = item.downcast_ref::<ICCameraFile>() {
                        m.next += 1;
                        let id = m.next.to_string();
                        m.items.insert(id.clone(), f.retain());
                        ids.push(id);
                    }
                }
                ids
            });
            for object in added {
                self.send(UsbEvent::Added { device: device.clone(), object });
            }
        }

        #[unsafe(method(cameraDevice:didRemoveItems:))]
        fn did_remove_items(&self, _c: &ICCameraDevice, _items: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDevice:didReceiveThumbnail:forItem:error:))]
        fn did_thumb(&self, _c: &ICCameraDevice, _t: Option<&CGImage>, _i: &ICCameraItem, _e: Option<&NSError>) {}

        #[unsafe(method(cameraDevice:didReceiveMetadata:forItem:error:))]
        fn did_meta(&self, _c: &ICCameraDevice, _m: Option<&NSDictionary>, _i: &ICCameraItem, _e: Option<&NSError>) {}

        #[unsafe(method(cameraDevice:didRenameItems:))]
        fn did_rename(&self, _c: &ICCameraDevice, _items: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDeviceDidChangeCapability:))]
        fn did_change_capability(&self, _c: &ICCameraDevice) {}

        #[unsafe(method(cameraDevice:didReceivePTPEvent:))]
        fn did_ptp_event(&self, _c: &ICCameraDevice, _data: &NSData) {}

        #[unsafe(method(deviceDidBecomeReadyWithCompleteContentCatalog:))]
        fn did_become_ready(&self, camera: &ICCameraDevice) {
            let device = id_of(camera);
            MAIN.with_borrow_mut(|m| {
                if let Some(c) = m.as_mut().and_then(|m| m.cameras.get_mut(&device)) {
                    c.ready = true;
                }
            });
            // No `requestEnableTethering`: deprecated, Apple says it has no effect (cameras that
            // support the standard take-picture command have tethering on by default).
        }

        #[unsafe(method(cameraDeviceDidRemoveAccessRestriction:))]
        fn did_unlock(&self, _d: &ICDevice) {}

        #[unsafe(method(cameraDeviceDidEnableAccessRestriction:))]
        fn did_lock(&self, _d: &ICDevice) {}

        // No thumbnails or metadata: they'd only slow the USB link down.
        #[unsafe(method(cameraDevice:shouldGetThumbnailOfItem:))]
        fn should_thumb(&self, _c: &ICCameraDevice, _i: &ICCameraItem) -> bool {
            false
        }

        #[unsafe(method(cameraDevice:shouldGetMetadataOfItem:))]
        fn should_meta(&self, _c: &ICCameraDevice, _i: &ICCameraItem) -> bool {
            false
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, tx: mpsc::Sender<UsbEvent>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { tx });
        // SAFETY: `init` on a freshly allocated Delegate with its ivars set (NSObject's initialiser).
        unsafe { msg_send![super(this), init] }
    }
    fn send(&self, e: UsbEvent) {
        let _ = self.ivars().tx.send(e);
    }
    fn gone(&self, device: &ICDevice) {
        let id = id_of(device);
        let had = MAIN.with_borrow_mut(|m| m.as_mut().and_then(|m| m.cameras.remove(&id)).is_some());
        if had {
            self.send(UsbEvent::Disconnected { device: id });
        }
    }
}

/// Run `f` on the main thread: now if this is it, else queued (never waits for it).
fn on_main(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    match MainThreadMarker::new() {
        Some(mtm) => f(mtm),
        // SAFETY: this closure runs on the main queue, which is the main thread.
        None => DispatchQueue::main().exec_async(move || f(unsafe { MainThreadMarker::new_unchecked() })),
    }
}

pub(super) fn start(tx: mpsc::Sender<UsbEvent>) -> Result<Box<dyn Backend>> {
    on_main(move |mtm| {
        MAIN.with_borrow_mut(|m| {
            if m.is_some() {
                return; // one browser per process
            }
            let delegate = Delegate::new(mtm, tx);
            // SAFETY: an ImageCaptureCore call on objects we hold, on the main thread (every caller runs inside `on_main`).
            unsafe {
                let browser = ICDeviceBrowser::new();
                browser.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                browser.setBrowsedDeviceTypeMask(ICDeviceTypeMask(ICDeviceTypeMask::Camera.0 | ICDeviceLocationTypeMask::Local.0));
                browser.start();
                *m = Some(Main { _browser: browser, delegate, cameras: HashMap::new(), items: HashMap::new(), next: 0 });
            }
        });
    });
    Ok(Box::new(Icc))
}

/// Hand the main thread to its run loop (command-line programs; the app's already runs).
pub(super) fn run_main_loop() -> ! {
    loop {
        NSRunLoop::mainRunLoop().run();
    }
}

struct Icc;

impl Backend for Icc {
    fn download(&self, _device: &str, object: &str, to: &Path) -> Result<Option<String>> {
        let (done, rx) = mpsc::channel::<Result<Option<String>>>();
        let (object, to) = (object.to_string(), to.to_path_buf());
        on_main(move |_| {
            let Some(file) = MAIN.with_borrow_mut(|m| m.as_mut().and_then(|m| m.items.remove(&object))) else {
                let _ = done.send(Ok(None));
                return;
            };
            // SAFETY: an ImageCaptureCore call on objects we hold, on the main thread (every caller runs inside `on_main`).
            let name = unsafe { file.originalFilename().or_else(|| file.name()) }.map(|s| s.to_string());
            let (Some(name), Some(dir), Some(part)) = (name, to.parent(), to.file_name()) else {
                let _ = done.send(Ok(None));
                return;
            };
            // SAFETY: an ImageCaptureCore call on objects we hold, on the main thread (every caller runs inside `on_main`).
            unsafe {
                let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&dir.to_string_lossy()), true);
                let save_as = NSString::from_str(&part.to_string_lossy());
                let yes = NSNumber::new_bool(true);
                let keys: [&ICDownloadOption; 3] = [ICDownloadsDirectoryURL, ICSaveAsFilename, ICOverwrite];
                let values: [&AnyObject; 3] = [&url, &save_as, &yes];
                let options = NSDictionary::from_slices(&keys, &values);
                let block = RcBlock::new(move |_saved: *mut NSString, error: *mut NSError| {
                    let r = match error.as_ref() {
                        Some(e) => Err(anyhow!("{name}: {}", e.localizedDescription())),
                        None => Ok(Some(name.clone())),
                    };
                    let _ = done.send(r);
                });
                let _ = file.requestDownloadWithOptions_completion(Some(&options), &block);
            }
        });
        rx.recv_timeout(DOWNLOAD_WAIT).map_err(|_| anyhow!("the camera didn't send the file"))?
    }
}
