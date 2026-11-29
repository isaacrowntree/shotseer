//! Share… on Windows (stream G2): the system share sheet (`DataTransferManager`), opened for a
//! desktop window through `IDataTransferManagerInterop`. The files are handed over as storage items
//! (Mail, Nearby Share, Teams, Phone Link… take them). Kept apart from the app so it can be checked
//! for Windows from any host with only the `windows` crate.

use std::path::PathBuf;
use std::sync::Mutex;
use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows::core::{HSTRING, Interface};
use windows_collections::IIterable;

/// The handler registered for the last share (one at a time per window: replaced on the next).
static TOKEN: Mutex<Option<(isize, i64)>> = Mutex::new(None);

/// Open the share sheet for `files` over the window `hwnd` (its raw handle). Called on the window's
/// thread (the sheet belongs to it).
pub fn share(hwnd: isize, title: &str, files: &[PathBuf]) -> windows::core::Result<()> {
    // SAFETY: RoInitialize takes a plain enum; a thread already set up just reports it.
    let _ = unsafe { windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED) };
    // Each file is there and readable before the sheet opens (an error here, not an empty sheet).
    for f in files {
        StorageFile::GetFileFromPathAsync(&HSTRING::from(f.as_os_str()))?.join()?;
    }
    let paths: Vec<PathBuf> = files.to_vec();
    let interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let window = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: `window` is a live top-level window of this process, passed in by its owner.
    let dtm: DataTransferManager = unsafe { interop.GetForWindow(window)? };
    let mut held = TOKEN.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((w, t)) = held.take()
        && w == hwnd
    {
        let _ = dtm.RemoveDataRequested(t);
    }
    let title = HSTRING::from(title);
    let token = dtm.DataRequested(&TypedEventHandler::new(move |_, args: windows::core::Ref<DataRequestedEventArgs>| {
        if let Some(args) = args.as_ref() {
            let data = args.Request()?.Data()?;
            data.Properties()?.SetTitle(&title)?;
            let mut items: Vec<Option<IStorageItem>> = vec![];
            for f in &paths {
                let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(f.as_os_str()))?.join()?;
                items.push(Some(file.cast::<IStorageItem>()?));
            }
            data.SetStorageItems(&IIterable::<IStorageItem>::from(items), true)?;
        }
        Ok(())
    }))?;
    *held = Some((hwnd, token));
    drop(held);
    // SAFETY: as above.
    unsafe { interop.ShowShareUIForWindow(window) }
}
