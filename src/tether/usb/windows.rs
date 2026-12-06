//! Windows Portable Devices: every connected camera is opened (read-only), subscribed to
//! `WPD_EVENT_OBJECT_ADDED`, and each new object is read through `IPortableDeviceResources`.
//!
//! One worker thread (COM, multithreaded apartment) owns the devices: it looks for cameras every
//! two seconds (plugged in, unplugged) and serves the downloads; the event callbacks only queue ids.

use super::{Backend, UsbEvent};
use anyhow::{Result, anyhow};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ};
use windows::core::{HSTRING, PCWSTR, PWSTR, implement};

const POLL: Duration = Duration::from_secs(2);
const GENERIC_READ: u32 = 0x8000_0000;
const SECURITY_IMPERSONATION: u32 = 2 << 16;

enum Req {
    Download { device: String, object: String, to: PathBuf, done: mpsc::Sender<Result<Option<String>>> },
}

struct Wpd {
    req: mpsc::Sender<Req>,
}

impl Backend for Wpd {
    fn download(&self, device: &str, object: &str, to: &Path) -> Result<Option<String>> {
        let (done, rx) = mpsc::channel();
        self.req
            .send(Req::Download { device: device.into(), object: object.into(), to: to.into(), done })
            .map_err(|_| anyhow!("the USB receiver stopped"))?;
        rx.recv().map_err(|_| anyhow!("the USB receiver stopped"))?
    }
}

pub(super) fn start(tx: mpsc::Sender<UsbEvent>) -> Result<Box<dyn Backend>> {
    let (req, reqs) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || {
        // SAFETY: Worker::new initialises COM on this new thread before anything else runs on it.
        let w = unsafe { Worker::new(tx) };
        match w {
            Ok(mut w) => {
                let _ = ready.send(Ok(()));
                w.run(reqs);
            }
            Err(e) => {
                let _ = ready.send(Err(anyhow!("Windows Portable Devices isn't available: {e}")));
            }
        }
    });
    started.recv().map_err(|_| anyhow!("the USB receiver didn't start"))??;
    Ok(Box::new(Wpd { req }))
}

struct Open {
    dev: IPortableDevice,
    cookie: PWSTR,
}

struct Worker {
    tx: mpsc::Sender<UsbEvent>,
    mgr: IPortableDeviceManager,
    open: HashMap<String, Open>,
    /// Devices that aren't cameras (phones, players): not opened again.
    other: HashSet<String>,
    /// Cameras that failed to open: reported once.
    failed: HashSet<String>,
}

