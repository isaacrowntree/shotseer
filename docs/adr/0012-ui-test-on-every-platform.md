# 0012. The UI test runs on Windows, macOS and Linux with real input

Accepted, 2026-11-27

## Context

The UI test (`e2e/tests/ui.rs`) drove only the Windows app, through tauri-driver and msedgedriver, and pressed keys
by calling `document.dispatchEvent(new KeyboardEvent(…))`. Those events are untrusted, aimed at `document` and
skip focus, so they could not reproduce the review's focus and key bugs (R10–R13). Half of those bugs are
macOS-specific (WebKit doesn't focus a clicked button; ⌘ shortcuts pass through the menu bar first), and macOS
had no UI test at all: tauri-driver has no macOS support because WKWebView has no WebDriver.

Options for macOS:
- **A WebDriver for Tauri on macOS.** The one we know of is CrabNebula's (a hosted service that needs an account
  key). A paid service would be a dependency of every test run, offline runs included, so we didn't adopt it.
- **Appium's Mac2 driver** (XCUITest over Accessibility). It clicks real controls but cannot run JavaScript in the
  page, so it can't answer the questions the steps ask ("is the tile flagged?").
- **A small test bridge in the app plus OS-level input.** What we chose.

## Decision

One suite of named steps, one driver abstraction (`e2e/src/lib.rs`, `Session`), three routes:

| | Windows (from WSL) | macOS | Linux |
|---|---|---|---|
| queries, screenshots | WebDriver (tauri-driver + msedgedriver) | the app's test bridge | WebDriver (tauri-driver + WebKitWebDriver) |
| input | WebDriver actions | CGEvent keys posted to the app's process; clicks as AppKit events through `NSApp.sendEvent` | WebDriver actions |
| card | `subst` drive letter | FAT32 disk image at `/Volumes/SONY_E2E` | a folder |
| run by | `cargo xtask e2e` | `cargo xtask e2e` | `cargo xtask e2e --linux` (OrbStack/Docker container, Xvfb) |

- **The bridge** (`app/src/e2e_bridge.rs`) exists only with the cargo feature `e2e`, which `cargo xtask e2e` turns
  on for macOS and nothing else does. It starts only under `SIFTSHOT_TEST_INSTANCE` with a random token of at
  least 32 characters from the test, listens on 127.0.0.1 on a random port, and requires the token and a
  127.0.0.1 `Host` on every request. It evaluates JavaScript in the page (`eval` plus an answer the page posts
  back), takes screenshots with WKWebView's `takeSnapshot` (no screen-recording permission), and reports the
  window's position. It never sends input. `cargo xtask package` refuses any binary containing the bridge's
  marker string (tested in xtask).
- **Input on macOS** is real. Keys are CGEvents posted with `CGEventPostToPid` to Siftshot's process, so AppKit
  handles them like typing (menu key equivalents such as ⌘Z first, then the key window), and a keystroke can
  never land in another app if the owner switches windows during a run. Clicks are AppKit mouse events the
  bridge hands to `NSApp.sendEvent`, the path a click takes after the window server, so WebKit treats them as a
  person's (trusted events; it focuses, or doesn't, as it decides). Mouse CGEvents posted to a process are
  dropped by AppKit (tested), and system-wide ones would move the owner's pointer and click whatever is on
  top, so they are only an opt-in (`SIFTSHOT_E2E_MAC_INPUT=hid`) for an idle Mac. Posting key events needs the
  Accessibility permission for the app the test runs from; the test checks `AXIsProcessTrusted` and names that
  app when it's missing. We never work around TCC.
- **The macOS app runs as its own bundle**, `Siftshot-e2e.app` (`io.github.siftshot.e2e`, never the real app's
  id), opened through LaunchServices (`open -n --env …`): macOS lets only an app opened that way, or by the user,
  become the active app, and keys go to the active app's window. It's signed with the same local identity as
  `package` (`~/.siftshot-signing`), so any privacy grant sticks across test builds. The Mac must be unlocked and
  left alone during a run; the test says so when the window can't become active. The test stops the app it
  opened (TERM, wait, KILL) however it ends, and first stops stale instances of that bundle path only.
- **No local network under test**: with `SIFTSHOT_TEST_INSTANCE`, Bonjour, the sync server and finding or pairing
  with peers are off (unless `SIFTSHOT_TEST_NETWORK=1`) and the tether receiver listens on loopback, so a run never
  raises macOS's Local Network prompt. The app logs every use (`siftshot: local network: …`) and the macOS route
  fails if its log has one.
- **Isolation**: every route writes only under its fixture folder (`run/`: settings, libraries, screenshots, and
  on macOS/Linux `HOME` for the data and cache folders), runs the app with `SIFTSHOT_TEST_INSTANCE=1`, sees only
  the test card (`SIFTSHOT_CARD_ROOTS`), and unmounts only the card it mounted. `cargo xtask e2e` holds a lock
  per fixture folder, so runs from parallel worktrees queue instead of colliding.
- **Known bugs** are steps under `xfail!(ctx, "R13", step, recover)`: they must fail until the fix lands. A marked
  step that passes fails the run, so the fixing stream removes the mark in the same change.

## Consequences

The same steps prove a fix on all three platforms, and the macOS-only focus and menu bugs can be reproduced
automatically. The cost: a test-only module in the app (feature-gated, refused at packaging), an Accessibility
grant on each Mac that runs the test, a Mac that stays unlocked and untouched during a run, a Linux container image (built once, about 2 GB), and a few step details
that differ per platform by nature (Ctrl+drag means right-drag on macOS, so the straighten gesture stays a
synthetic event). The Windows route is unchanged apart from the shared steps.
