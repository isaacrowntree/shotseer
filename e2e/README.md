# UI test

`tests/ui/main.rs` drives the real Shotseer app through a whole session (first run, import, library, culling keys,
loupe, develop, export, crop, video, tidy up, card pulled) with **real input**: trusted clicks and key presses
that go to the focused element as a person's would. One set of named steps runs on three routes (ADR 0012):

```sh
cargo xtask e2e              # this machine: the Windows app (from WSL or Windows) or the macOS app
cargo xtask e2e --linux      # the Linux app in an OrbStack/Docker container (from macOS or Linux)
cargo xtask e2e <card-dir>   # a real card's folder instead of the synthetic one (adds the AI search check)
```

`SHOTSEER_E2E_STEPS=first_run,import_preview,import_run,video cargo xtask e2e --linux` runs only the listed steps (a
step needs the earlier ones it builds on): a cheap loop for one step, e.g. when chasing a flaky one.
`SHOTSEER_E2E_REPEAT=<step>:<n>[,…]` runs those steps `n` times in a row in the same session (`first_run`
starts the app afresh, with no settings, before each repeat: Linux and Windows routes).
`GST_DEBUG` is passed into the Linux container (GStreamer's log, on the test's output).

`cargo xtask e2e` builds the fixture card (`examples/fixture_card.rs`), the CLI and the app, then runs the test.
It never touches your settings, library or cards: everything goes to the fixture folder's `run/` (settings,
libraries, screenshots in `run/shots/`), the app runs with `SHOTSEER_TEST_INSTANCE=1` (no single-instance hand-off
to your own Shotseer, no autostart, links or menus registered, no sync server), it only sees the test card
(`SHOTSEER_CARD_ROOTS`), and it unmounts only the card it mounted.

| | Windows | macOS | Linux |
|---|---|---|---|
| fixture folder | `%TEMP%\shotseer-e2e` | `$TMPDIR/shotseer-e2e` | `$TMPDIR/shotseer-e2e-linux` (mounted at `/e2e`) |
| app | `Shotseer.exe` (release) | `Shotseer` (release, `--features e2e`) | `Shotseer` (release, built in the container) |
| driver | tauri-driver + msedgedriver (matched to WebView2) | the app's test bridge + CGEvent input | tauri-driver + WebKitWebDriver under Xvfb |
| test card | `subst` on a free letter (S:, T:…) | FAT32 disk image at `/Volumes/SONY_E2E` | a folder, renamed away to "pull" it |

## One run at a time

`cargo xtask e2e` takes a lock on `<fixture folder>/.lock` for the whole run (the folder, the card mount, the
WebDriver port and the window can't be shared). A second run, say from another worktree, prints who holds it and
waits. The Windows, macOS and Linux routes have separate folders, so they can run side by side.

## macOS

WKWebView has no WebDriver, so the app is built with the cargo feature `e2e`, which adds a small test bridge
(`app/src/e2e_bridge.rs`): 127.0.0.1 only, a random token per run, started only under `SHOTSEER_TEST_INSTANCE`.
It evaluates JavaScript in the page, takes screenshots of the web view and reports where the window is.

Input is real. Keys are CGEvent key events posted to the Shotseer process only (nothing can be typed into another
app if you switch windows mid-run), and AppKit handles them as it would your keyboard: ⌘Z and ⌘, meet the menu
bar first. Clicks are AppKit mouse events the bridge hands to `NSApp.sendEvent` (the path a click takes after the
window server), so WebKit decides what a click focuses exactly as for yours. Mouse CGEvents sent to a process are
dropped by AppKit, and system-wide ones would move your pointer: `SHOTSEER_E2E_MAC_INPUT=hid` uses them anyway,
for an idle Mac only.

**Accessibility permission**: posting key events needs it for the app you run cargo from. The first run without
it stops with one line naming that app (Terminal, iTerm, Ghostty, VS Code…); allow it in **System Settings ›
Privacy & Security › Accessibility** and run again. The test never tries to get around the permission.

**Leave the Mac unlocked and alone during a run** (about two minutes): the app runs as its own bundle,
`Shotseer-e2e.app` (`io.github.shotseer.e2e`), opened through LaunchServices so it can become the active app, and
keys only reach the active app. A locked screen or another app taking the front makes the test stop and say so.
The bundle is signed with the identity in `~/.shotseer-signing` when there is one (as `package` does), so a privacy
grant sticks across builds. The test stops the app it opened however it ends (and, first, any leftover instance of
that bundle path, nothing else). The test card appears in `/Volumes` (not in Finder's sidebar: it's attached with
`-nobrowse`). The run never touches the local network (no Local Network prompt): the app keeps Bonjour, sync and
pairing off under test and the run fails if its log shows any use. `cargo xtask package` refuses a binary built
with the bridge.

## Linux (OrbStack or Docker)

`cargo xtask e2e --linux` builds the image in `e2e/linux/Dockerfile` (Debian, WebKitGTK 4.1, Xvfb,
WebKitWebDriver, tauri-driver; once, about 2 GB), then runs `cargo xtask e2e` inside it with the repository at
`/src`. The container builds into its own target folder (a Docker volume per checkout, `shotseer-e2e-target-<hash of its path>`, plus
`shotseer-e2e-cargo` for downloads), never the host's `target/`. The frontend comes from the host's `app/dist`
(`cargo xtask ui` runs first). Screenshots land in `$TMPDIR/shotseer-e2e-linux/run/shots`.
The app runs with `WEBKIT_GST_DISABLE_GL_SINK=1`: on Mesa's software GL, GStreamer 1.26's decoder now and then
can't map a frame from the GL buffer pool and a clip fails on its first frame (WebKit bug 309438, gone with
GStreamer 1.28). The player falls back to the preview stream then (the `video` step checks that separately).
`docker volume ls -q -f name=shotseer-e2e-target- | xargs docker volume rm` (and `shotseer-e2e-cargo`) frees the build space.