impl Worker {
    unsafe fn new(tx: mpsc::Sender<UsbEvent>) -> windows::core::Result<Worker> {
        // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let mgr: IPortableDeviceManager = CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER)?;
            Ok(Worker { tx, mgr, open: HashMap::new(), other: HashSet::new(), failed: HashSet::new() })
        }
    }

    fn run(&mut self, reqs: mpsc::Receiver<Req>) {
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
                unsafe { self.scan() };
                next = Instant::now() + POLL;
            }
            match reqs.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Req::Download { device, object, to, done }) => {
                    let r = match self.open.get(&device) {
                        // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
                        Some(o) => unsafe { download(&o.dev, &object, &to) },
                        None => Err(anyhow!("the camera was disconnected")),
                    };
                    let _ = done.send(r);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Open cameras that appeared, let go of the ones that went.
    unsafe fn scan(&mut self) {
        // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
        let ids = unsafe { device_ids(&self.mgr) }.unwrap_or_default();
        let gone: Vec<String> = self.open.keys().filter(|k| !ids.contains(k)).cloned().collect();
        for id in gone {
            if let Some(o) = self.open.remove(&id) {
                // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
                unsafe { close(o) };
            }
            let _ = self.tx.send(UsbEvent::Disconnected { device: id });
        }
        self.other.retain(|k| ids.contains(k));
        self.failed.retain(|k| ids.contains(k));
        for id in ids {
            if self.open.contains_key(&id) || self.other.contains(&id) {
                continue;
            }
            // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
            match unsafe { open(&id, &self.tx) } {
                Ok(Some((o, name))) => {
                    self.failed.remove(&id);
                    self.open.insert(id.clone(), o);
                    let _ = self.tx.send(UsbEvent::Connected { device: id, name });
                }
                Ok(None) => {
                    self.other.insert(id);
                }
                Err(e) => {
                    if self.failed.insert(id) {
                        let _ = self.tx.send(UsbEvent::Problem(format!("can't open a camera: {e}")));
                    }
                }
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        for (_, o) in self.open.drain() {
            // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
            unsafe { close(o) };
        }
    }
}

unsafe fn close(o: Open) {
    // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
    unsafe {
        let _ = o.dev.Unadvise(PCWSTR(o.cookie.0));
        CoTaskMemFree(Some(o.cookie.0 as _));
        let _ = o.dev.Close();
    }
}

/// Every portable device's PnP id.
unsafe fn device_ids(mgr: &IPortableDeviceManager) -> windows::core::Result<Vec<String>> {
    // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
    unsafe {
        mgr.RefreshDeviceList()?;
        let mut n = 0u32;
        mgr.GetDevices(std::ptr::null_mut(), &mut n)?;
        if n == 0 {
            return Ok(vec![]);
        }
        let mut raw = vec![PWSTR::null(); n as usize];
        mgr.GetDevices(raw.as_mut_ptr(), &mut n)?;
        let mut ids = vec![];
        for p in raw.into_iter().take(n as usize) {
            if !p.is_null() {
                ids.extend(p.to_string().ok());
                CoTaskMemFree(Some(p.0 as _));
            }
        }
        Ok(ids)
    }
}

/// Open `id` read-only; if it's a camera, subscribe to its events and return it with its name.
unsafe fn open(id: &str, tx: &mpsc::Sender<UsbEvent>) -> Result<Option<(Open, String)>> {
    // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
    unsafe {
        let client: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
        client.SetStringValue(&WPD_CLIENT_NAME, &HSTRING::from("shotseer"))?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, GENERIC_READ)?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, SECURITY_IMPERSONATION)?;
        let dev: IPortableDevice = CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
        dev.Open(&HSTRING::from(id), &client)?;
        let props = dev.Content()?.Properties()?;
        let keys = key_collection(&[WPD_DEVICE_TYPE, WPD_DEVICE_FRIENDLY_NAME, WPD_DEVICE_MANUFACTURER, WPD_DEVICE_MODEL])?;
        let v = props.GetValues(WPD_DEVICE_OBJECT_ID, &keys)?;
        if v.GetUnsignedIntegerValue(&WPD_DEVICE_TYPE).ok() != Some(WPD_DEVICE_TYPE_CAMERA.0 as u32) {
            let _ = dev.Close();
            return Ok(None);
        }
        let (friendly, make, model) =
            (string(&v, &WPD_DEVICE_FRIENDLY_NAME), string(&v, &WPD_DEVICE_MANUFACTURER), string(&v, &WPD_DEVICE_MODEL));
        // An iPhone or iPad (it reports itself as a camera): let go, never held open (M17).
        if super::not_a_camera(None, make.as_deref(), None, friendly.as_deref().or(model.as_deref()).unwrap_or_default()) {
            let _ = dev.Close();
            return Ok(None);
        }
        let name = camera_name(friendly, make, model);
        let cb: IPortableDeviceEventCallback = Events { device: id.to_string(), tx: tx.clone() }.into();
        let cookie = match dev.Advise(0, &cb, None) {
            Ok(c) => c,
            Err(e) => {
                let _ = dev.Close();
                return Err(e.into());
            }
        };
        Ok(Some((Open { dev, cookie }, name)))
    }
}

/// "Nikon Z 8": the model with its maker, unless the friendly name (the user may have renamed it) says more.
fn camera_name(friendly: Option<String>, make: Option<String>, model: Option<String>) -> String {
    let brand = make.as_deref().and_then(|m| m.split_whitespace().next()).map(str::to_string);
    let made = match (brand, model) {
        (Some(b), Some(md)) if md.to_lowercase().starts_with(&b.to_lowercase()) => Some(md),
        (Some(b), Some(md)) => Some(format!("{b} {md}")),
        (_, md) => md,
    };
    let generic =
        |f: &String| f.eq_ignore_ascii_case("camera") || made.as_ref().is_some_and(|m| m.to_lowercase().contains(&f.to_lowercase()));
    friendly.filter(|f| !generic(f)).or(made).unwrap_or_else(|| "Camera".into())
}

