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
rules and the ledger behave identically. Cameras usually need their USB mode set to "PC remote" /
"tethered" (Sony PC Remote, Nikon "MTP/PTP", Canon default), and some only send events while the shot
is also written to the card.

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

## The rest of Lightroom's keys (2026-11-26)

Checked against Adobe's [Lightroom Classic keyboard shortcuts](https://helpx.adobe.com/lightroom-classic/help/keyboard-shortcuts.html)
(helpx answers 403 to scripts; read through the Wayback Machine copy of 2025-12-28). siftshot's table is
`app/frontend/src/lib/keys.ts`, published as `site/shortcuts.html`. Taken where siftshot has the feature: 0–5 and
Shift+0–5, `]` / `[` (one star more / less), 6–9 and Shift+6–9 (red, yellow, green, blue; Lightroom has no purple
key), P X U and their Shift forms, `` ` `` (cycle flag), Ctrl/⌘+↑/↓, Z, `\` (before only), Ctrl/⌘+Shift+C/V,
Ctrl/⌘+Shift+E, Ctrl/⌘+Z, Tab, F (Lightroom cycles screen modes; siftshot toggles full screen), = / −, G, E, D, R, F6,
Ctrl/⌘+/. Caps Lock auto advance is Lightroom's Photo → Auto Advance (not on that page).

Not taken: Ctrl/⌘+[ ] rotate (no 90° rotation in `develop::Edit` yet, and siftshot's Mac menu uses ⌘[ ⌘] for Back /
Forward), Y / Alt+Y / Shift+Y before-after layouts and J clipping (preview work, not keys), Shift+Tab, L lights out,
redo, paste from previous (Ctrl/⌘+Alt+V). Capture One's defaults were not compared.
