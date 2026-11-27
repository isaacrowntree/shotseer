# Job 7: shoot tethered at an event or studio

Reviewer: UX job walk, first-time user, no docs. Code at main 92063b1 (`siftshot-wt/REVIEW`). C1 (tether bar truth),
the VPN-proof address and the 30 s stall are merged; C2 (setup and live feedback) and E ("Show latest") are in flight
and are credited where they cover a finding. Screenshots: only `shots-1fbd264` existed when this was written
(`16-tether-batch.png` predates C1 and shows no tether bar); `shots-92063b1` with C1's bar states had not appeared, so
bar states are traced from `TetherBar.svelte` and `src/tether/status.rs`, not seen.

Already reported elsewhere and not repeated: UI review R7, R8, R17 and "Tethering setup" (ui-review-2026-11-26.md
lines 18-19, 28, 56-58); Mac review M17 (USB grabs iPhones, asks no permission) and the macOS firewall prompt
(mac-review-2026-11-27.md lines 39, 107); M28 (Settings is a Save/Cancel modal).

## 1. Steps as a photographer expects them

1. Find "tethering" somewhere obvious (a menu item, a Devices entry, a button), not inside a general Settings list.
2. Pick the connection (Wi-Fi FTP, Ethernet / USB-LAN FTP, USB cable) and the camera brand.
3. Get the exact values to type into the camera: which network to join, Host (IP), Port, User, Password, Passive on,
   Secure off, and where those menus are on *this* brand. Values short enough to type with a dial.
4. Do it on the camera, press the camera's "connection test", and see the app confirm it at the same moment
   ("Camera ILCE-7M4 logged in from 192.168.1.23") or say exactly what the camera got wrong.
5. Take a test shot and see it appear large on screen within seconds.
6. Shoot. Split the day into parts (Ceremony, Reception) with one key, named on the fly.
7. Turn the screen (or a second monitor) to the client: the latest shot, full screen, updating by itself.
8. Problems mid-shoot: wrong password, lockout, port taken, walked out of Wi-Fi range, VPN on, laptop slept, USB camera
   plugged in but nothing arriving. Each says what happened and the one thing to do.
9. End the shoot: a summary ("412 received, 412 filed, 0 waiting"), a clear "safe to close", and then the card import
   fills in anything that didn't transfer (RAWs when only JPEGs were sent) into the same parts of the day.

## 2. Walkthrough (what actually happens)

**Finding it.** Tethering is one checkbox in Settings → General, between "Lightroom sidecars" and "Open at login":
"Receive shots from the camera as I take them (FTP transfer, or the camera on USB)" (`SettingsSheet.svelte`). No
menu item, no Devices entry (G plans one), no first-run mention. The sheet is a Save/Cancel modal that opens on the
photo/video presets; the tether section is below the fold.

**Setup text.** Ticking it shows one paragraph: "On the camera: MENU → Network → Transfer/Remote → FTP Transfer
Func. → Server Setting. Host Name **192.168.1.23**, Port **2121**, User **camera**, (the password appears after
Save). Secure Protocol Off, Passive Mode On…". The menu path is Sony's, shown to everyone. Nothing says the camera
must first join the same network, or how (Sony: Wi-Fi/Access Point Set.; Nikon: Network → Connect to FTP server
profile wizard; Canon: Network settings → Connection settings). Port and user are fixed text; the password
(10 random hex characters, `ensure_password`) appears only after Save and reopening Settings. C2 covers per-brand
steps, every address with adapter names, editable port/user, password before Save with Copy/New, and a
"waiting for login…" line.