## Windows (from WSL)

As before: `%TEMP%\shotseer-e2e` gets `Shotseer.exe`, `shotseer-cli.exe`, `drivers/` (tauri-driver.exe and the
msedgedriver that matches the installed WebView2) and `card/`. WSL needs mirrored networking (tauri-driver listens on
127.0.0.1:4444 on the Windows side).

## Writing steps

A step is an `async fn(c: &mut Ctx)` in its area's file (`tests/ui/<area>.rs`: onboard, import, library, develop,
media, marks, ai, selection, tether, look, data, card), added to that file's `steps` list; `ui()` in `tests/ui/main.rs`
runs the areas in order (a new area is one line there). Use only `Session`:

- input: `click(css)`, `double_click(css)`, `click_with("Shift", css)` (also `"Mod"`), `press("p")`, `press("Mod+z")` (Ctrl, or ⌘ on macOS),
  `press_on(css, "ArrowRight")` (focus, then the key), `drag(css, (0.5, 0.5), (24.0, 0.0))`, `hover(css, (0.5, 0.5))`;
- getting there: `open(path, "grid" | "loupe" | "edit")` is the deep link `shotseer://open?path=…&view=…`
  (a file's day, the photo in the loupe, the photo in Edit; a folder's day with "grid") and returns once that
  screen is up. A step starts by going straight to what it tests (`open_last_day`, `open_photo_day`,
  `open_tile(k, view)`, `lib_file(name)` in `tests/ui/main.rs`); it doesn't click through the Library, day cards
  and tiles to get there, and doesn't put the screen back for the next step. Click your way somewhere only
  when the way there is what the step tests (the Library page, a day card, D, Enter);
- queries: `js("return …")`, `wait_js(expr, secs, |v| …)`, `shot(name)`, `axe("#main")` (axe-core from
  `app/frontend/node_modules`, offline);
- paths: `s.app(&["Photos"])` is a run-folder path as the app sees it; `s.run()` the same folder here.

Never dispatch synthetic key events: they can't reproduce focus bugs. A step that reproduces an open bug runs as
`xfail!(c, "R13", step, recover)`; once it passes, the run fails until the fix removes the mark.

Steps wait on conditions (`wait_js`), never on fixed sleeps. Test hooks the app honours (only for tests):
`SHOTSEER_TEST_NETWORK=1` lets a test instance use the local network (off by default), `SHOTSEER_TEST_CULL_DELAY_MS=<ms>` slows each photo's analysis (to act
mid-analysis, R9), `SHOTSEER_TEST_TETHER=<port>:<user>:<password>` (with `SHOTSEER_TEST_INSTANCE`) gives tethering FTP on
loopback, without USB, whenever the Settings switch turns tethering on (the tether steps switch it on and off again, so
the rest of the run isn't tethered): the hook's port (`0`: one the OS picks; the tether bar shows it) while the
settings keep the default port, its login while the settings have no password, and "New" password gives the hook's
password; a port or password typed in Settings is used as typed (`tether_live_login`).