unsafe fn key_collection(keys: &[PROPERTYKEY]) -> windows::core::Result<IPortableDeviceKeyCollection> {
    // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
    unsafe {
        let c: IPortableDeviceKeyCollection = CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER)?;
        for k in keys {
            c.Add(k)?;
        }
        Ok(c)
    }
}

unsafe fn string(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
    unsafe {
        let p = v.GetStringValue(key).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// Read one object to `to`. `None` for folders and other objects without file data.
unsafe fn download(dev: &IPortableDevice, object: &str, to: &Path) -> Result<Option<String>> {
    // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
    unsafe {
        let content = dev.Content()?;
        let obj = HSTRING::from(object);
        let keys = key_collection(&[WPD_OBJECT_CONTENT_TYPE, WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_NAME])?;
        let v = content.Properties()?.GetValues(&obj, &keys)?;
        let kind = v.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).ok();
        if kind == Some(WPD_CONTENT_TYPE_FOLDER) || kind == Some(WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT) {
            return Ok(None);
        }
        let Some(name) = string(&v, &WPD_OBJECT_ORIGINAL_FILE_NAME).or_else(|| string(&v, &WPD_OBJECT_NAME)) else {
            return Ok(None);
        };
        let mut chunk = 0u32;
        let mut stream = None;
        content.Transfer()?.GetStream(&obj, &WPD_RESOURCE_DEFAULT, STGM_READ.0, &mut chunk, &mut stream)?;
        let stream = stream.ok_or_else(|| anyhow!("{name}: the camera gave no data"))?;
        let mut f = std::fs::File::create(to)?;
        // Large files stream through in the driver's preferred chunk size (RAWs, 8K video).
        let mut buf = vec![0u8; (chunk as usize).clamp(64 << 10, 4 << 20)];
        loop {
            let mut got = 0u32;
            stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut got)).ok().map_err(|e| anyhow!("{name}: {e}"))?;
            if got == 0 {
                break;
            }
            f.write_all(&buf[..got as usize])?;
        }
        Ok(Some(name))
    }
}

/// Queues the camera's events for the receiver (called on a WPD thread).
#[implement(IPortableDeviceEventCallback)]
struct Events {
    device: String,
    tx: mpsc::Sender<UsbEvent>,
}

impl IPortableDeviceEventCallback_Impl for Events_Impl {
    fn OnEvent(&self, params: windows::core::Ref<IPortableDeviceValues>) -> windows::core::Result<()> {
        let Ok(p) = params.ok() else { return Ok(()) };
        // SAFETY: WPD COM calls on this worker thread, which initialised COM (`Worker::new`) and owns every interface it uses.
        unsafe {
            let ev = p.GetGuidValue(&WPD_EVENT_PARAMETER_EVENT_ID)?;
            if ev == WPD_EVENT_OBJECT_ADDED {
                if let Some(object) = string(p, &WPD_OBJECT_ID) {
                    let _ = self.tx.send(UsbEvent::Added { device: self.device.clone(), object });
                }
            } else if ev == WPD_EVENT_DEVICE_REMOVED {
                let _ = self.tx.send(UsbEvent::Disconnected { device: self.device.clone() });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn camera_names() {
        use super::camera_name as n;
        let s = |x: &str| Some(x.to_string());
        assert_eq!(n(None, s("Nikon Corporation"), s("Z 8")), "Nikon Z 8");
        assert_eq!(n(s("Z 8"), s("Nikon Corporation"), s("Z 8")), "Nikon Z 8");
        assert_eq!(n(s("Canon EOS R6m2"), s("Canon Inc."), s("Canon EOS R6m2")), "Canon EOS R6m2");
        assert_eq!(n(s("Studio A"), s("Sony"), s("ILCE-7M5")), "Studio A");
        assert_eq!(n(None, None, None), "Camera");
    }
}