**Confirming it.** After Save the bar appears at the bottom: grey dot "Waiting for camera 192.168.1.23:2121". The
"On the camera: Host Name…, Port…" hint is only a `title` tooltip on that text. When the camera logs in: amber,
pulsing "Connected · 192.168.1.23" (an IP, not a camera name). Good: this is the moment of truth and C1 made it real.
But until the camera actually *logs in*, every camera-side mistake looks identical to "the camera isn't trying":
Secure Protocol left on, Active mode, wrong port, a different network, Windows Firewall blocking a Public network,
venue Wi-Fi with client isolation. All of them stay "Waiting for camera" forever (§3: J7-02, J7-03).

**Wrong password.** Red bar "Login refused · 192.168.1.23" + "Open Settings"; tooltip "The camera's user name or
password doesn't match Settings". Settings opens at the top of the modal, not at the tether section. The server knows
whether the user name or the password was wrong (`Auth::check` returns BadUser vs BadPassword) but the bar doesn't say
which. Third wrong try: "Locked (5 min) · 192.168.1.23", "Too many wrong passwords from this camera: it's turned away
for 5 minutes". Fixing the password on the camera doesn't help until the 5 minutes pass, and no control in the app
clears it (switching tethering off and on doesn't reset `Auth.failures`). At a ceremony that's 5 lost minutes.

**Changing credentials or port.** The receiver is "started once (the port stays bound)": `apply_tether` returns early
once `started` is set, and `Auth` holds a copy of the user and password taken at start. So today, editing the
settings file, and after C2 the "New" password button and the editable port/user, would **not** reach the running
server until the app restarts: the camera typed with the new password is refused as wrong, and locked after three
tries (J7-01).

**Port in use.** Red "Failed: can't listen on port 2121: Address already in use (os error 48)" with "Open Settings";
today there is no port field to change (C2 adds it; J7-01 still applies).

**VPN.** Fixed on main: tunnels are never offered as the Host. But `virtual_adapter` also drops `bridge*` (macOS
Internet Sharing, the usual way to put a camera on a Mac's own network at a venue with no Wi-Fi) and every
link-local address (a camera cabled straight to the laptop with no router gets 169.254.x.x): those setups get no
usable Host at all (J7-07).

**Shooting.** Shots arrive, the bar shows "Last shot 4 s ago (12 in this segment)". If you're looking at that day,
new tiles join in place (R7 fixed) at the end of the grid with no scroll or highlight; on any other page a toast
"3 new from the camera · Show". Filing failures (library drive full, backup drive gone) show as a 3.5 s toast with the
first error only, while the bar keeps saying all is well; JPEGs left out by "RAW only" and shots already in the
library are counted in `Batch.skipped` and shown nowhere (J7-09).

**Segments.** "New segment" (Space or Ctrl/⌘+Shift+T) creates the next numbered folder; inline Name/Place fields in
the bar; `day › 01` shows where shots go; an unused segment is reused, so a stray Space doesn't skip numbers. Good,
and closer to Lightroom's "Segment photos by shots" than Capture One's manual capture folders. Gaps: Space in the
grid means "view" when not tethered and "new segment" when tethered, with no visible confirmation yet (C2's flash);
"No segments" doesn't say what it does (C2 renames it).

**Showing the client.** Nothing yet: no "follow latest", no second-screen view (E's "Show latest" is planned).

**Walking out of range.** After 30 s of silence mid-upload: red "Failed: a shot from 192.168.1.23 stopped arriving
(the camera sent nothing for 30 s)". Accurate, but "Failed" reads as "the receiver broke" and nothing says the
camera will resend when back in range (J7-10).

**USB.** Plug in a Sony A7 IV: "Connected · ILCE-7M4 on USB", pulsing. Per `docs/research/tethering.md` §3, Sony,
Canon and Fujifilm probably never raise the standard ObjectAdded event to a passive host, so the photographer shoots
the ceremony believing it's tethered and nothing arrives (J7-04). The Settings hint does warn, but only with "USB"
ticked, in Settings, in small print.

**Ending.** No "End shoot". Turning off = Settings → untick → Save. No summary of received/filed/waiting. Importing
the card afterwards skips shots already received (ledger), but card import has no segment option, so after a
JPEG-over-FTP shoot the RAWs land in the day root while their JPEGs sit in `01 Ceremony/`, `02 Reception/` (J7-13).

**Elsewhere.** Lightroom Classic shows the tethered model, exposure and a capture button in its bar and puts each new
shot in the Loupe ([Adobe: tethered capture](https://helpx.adobe.com/lightroom-classic/desktop/import-photos/import-photos-tethered-camera.html));
Capture One shows the attached camera in the Camera tool, has Next Capture Location / naming
([Capture One: next capture location](https://support.captureone.com/hc/en-us/articles/360002554438)) and a separate
client viewer (Capture One Live); Sony Imaging Edge Desktop "Remote" pairs over Wi-Fi/USB with the camera named on
screen; Photo Mechanic users run a separate FTP server and Photo Mechanic watches the folder (Live Ingest), so
diagnosing the camera is entirely on them; ShutterSnitch's own listing says most of the work is camera-side setup and
ships per-brand walkthroughs plus a live connection log (cited in `docs/research/tethering.md`). Siftshot's
advantage is that it *is* the server, so it can see every connection attempt and command the camera sends: it
should use that to beat all of them on diagnosis.

## 3. Findings

| id | sev | problem | evidence | fix | owner |
|---|---|---|---|---|---|
| J7-01 | High | Credential and port changes never reach the running receiver: it starts once, `Auth` copies user/password at start, `apply_tether` returns early once `started`. C2's "New" password, editable user and port would silently need an app restart; the camera with the new password is refused, then locked. | `app/src/tether.rs` `apply_tether` (`if t.started.swap(true…) { start_usb; return }`); `src/tether.rs` `serve_bound_with` (`Auth { user: t.user.clone(), password: t.password.clone() }`) | `Auth` reads credentials from shared state (`Arc<RwLock<…>>`) updated on save; a port change stops the runtime and rebinds (report the bind error as today). Rust test: change password while serving, old one refused, new one accepted. | C2 |
| J7-02 | High | "Waiting for camera" forever when the camera can't reach the laptop at all: Windows Defender Firewall's first-run prompt defaults to Private only, venue/hotel Wi-Fi is usually a Public profile; macOS firewall prompt (Mac review); venue Wi-Fi client isolation; camera on another network. No hint, no check. | `TetherBar.svelte` `waiting` case; nothing in `src/tether.rs` inspects firewall or network profile | After ~60 s waiting with no TCP connection, the bar expands a checklist: same network as `<adapter>`?, Windows: network is Public → "Make this network Private" (INetworkListManager category) or firewall rule missing; venue Wi-Fi may block devices from seeing each other → use the laptop's hotspot or a travel router. Add Private+Public inbound rules for the app at install. | C2 + new (installer) |
| J7-03 | High | Camera-side mistakes before login are indistinguishable: Secure Protocol on (AUTH TLS), Active mode (PORT/EPRT refused, libunftp is PassiveOnly), wrong port. Status stays Waiting, or Connected with no shots. | `serve_bound_with` accept loop sees every connection but emits nothing until `PresenceEvent::LoggedIn`; `FtpEvent` has no "connected/not logged in" | Emit `Attempt(ip)` on accept ("Camera at 192.168.1.23 is trying…"); recognise AUTH TLS/AUTH SSL ("The camera wants a secure connection: turn Secure Protocol / FTPS off") and PORT/EPRT ("Turn Passive Mode on") via a command hook or reply log; a connection that closes without USER → "connected but gave up: check Secure Protocol". | new (C2 files) |
| J7-04 | High | USB "Connected · ILCE-7M4 on USB" pulses for brands that likely never deliver over passive USB (Sony, Canon, Fujifilm), so a whole ceremony can go untethered unnoticed. | `status.rs` counts any USB camera as Connected; `docs/research/tethering.md` §3 brand table ("Probably not" / "No, in practice") | Until a body is proven: "ILCE-7M4 on USB: take a test shot"; if no shot arrives within ~1 min of a shot on the card (or simply no arrival), say "Sony cameras may not send over USB to Siftshot: use FTP (steps)". Mark brands proven/unproven in code from the manual test plan. | C2 |
| J7-05 | High | Setup is a Sony menu path in one paragraph inside General settings; no network-join step; nothing says "camera and computer on the same network"; no camera connection-test step; the bar's "Open Settings" lands at the top of the modal. | `SettingsSheet.svelte` tether `row`; `TetherBar.svelte` `tether-settings` button | A dedicated Tethering sheet (or tab, per M28) reachable from the bar, a Devices entry (G) and the File/app menu: connection (Wi-Fi / Ethernet or USB-LAN / USB), brand select (D9), numbered steps including joining the network, the values in large mono type, then "Run the camera's connection test now" with the live status inline as step 4. C2 has most parts; add network step, entry points, and focus the section when opened from the bar. | C2, G |
| J7-06 | Med | Password: 10 random hex characters, typed on a camera with a dial; C2 plans generate/Copy/New only, not editable. Photographers with an existing FTP profile (ShutterSnitch, PM + server) can't match it. Copy is little use when the target is a camera. | `src/tether.rs` `ensure_password`; plan C2 text | Editable password; default 8 lowercase letters without look-alikes (l/i/o) in groups ("kmrt-vbza"), shown large; keep Copy for Nikon's Wireless Transmitter Utility users. | C2 |
| J7-07 | Med | Address list drops setups without a router: `bridge*` (macOS Internet Sharing) and link-local 169.254.x.x (camera cabled straight to the laptop, Nikon Z9 Ethernet / USB-LAN with no DHCP). | `src/tether.rs` `virtual_adapter` PREFIXES `"bridge"`, `camera_reachable` `!is_link_local()` | Keep `bridge100`-style Internet Sharing bridges with a private address ("Internet Sharing"); list link-local addresses last with "direct cable: give the camera a fixed address like 169.254.x.10". Verify the Windows Mobile Hotspot adapter (192.168.137.1) is kept. | C2 |
| J7-08 | Med | Lockout can't be cleared and "Login refused" doesn't say which half is wrong (server knows BadUser vs BadPassword). | `Auth::check` (failures persist; `set_on(false)` clears only the Tracker); `TetherBar.svelte` hint | Button "Let the camera try again" (clears `failures` for that address); words "Wrong password from 192.168.1.23" / "Unknown user 'ftpuser' (Siftshot expects 'camera')". | C2 |
| J7-09 | Med | Filing problems invisible on the bar: disk full returns early (shots pile up in staging), backup errors, `skipped` (JPEGs left out, already in library) never shown; first error only as a 3.5 s toast while the bar says "Last shot 4 s ago". | `import_staged` (`b.errors.push("not enough free space…"); return b`); `state.svelte.ts` `onTetherBatch` shows `b.errors[0]` only; Tracker has no filing state | Tracker takes Batch results: "12 waiting to be filed: library drive full" in red with Open folder; "2 JPEGs left out (RAW only)" muted with a link to the rule; staging count when > 0. | C2 |
| J7-10 | Med | Out of range reads as a receiver failure: "Failed: a shot from 192.168.1.23 stopped arriving (the camera sent nothing for 30 s)"; no recovery advice. | `status.rs` `Stalled` → `Failed`; `STALL` | Separate state "Camera out of reach?" (amber, not red): "A shot stopped mid-transfer. The camera sends it again when back in range: check its transfer list." Keep "Failed:" for "not receiving at all". | C2 |
| J7-11 | Med | The camera values in the bar are a tooltip only; with no network the bar reads "Waiting for camera :2121". | `TetherBar.svelte` `title={hint}`, `{t.host ?? ""}:{t.port}` | Clicking the status opens a small popover with Host/Port/User/Password and brand steps; no address → "No network: join Wi-Fi or plug in Ethernet". | C2 |
| J7-12 | Med | No end of session: off is a checkbox in a modal; no summary, no "everything is filed", no prompt to import the card for what didn't transfer. | `SettingsSheet.svelte` `set-tether`; `TetherBar.svelte` has no stop | Bar gets Pause (C2) and "End shoot": summary (received, filed, left out, waiting, per segment), "All filed. Safe to close", and "Import the card to add the rest" when a card is in. Warn on quit while files are in `.incoming` or staging. | C2 + new |
| J7-13 | Med | Card import after a tethered day ignores segments: RAWs land in the day root while their JPEGs (sent over FTP) are in `01 Ceremony/` etc.; pairs split. | `plan.rs` `PlanOptions.segment` is set only by `import_staged`; ImportView has no segment control | Card import files a shot into the folder where its tethered twin (same group + time) already is, else into the segment whose time span covers it (record each segment's first/last capture time). | new (B2 / segments) |
| J7-14 | Med | No client view: new tiles join at the end of the grid without scroll or highlight; no follow-latest, no second-display view. | `state.svelte.ts` `onTetherBatch`; DayView reload in place | E's "Show latest" (loupe follows arrivals; F = full screen); also a "Client view" window on a second display with no chrome, and a short highlight on new tiles in the grid. | E |
| J7-15 | Low | Laptop idle sleep during a long ceremony stops receiving; nothing prevents it. | no power assertion anywhere in `app/src/tether.rs` | While tethering is on and a camera connected: macOS `IOPMAssertionCreateWithName(PreventUserIdleSystemSleep)`, Windows `SetThreadExecutionState(ES_SYSTEM_REQUIRED|ES_CONTINUOUS)`; note "Keeping this Mac awake while tethered". | new |
| J7-16 | Low | Two shooters on FTP appear as two IPs; no way to tell which camera is which, or count per camera. | `status.rs` `Connected { via: ip strings }` | Name each address from the first shot's EXIF model ("ILCE-7M4 · 192.168.1.23"), count per camera. | C2 |
| J7-17 | Low | Space changes meaning when tethered (view → new segment) with no feedback; a stray Space after shots were filed makes a new segment silently. | `keys.ts` `new-segment`; `next_segment` reuses only unused segments | C2's flash "Segment 03 started" plus Undo in the toast (reuse the previous segment if nothing arrived). | C2 |
| J7-18 | Low | Lightroom Classic users aren't told how tethered shots reach LrC (folders appear only after Synchronize Folder / Import). | no copy in tether UI | One line in setup and End-shoot summary: "In Lightroom Classic: Library → Synchronize Folder on <day>", or Import → Add for a new day. | C2 copy |

## 4. Top 3 changes

1. **Make the server explain the camera (J7-02, J7-03, J7-04, J7-08).** Siftshot sees every connection and command,
   so "Waiting for camera" should become "Camera at .23 wants a secure connection: turn Secure Protocol off",
   "Turn Passive Mode on", "Wrong password", "Nothing has reached this computer: Windows treats this network as
   Public", and an unproven USB body should say so instead of pulsing "Connected". This is what no competitor does well.
2. **One guided setup that is its own test, with values that actually apply (J7-01, J7-05, J7-06, J7-07, J7-11).**
   A Tethering sheet reachable from the bar, Devices and the menu: connection, brand, network-join step, typeable
   editable credentials applied live without restart, every reachable address including Internet Sharing and direct
   cable, then "run the camera's connection test" with the status inline. Fix J7-01 before C2 merges.
3. **Truth to the end of the shoot (J7-09, J7-12, J7-13, J7-14).** The bar reports filing, not just arrival;
   "End shoot" gives a summary and "safe to close"; the card import completes the tethered segments instead of
   splitting RAW/JPEG pairs; E's Show latest gives the client view.
