# Job 08: travel with a laptop, then bring it all home

Reviewer 8 of 14. Code at `shotseer-wt/REVIEW` (main 92063b1). The Linux UI test has no sync screens, so this
walkthrough comes from reading the code: `app/frontend/src/views/SyncView.svelte`, `lib/sync.svelte.ts`,
`lib/state.svelte.ts` (event wiring), `components/Sidebar.svelte`, `app/src/sync.rs`, `src/sync.rs`, `src/library.rs`,
`src/media.rs`, `src/xmp/mod.rs`. Paths below are relative to the repo.

Already covered elsewhere, so cited rather than repeated: M4 ("Main Library & Travel…" loses its `&` in muda menus, G),
M9 (⇧⌘S for Sync clashes with Save As, G), the firewall note in mac-review §2 (the "Accept incoming connections?"
prompt), ui-review copy item ("open Sync" names a screen that doesn't exist, G), Sync label states (G), Local Network
permission wording (MAC). ROADMAP already lists the XMP `_1` collision (line 47), segment handling (line 58) and the
untested Mac ⇄ Windows round trip with the installed apps (line 10).

## 1. Steps as a user expects them

1. **Set up at home, before the trip.** Open something called Sync, Travel or Devices. Tell the home PC "you're the
   main library" and the laptop "you're the travel machine". Pair them with a code. Read one line on what will happen.
2. **On the road.** Import cards on the laptop as usual and cull them. See, somewhere, that these shots haven't gone
   home yet ("1,240 shots · 38 GB waiting for Home PC").
3. **Home.** The laptop notices the main library, or I press one button. Before it starts I see what will be sent and
   about how long it'll take.
4. **During the send.** Progress with files, GB and time left. I can pause or stop it and pick up later. If the
   laptop sleeps or the Wi-Fi drops, it resumes and doesn't start again.
5. **Arrival.** On the main library the shots land in the right day folders (including days I've already renamed
   there), with flags, stars, labels, edits, keywords, captions and segments. If Lightroom Classic is my catalog, it
   either picks them up or tells me to Synchronize Folder.
6. **Proof.** A report I trust: "1,240 of 1,240 on Home PC, checked byte for byte; 12 were already there; 0 failed."
   It names any failures and gives a Retry.
7. **Free the laptop.** I choose whether to delete the laptop's copies (all, older than N days, or none). I'm told what
   gets deleted and that the main library has each one.
8. **Later.** Send again after more culling and the changes follow. I can unpair, swap which machine is main, or
   replace the laptop.

## 2. Walkthrough (what the code does)

**Finding it.** Sidebar › Sync panel › one item, "Main library & travel" (standalone). It becomes "Main library" on
the main machine and "Send to {name}" on a paired laptop (`Sidebar.svelte:56`). The tray and the Mac menu have
"Main Library & Travel…" (M4). Nothing outside Sync mentions it: not first run, not Settings, and not the import
summary on a laptop. A user who doesn't know the feature exists won't find it from the job they're doing.

**Roles.** The page shows three radio cards: "Just this computer", "Main library", "Travel computer". The copy is good
and short. Clicking a card saves the role at once (`setRole` → `set_sync`). There's no confirmation, and nothing says
*which folders* are the main library: `mark_main_libraries` silently marks whatever Photos/Videos folders Settings
points at, and skips any that aren't plugged in. "Name on the network" saves on change.

**Pairing (main).** "Pair a travel computer" shows `123 456` with the line "On the travel computer, open Sync, choose
Travel computer, and type this code. It works for 10 minutes." No countdown is shown, and nothing reacts when the
code expires or has been tried five times: the big code stays on screen. When a laptop pairs, a toast says
"Paired with X." and the list of travel computers updates. A list row is just a name, with no last-sync time and no
Remove.

**Pairing (laptop).** Choose "Travel computer". Bonjour browses for 2 seconds (`discover(2)`). Each main library it
finds shows as a row: name, a raw `192.168.1.20:47821`, a code field and Pair. If none is found the page says "No
main library found on this network. Make sure Shotseer is running on it and it's set as the main library, then
Refresh." That doesn't cover the Mac Local Network permission being denied (MAC stream), a Windows firewall or Public
network profile, a guest or mesh network that isolates devices, or a main PC that's asleep. The fallback is a
"Enter its address instead" disclosure. Pair errors reach the user as raw strings in a toast, for example
`wrong code (or 192.168.1.20:47821 isn't the main library showing it)` and `no pairing code is showing (or it expired,
or was tried five times): show a new one`, which doesn't say *where* to show one. A connection failure surfaces as a
raw ureq/io message.

**On the road.** The page says "{main} isn't on this network right now. Shotseer will tell you when it is." Nothing
else in the app shows that shots are waiting: no count, no GB, no per-day "not yet sent" mark. Every 3 minutes
`spawn_home_watch` checks for the main library and toasts "{name} is on this network." with a Send action.

**Send.** Pressing "Send new shots" starts a run that first says "Finding the main library…", then Bonjour (3 s) and a
signed `prove` call. Next it hashes every media file in the laptop's libraries ("Checking DSC…", files only, so the
bar measures files here and bytes later and jumps), asks `/v2/have` in chunks of 2,000 and streams the missing files
one at a time. The progress line reads `412 / 1,240 · 12.3 GB of 38.0 GB · 2026/2026-11-21 Beach/DSC0412.ARW`, with
no rate or time left. Stop is a plain button. The laptop is never kept awake: there's no power assertion on either OS
(`IOPMAssertion`/`SetThreadExecutionState` don't appear anywhere).

**Main side while receiving.** The main machine gets one toast per pause in arrivals: "Received 1,240 new shots from
Laptop." `Receiving` and `Meta` server events are ignored by the UI (`sync.svelte.ts onServerEvent`), so a 2-hour
transfer shows nothing on the home PC until the end.

**Result.** The done panel reads "**{main}** now has all {files} of this computer's files: {sent} sent ({GB}). Every
one is checked byte for byte." Failures show as "{n} failed and stay here: a, b, c…". The freeing choice follows:
Free {GB} (recommended), Keep the last {keep_days} days, Keep everything. Then "Free space…", then a confirm with
"Delete N files". Freeing re-hashes each local file, asks the main library to re-read each file from disk (signed),
deletes only confirmed files, then removes empty folders. That safety design is excellent; the problems are in what
the screens claim and in what metadata travels.

**What travels.** Files are matched by content, so duplicates are never sent twice. A file lands in the main library's
existing folder for that date, even a renamed one (`target_dir`), and segment subfolders below the date are kept by
name. Metadata sent is flags, ratings, labels and edits (`struct Meta`). Keywords and IPTC (title, caption, creator,
copyright, location) are **not** sent, yet `forget()` on free drops every `PER_PHOTO` entry, `keywords.json` and
`iptc.json` included. XMP sidecars travel as plain files (`Kind::Xmp`), so a sidecar edited after an earlier send
arrives as `DSC1_1.xmp` (ROADMAP 47).

## 3. Findings

Severity: **P0** loses data or breaks trust in a way the user can't see; **P1** blocks or misleads the job; **P2**
friction; **P3** polish.

| id | sev | problem | evidence | fix | owner |
|---|---|---|---|---|---|
| J8-01 | **P0** | **Keywords and captions typed on the road are deleted when the laptop frees space.** `Meta` carries flags, ratings, labels and edits only. `free` → `forget()` removes every `PER_PHOTO` entry for freed files, `keywords.json` and `iptc.json` included. They survive only inside a raw's XMP sidecar when XMP writing is on; JPEG/HEIC keywords never have one. Nothing warns. | `src/sync.rs` `struct Meta` (~l.158), `push` step 4, `forget` (~l.1541); `src/library.rs:369` `PER_PHOTO`; `src/xmp/mod.rs` header (JPEG skipped) | Send every `PER_PHOTO` map plus edits in `/v2/meta`, built from `PER_PHOTO` so a new kind can't be missed. Until then, `free` refuses to free a file that has local keywords/IPTC the main library didn't confirm. Add a test: keyword on the laptop → push → free → keyword on main. | new (sync) |
| J8-02 | **P0** | **After Stop or a dropped connection the result still says "now has all N of this computer's files".** Cancel breaks the loop and `push` returns `Ok`, and `files = rep.sent.len()` counts only what was handled. The panel then offers to free space as if the job finished. A Wi-Fi drop turns every remaining file into a separate failure (5 s connect timeout each) and the run still ends with "now has all…". | `src/sync.rs` `push` (cancel `break`, `Ok(rep)`); `app/src/sync.rs` `sync_push`; `SyncView.svelte` done block | Return `stopped`/`remaining` in `SyncDone`. Wording: "Stopped: 412 of 1,240 are on Home PC. 828 still to send. [Send the rest]". On "all", only say all when `failed==0 && remaining==0`. After 3 connection failures in a row, stop with "Lost Home PC at file 412. Nothing was lost; send again to finish." | new (sync) + G (copy) |
| J8-03 | **P1** | **The laptop can sleep mid-send, and the user isn't told to plug in or stay awake.** There's no power assertion. Windows on battery sleeps after a few minutes; macOS sleeps when the lid closes. A 38 GB send over Wi-Fi takes ~20–40 minutes or more, and there's no time estimate to plan around. | grep: no `IOPMAssertion`/`SetThreadExecutionState` in `app/src` or `src`; progress line has no rate/ETA | Hold a "prevent idle sleep" assertion while sending (macOS `IOPMAssertionCreateWithName`, Windows `SetThreadExecutionState(ES_CONTINUOUS\|ES_SYSTEM_REQUIRED)`), on both machines while a transfer is active. Show "about 25 min left · 28 MB/s". Hint before sending: "Plug in the laptop; a cable is faster than Wi-Fi." | new (sync), B-platform |
| J8-04 | **P1** | **"Isn't on this network" gives no way forward.** The cases: the main PC asleep, Windows Firewall (no rule is added; a new Wi-Fi defaults to the *Public* profile, which blocks inbound even after "Allow"), the Mac Local Network permission denied, guest/mesh device isolation, or a different network. The copy blames only "running / set as main". Windows-as-main has never been tested with the installed apps (CLAUDE.md: "Mac as main"; ROADMAP l.10). | `SyncView.svelte` "No main library found…", "isn't on this network right now"; `app/src/sync.rs` `sync_push` error; CLAUDE.md Sync section; no `netsh`/firewall rule anywhere | One checklist card when not found: "Same Wi-Fi as Home PC? · Home PC awake with Shotseer in the tray? · Windows: network set to Private, Shotseer allowed in Windows Security › Firewall · Mac: System Settings › Privacy & Security › Local Network › Shotseer on." Add a "Try its address" field *after* pairing too (today it exists only before pairing). Have the installer add an inbound rule for the app on Private networks. On the main machine, show its own address and "Reachable at 192.168.1.20" so the user can type it. | new (sync) + MAC (permission line) + installer |
| J8-05 | **P1** | **Nothing on the road shows what hasn't gone home.** The user can't tell which days have been sent, or how much is waiting, without pressing Send. That press hashes the whole library first. | `SyncView.svelte` travel card (no pending count); `Sidebar.svelte:56` label only | Keep a small "sent to main" record per file (the `Report` already has it; persist it). Show "1,240 shots · 38 GB not yet on Home PC" on the Sync page and as a sidebar badge, plus a quiet "Not yet home" mark on unsent days in the date tree. | new (sync) + G (sidebar label) |
| J8-06 | **P1** | **The freeing choice disappears with an app restart or a new send.** `last_sync` lives only in memory. After a restart, "Free space" errors with "Sync first." (raw toast), and the user has to send again. The "Keep the last N days" option shows the *full* freeable GB, not what that choice frees, and `keep_days` (30) can't be changed anywhere. | `app/src/sync.rs` `sync_free` (`"Sync first."`); `SyncView.svelte` fieldset; `config.rs` `keep_days` default 30, absent from SettingsSheet | Persist the last report, or recompute it with a cheap `/v2/have` pass, and keep "Free space" available ("38 GB of these are safe on Home PC: Free…"). Show the GB per option. Make N editable inline ("Keep the last [30] days"). | new (sync) |
| J8-07 | **P1** | **Flags from the laptop silently overwrite newer culling on the main library, and unflagging doesn't travel.** `apply_meta`: "the travel machine's choice wins". A second send re-sends meta for every file (existed ones included), so marks made at home in between are reverted. Removing a flag or label on the laptop never clears it on main (only present keys are sent). | `src/sync.rs` `Receiver::apply_meta`, `push` step 4 | Send a per-mark change time (or "since last send" deltas) and take the newer change. Send explicit clears. If both changed, keep main's and count the conflicts: "3 photos were marked differently at home; kept Home PC's." | new (sync) |
| J8-08 | **P1** | **Main library's drive unplugged: the laptop user is told about "this computer".** The server's errors ("none of this computer's library folders are available (drive unplugged?)", "this computer's videos library isn't there any more") are relayed as `Home PC (192.168.1.20:47821): none of this computer's…` and shown on the *laptop*, where "this computer" means the laptop. When only Videos is missing, every video file fails one by one and photos still go. The home PC shows nothing (`have` errors emit no event). | `src/sync.rs` `Receiver::open`/`lib` messages, `answer` (`{who}: msg`), `push` step 2 | Server errors carry a code (`library_unavailable{stream, path}`) and the client words them: "Home PC's Videos drive (E:\Videos) isn't plugged in. Photos were sent; 212 videos are waiting here. Plug it in and send again." Main side: toast "Laptop tried to send videos, but E:\Videos isn't plugged in." | new (sync) + G (copy) |
| J8-09 | **P1** | **No way to unpair, replace the laptop, or switch main libraries.** The travel role with a peer only ever shows "Send to X". Picking "Just this computer" keeps the pairing. The main's list has no Remove, so a lost laptop stays trusted forever. Only `peers[0]` is used. | `SyncView.svelte` (no unpair), `sync.svelte.ts setRole`, `app/src/sync.rs` (`peers.first()`) | Travel: "Paired with Home PC · Forget". Main: each travel computer row gets "last sent 3 Dec · Remove", which revokes its secret. Switching role away from Travel asks "Forget Home PC?". | new (sync) |
| J8-10 | **P2** | **The role switch is instant and doesn't say which folders become the main library.** One click marks library folders (`mark_main_libraries`). A missing drive is skipped silently, so a main library can start with no Videos target and nobody knows until a send fails. | `app/src/sync.rs set_sync`; `src/sync.rs mark_main_libraries` | Under "Main library", show "Photos: D:\Photos ✓ · Videos: E:\Videos (not plugged in)". On choosing Main, if any folder is missing: "Videos drive isn't here. Travel computers' videos will wait until it is." | new (sync) |
| J8-11 | **P2** | **Pairing code states aren't shown.** No countdown. After 10 minutes or 5 tries the code stays on screen but no longer works. The laptop's error says "show a new one" without saying where. The manual-address Pair button isn't disabled for an empty code or address. | `SyncView.svelte` code block, manual `<details>`; `src/sync.rs PairWindow::attempt`, pair_start refusal text | Countdown "works for 9:41", then swap to "Code expired: [New code]". Laptop error: "That code didn't work. On Home PC, press Pair a travel computer for a new one." Disable Pair until both fields are valid. | G (copy) + new |
| J8-12 | **P2** | **The main machine is blind during a transfer.** `Receiving` and `Meta` events are dropped, so there's no "Receiving from Laptop: 412 of 1,240" on the main library. There's no warning against quitting the app or sleeping the PC mid-receive. | `sync.svelte.ts onServerEvent` | A small status row on the main machine (sidebar Sync item + Sync page): "Receiving from Laptop… 412 files". Quit asks "Laptop is sending; stop and quit?" (pairs with M3's prevent-exit). | G (label states) + new |
| J8-13 | **P2** | **Synced shots skip the main library's backup and never reach Lightroom.** `Receiver::commit` writes only the library; imports also copy to `import.backup`. Received files aren't added to the LrC catalog, and the user isn't told to Synchronize Folder. | `src/sync.rs Receiver::commit` (no backup); `config.rs` `backup` used by import only | Copy each received file to the backup destination, with the same verify as import. Done toast on main: "1,240 new shots from Laptop in 2026-11-21 Beach… In Lightroom Classic, Synchronize Folder to see them." | new (sync) |
| J8-14 | **P2** | **Renames and segments made on the laptop after a first send don't follow.** Files that already existed on main stay where they are; only new files use the laptop's folder names. Segments are matched by folder *name*, so laptop `01 Ceremony` beside main `01 Getting ready` gives two "01" segments. (ROADMAP l.58 says sync flattens segments; `target_dir` keeps sub-components, so that note looks stale.) | `src/sync.rs target_dir`, `push` (existed files untouched); ROADMAP l.58 | Match segments by number within the matched day. Report renames: "Beach Wedding is called 2026-11-21 Smith Wedding on Home PC" in the done panel. Update the ROADMAP line. | new (sync) |
| J8-15 | **P2** | **XMP sidecar edited after a send lands as `DSC1_1.xmp`, an orphan Lightroom ignores.** It's known (ROADMAP l.47), but it breaks the "edits follow" promise for LrC users. | `src/media.rs Kind::Xmp`; `Receiver::commit` free-name loop | Treat `.xmp` as metadata for its photo: merge into the main's sidecar with the `xmp::` merge rules, never as a new file. | new (sync) |
| J8-16 | **P2** | **Failures can't be acted on.** "3 failed and stay here: a, b, c…" gives no reasons, no full list and no Retry. Free still runs on the rest. | `SyncView.svelte` failed line | "3 didn't go (Home PC's disk is full) · [Show] [Try again]". | G (copy) + new |
| J8-17 | **P3** | **The sync wording varies.** The page is "Main library & travel", the sidebar says "Send to X", the menu "Main Library & Travel…" (M4), and other copy says "open Sync". Raw `ip:port` sits next to names. The hint says "tray" on Windows but nothing about keeping the PC awake. | `SyncView.svelte`, `Sidebar.svelte`, `tray.rs`, `macos.rs` | One name across sidebar, menu, tray and page (G's label-states item). Hide the address behind "Details". Hint: "Keep Home PC on and Shotseer running (it waits in the tray)." | G |
| J8-18 | **P3** | **Photos travel unencrypted.** That's fine at home, but "Enter its address" invites typing a Tailscale or remote IP, and nothing says photos travel in the clear. | `src/sync.rs` header ("Not encrypted"); `SyncView.svelte` manual address | Under manual address: "Use on your home network or a VPN you trust: photos aren't encrypted in transit." Longer term: encrypt with the paired key. | new |

What's good: SPAKE2 pairing, signed calls, content dedupe and "landing in the renamed day folder" are all better than
what Lightroom offers here. The two-step free re-reads each file on main and the local file before deleting, and
refuses on overlapping storage. Never creating a folder on an unplugged mount point is a careful choice too. The
failures are in what the screens say and in the metadata that travels, not in the transfer.

**Compared with others** (from product knowledge; not re-verified on the web for this review):
- *Lightroom Classic*'s travel workflow is "Export as Catalog" on the laptop, then "Import from Another Catalog" at
  home. It's manual, but its dialog shows exactly what changes, with "Changed existing photos: Metadata and develop
  settings only / Nothing". That conflict choice is what J8-07 lacks.
- *Lightroom (cloud)* and *Apple Photos (iCloud)* show a persistent status ("Uploading 1,240 items", Pause, Resume)
  and free local copies themselves ("Optimize Mac Storage"), showing which items are cloud-only. They argue for J8-05
  (pending count) and J8-02 (pause/resume, honest totals).
- *Photo Mechanic* ingests to a primary and a secondary destination with incremental ingest history. That matches
  J8-13: the backup should apply to synced arrivals too.
- *Capture One* moves sessions between machines by copying the session folder. All of its metadata lives in the
  folder, so nothing is lost; Shotseer's per-library JSON should travel just as completely (J8-01).

## 4. Top 3 changes

1. **Send all the metadata, and never free what didn't arrive (J8-01, J8-07).** Build `/v2/meta` from `PER_PHOTO` plus
   edits, keywords and IPTC included, with change times and explicit clears. Make `free` refuse files whose local
   metadata the main library hasn't confirmed. Today a keyword typed on the road is deleted by "Free space".
2. **Make the result honest and resumable (J8-02, J8-06, J8-16).** Use "Stopped: 412 of 1,240 on Home PC · Send the
   rest", stop after repeated connection failures, persist the report so "Free space" survives a restart, and show GB
   per keep option with a Retry for failures. Only say "all" when it's true.
3. **Help the user get connected and stay connected (J8-03, J8-04, J8-08, J8-05).** Keep both machines awake during a
   transfer, show time left, and replace "isn't on this network" with a checklist (same Wi-Fi, PC awake, Windows
   Private network and firewall rule, Mac Local Network). Word the main drive being unplugged from the laptop's side,
   and show "38 GB not yet home" on the road. Test Windows-as-main with the installed apps (ROADMAP l.10).
