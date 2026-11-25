# Tethering: brands, connections and shortcuts

siftshot receives shots; it never controls the camera (decided 2026-11-24). Two ways a camera can hand
over each shot as it's taken:

## 1. FTP transfer (built: `src/tether.rs`)

The camera is the FTP client and siftshot the server, over Wi-Fi, Ethernet or USB-Ethernet. Generic, so
any camera that can upload to an FTP server works, once Secure Protocol / FTPS / SFTP is off.

| Brand | Bodies with built-in FTP (from the makers' manuals and support forums) | Notes |
|---|---|---|
| Sony | A7 V, A1/A1 II, A9 III, A7R V, A7S III, A7 IV, … | Wi-Fi, wired LAN, USB tethering. The first target. |
| Nikon | Z9, Z8, Z6III, Zf, Z5II | Wi-Fi; Z9 Ethernet; Z8/Z6III via USB-LAN. FTPS offered (Z9 from firmware 3.00): turn it off. The Z9 manual says FTP servers running third-party software are "not supported" (not guaranteed): test. |
| Canon | R1, R3, R5, R5 Mark II, R6 Mark II, R5 C (photo mode) | FTP/FTPS; the newer bodies also SFTP. Older/consumer bodies need a WFT transmitter. |
| Fujifilm | X-H2, X-H2S with the FT-XH grip (FTP, Frame.io) | Built-in Wi-Fi FTP on other bodies unconfirmed. |
| Others | OM System, Panasonic, Leica: varies by body | Mostly app-only transfer (no FTP). |

To verify per brand with a real body: passive vs active, folder commands (MKD/CWD), re-send behaviour,
`MDTM`/`SITE` commands we answer 502 to, and whether it insists on TLS.

Sources: [Nikon Z6III: FTP over Wi-Fi](https://onlinemanual.nikonimglib.com/z6III/en/ftp_servers_connecting_via_wireless_lan_99.html),
[Nikon Z9: FTP over Ethernet or WLAN](https://onlinemanual.nikonimglib.com/z9/en/ftp_servers_connecting_via_ethernet_or_wlan_67.html),
[Nikon Wireless Transmitter Utility: Z9/Z8/Z6III/Z5II/Zf](https://nikonimglib.com/wt4su/onlinehelp/en/05_using_settings_01.html),
[Canon community: R5 Mark II FTP/FTPS/SFTP](https://community.usa.canon.com/t5/EOS-DSLR-Mirrorless-Cameras/SFTP-with-Canon-EOS-R5-Mark-II/td-p/495497),
[Canon: transfer images over wireless](https://cam.start.canon/en/S001/manual/html/UG-01_MFT-i_0030.html),
[Fujifilm FT-XH](https://www.fujifilm-x.com/en-gb/support/download/procedure-ft-xh/),
[Sony FTP help guide (a7 V)](https://helpguide.sony.net/di/ftp_2540/v1/en/index.html).

## 2. USB, any PTP camera (next)

Almost every camera speaks PTP over USB, including the consumer bodies without FTP. Both operating
systems can receive shots without siftshot controlling anything and without replacing drivers (which
libgphoto2 needs on Windows):

- **Windows: Windows Portable Devices.** Keep the camera open and listen for `WPD_EVENT_OBJECT_ADDED`
  (raised when a capture creates a new object; the event carries its object id), then read the object
  through `IPortableDeviceResources`. The PTP driver only monitors events while an application has the
  device open. Sources: [WPD event constants](https://learn.microsoft.com/en-us/windows/win32/wpd_sdk/event-constants),
  [PTP events](https://learn.microsoft.com/en-us/windows-hardware/drivers/image/ptp-events),
  [Listening to MTP events](https://learn.microsoft.com/en-us/archive/blogs/dimeby8/listening-to-mtp-events).
- **macOS: ImageCaptureCore.** `ICCameraDevice.requestEnableTethering()`, then
  `cameraDevice(_:didAdd:)` for each new item, downloaded with `requestDownloadFile`. A developer report
  says Nikon bodies can take up to a minute before events start. Sources:
  [requestEnableTethering](https://developer.apple.com/documentation/imagecapturecore/iccameradevice/requestenabletethering()),
  [ICCameraDeviceDelegate](https://developer.apple.com/documentation/imagecapturecore/iccameradevicedelegate).

Shots received over USB go through the same staging folder and importer as FTP, so segments, RAW+JPEG
rules and the ledger behave identically. Built: `src/tether/usb.rs` (see section 3).

## Shortcuts other tethering tools use

| Action | Lightroom Classic | Capture One | siftshot |
|---|---|---|---|
| New shot / segment while tethered | Ctrl/⌘+Shift+T ("Segment photos by shots") | none by default; "Set as Capture Folder" can be assigned a custom shortcut | **Space**, and Ctrl/⌘+Shift+T |
| Show/hide the tether bar | Ctrl/⌘+T | — | (always shown while tethered) |
| Fire the camera | F12 | Ctrl/⌘+K | — (no camera control) |

Sources: [Lightroom: import from a tethered camera](https://helpx.adobe.com/lightroom-classic/desktop/import-photos/import-photos-tethered-camera.html),
[Lightroom keyboard shortcuts](https://helpx.adobe.com/lightroom-classic/desktop/introduction-to-lightroom-classic/keyboard-shortcuts.html),
[Capture One: next capture location](https://support.captureone.com/hc/en-us/articles/360002554438),
[Capture One community: next capture folder shortcut](https://support.captureone.com/hc/fr/community/posts/360009390818-next-capture-folder-shortcut-script).

## 3. USB receiver (built 2026-11-26: `src/tether/usb.rs`)

How it works, per platform:

- **Windows** (`usb/windows.rs`): one COM thread (multithreaded apartment) refreshes the WPD device list every
  2 s, opens each device **read-only** (`GENERIC_READ`), keeps it only if `WPD_DEVICE_TYPE` is camera, and
  `Advise`s an event callback. `WPD_EVENT_OBJECT_ADDED` carries the object id; the receiver reads its content type
  and original file name, skips folders, and streams `WPD_RESOURCE_DEFAULT` in the driver's chunk size into a
  hidden `.part` file. Unplugged devices drop out of the list (and `WPD_EVENT_DEVICE_REMOVED`).
- **macOS** (`usb/macos.rs`): an `ICDeviceBrowser` for local cameras; a session is opened on each; items reported
  before `deviceDidBecomeReadyWithCompleteContentCatalog:` are what's already on the card and are ignored; every
  `ICCameraFile` added afterwards is downloaded with `requestDownloadWithOptions:completion:` straight into
  staging under the `.part` name. Thumbnails and metadata are declined to keep the link free.
  `requestEnableTethering` isn't called: Apple deprecated it ("third party cameras that support the standard take
  picture command will have the capability enabled by default. This call will have no effect"). Delegates run on
  the main thread: the app's run loop serves them; `siftshot tether` hands its main thread to `usb::run_main_loop`.
  A developer report says Nikon bodies can take up to a minute before the catalog completes; nothing times out.
- **Shared** (`usb.rs`): per camera connection, each object id is fetched once; the `.part` is fsynced and renamed
  to the camera's file name (`_1` if a different file of that name is still waiting), then handed to the same
  `Importer` as FTP. A failed download (cable pulled) deletes the `.part` and shows on that camera's status line.
  RAW+JPEG arrive as two objects and pair in the importer, exactly as over FTP. A shot already filed (FTP and USB
  both on, or a card import) is recognised by the ledger and set aside, not filed twice.
- **Linux**: not built; the receiver reports "needs Windows or macOS" and FTP carries on.
- **Default**: on, alongside FTP, whenever receiving is switched on (`tether.usb`, Settings checkbox,
  `siftshot tether --no-usb` for one run). Nothing is sent to the camera except what the OS stack does to open a
  session and read files: no capture, no settings.

### What the cameras do (why some brands may not deliver)

The OS stacks surface the standard PTP `ObjectAdded` event. Reading libgphoto2's PTP driver (LGPL; read for
protocol knowledge only, no code taken) shows most bodies announce new shots differently while tethering:

| Brand | Camera setting for USB | Shot to the card too? | Standard ObjectAdded to a passive host? |
|---|---|---|---|
| Nikon Z (Z8, Z9, Z6III) | Network menu → **USB data connection → MTP/PTP** (the default; USB-LAN is for FTP over the cable) | Yes in MTP/PTP mode (shots go to the card) | **Likely, unconfirmed.** libgphoto2 polls Nikon's GetEvent/GetEventEx and only falls back to standard USB events; captures to SDRAM use Nikon's ObjectAddedInSDRAM. Card writes may raise standard ObjectAdded: the first body to test. |
| Sony Alpha (A7 IV, A7 V, A1) | MENU → Setup → USB → **USB Connection Mode**: MTP (card 1 visible) or Remote Shooting/"PC Remote" (with **Still Img. Save Dest.**: PC only / PC+Camera) | PC+Camera / Dest.+Camera keeps a card copy | **Probably not.** PC Remote needs Sony's SDIO_Connect handshake; new shots arrive as Sony event 0xC201 under the fixed handle 0xFFFFC001. Whether a body in MTP mode can shoot and raise ObjectAdded is unknown. Use FTP (USB-LAN or Wi-Fi). |
| Canon EOS R (R5, R6 II) | No USB mode menu; turn Wi-Fi off before connecting a cable | Not documented | **No, in practice.** libgphoto2: "EOS has no normal PTP events"; the host must SetRemoteMode/SetEventMode and poll GetEvent (Canon events 0xC181…). Use FTP on bodies that have it. |
| Fujifilm X (X-H2, X-T5) | Network/USB setting → USB POWER SUPPLY/COMM SETTING; **SELECT CONNECTION SETTING → USB TETHER SHOOTING AUTO** | AUTO: shots go to the card while the computer is off or unplugged | **No, in practice.** libgphoto2: the camera "does not send us ObjectAdded events… we just synthesize them" by polling the object list after setting Fuji's PriorityMode. |

So the receiver is built for the generic case and needs a real body to prove which brands it reaches. If only
Nikon works, the options are (a) recommend FTP for the others (current advice in the Settings hint and
`siftshot tether --help`), or (b) listen to the vendor events / poll the newest folder, which needs a decision on
whether a vendor "event mode" handshake counts as camera control.

Prior art: digiCamControl (MIT, C#, WIA/WPD/MTP; receives each shot as taken, with Nikon/Canon quirks), libgphoto2
`gphoto2 --capture-tethered` (= wait-for-event-and-download; reported more reliable on Canon EOS R than capture
loops), Cascable (imports over USB from "any camera that supports the industry-standard PTP protocol"), Fujifilm
Tether App / X Acquire (needs USB TETHER SHOOTING AUTO).

Sources: [Sony A7 IV: USB Connection Mode](https://helpguide.sony.net/ilc/2110/v1/en/contents/TP1000616544.html),
[Sony A7 IV: Remote Shoot Setting](https://helpguide.sony.net/ilc/2110/v1/en/contents/TP1000656591.html),
[Sony: Still Img. Save Dest.](https://helpguide.sony.net/dc/2210/v1/en/contents/TP1000933857.html),
[Nikon Z8: USB data connection](https://onlinemanual.nikonimglib.com/z8/en/nwm_usb_%20data_connection_363.html),
[Nikon Z6III: USB data connection](https://onlinemanual.nikonimglib.com/z6III/en/nwm_usb_data_connection_377.html),
[Canon R5 Mark II: EOS Utility connection](https://cam.start.canon/en/C017/manual/html/UG-06_Network_0070.html),
[Fujifilm X-H2: USB tether shooting](https://fujifilm-dsc.com/en-int/manual/x-h2_connection/overview_usage/tethere/),
[libgphoto2 ptp2 driver](https://github.com/gphoto/libgphoto2/tree/master/camlibs/ptp2) (`library.c`, `ptp.c`, `ptp.h`),
[libgphoto2 #688: EOS R capture loops freezing](https://github.com/gphoto/libgphoto2/issues/688),
[digiCamControl](https://github.com/dukus/digiCamControl),
[Cascable](https://cascable.se/),
[ImageCaptureCore: requestEnableTethering (deprecated)](https://developer.apple.com/documentation/imagecapturecore/iccameradevice/requestenabletethering()),
[WPD event constants](https://learn.microsoft.com/en-us/windows/win32/wpd_sdk/event-constants).

### Manual test plan (with a real camera)

Use a throwaway library (`SIFTSHOT_CONFIG=<scratch settings.json>` with `photos.dest` in a scratch folder), never
the real one. Per body (Nikon Z first, then Sony, Canon, Fujifilm), per OS:

1. **Stack only:** `usbcams 120 <scratch dir>` (Windows: cross-built exe copied to `%TEMP%`; Mac: built there).
   Plug in: expect `Connected { name: "Nikon Z 8" }`. Take a RAW+JPEG shot: expect two `Added` and two downloaded
   files, sizes equal to the card's. Note the delay to the first event (Nikon on macOS: up to a minute).
2. **Receiver:** `siftshot tether` (or the app with receiving on). Expect "USB: <camera> connected", then per shot
   "received … over USB" and "filed 1 into <day>"; the tether bar says "· <camera> on USB".
3. **RAW+JPEG and segments:** with "keep JPEG companions" off, only the RAW is filed and the JPEG lands in
   `.siftshot/tether/left-out`. Press Space: next shots go to `<day>/01`.
4. **Burst:** 20 frames at high speed: every frame filed once, nothing left in staging but `left-out/`.
5. **Large files:** a long 4K/8K clip: filed whole (compare checksums with the card copy).
6. **Unplug mid-transfer:** pull the cable during a burst; no `.part` left; status shows the error; plug back in:
   "connected" again and new shots arrive. Then import the card: shots already received are skipped (ledger).
7. **Two cameras** at once: both listed; same-named files from each are both kept (`_1`).
8. **Switch off** receiving in Settings: new shots are ignored (the camera stays connected); on again: they arrive.
9. **FTP and USB together** (one body over USB-LAN FTP, or Sony FTP + Nikon USB): no shot filed twice.
10. If nothing arrives for a brand: record the USB mode tried and whether the camera could shoot while
    connected, and update the table above.
