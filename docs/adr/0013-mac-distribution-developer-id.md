# 0013. macOS distribution: hardened runtime, notarised later, built by users until then; not sandboxed; Apple silicon only

- Status: accepted; amended 2026-11-27: notarisation later (owner's plan); until then users build their own with
  `./build-mac.sh`; the dormant notarise path switches on when a Developer ID exists
- Date: 2026-11-27

## Context

The Mac review (M1, M27) found the 0.1.5 DMG rejected by Gatekeeper: an *Apple Development* certificate (for the
developer's own devices), no hardened runtime, no secure timestamp, not notarised, DMG unsigned. Since macOS 15
Control-click › Open no longer gets past that; every new user has to find System Settings › Privacy & Security ›
Open Anyway. A stable signature also matters after install: macOS ties privacy grants (Removable Volumes, Local
Network, the firewall's "accept incoming connections") to it.

## Decision

- **`cargo xtask package` on the Mac signs like a notarisable app, whatever certificate it has**: nested executables
  first (`shotseer-cli`, Velopack's `UpdateMac`), then the app, each with `--options runtime` and `--timestamp`
  (no `--deep` for signing); the app with `app/Shotseer.entitlements`; the DMG signed too. `codesign --verify
  --strict` runs on every app it signs; `spctl` on the DMG is printed at the end.
- **Notarisation later; dormant until then.** The owner plans to notarise once there's a Developer ID (Apple
  Developer Program). The code path is ready and switches on by itself: a *Developer ID Application* identity in the
  keychain (picked automatically over a development certificate) and a notarytool keychain profile (`SHOTSEER_NOTARY_PROFILE` or `~/.shotseer-notary`).
  Then the app is notarised and stapled before the DMG is built, the DMG is notarised and stapled, and `vpk pack`
  gets `--notaryProfile` so update packages are notarised too. Without them the build says what's missing.
- **Until then, Mac users build their own copy: `./build-mac.sh`** (stream MACBUILD). It checks the prerequisites
  (Command Line Tools, Xcode's Metal toolchain, Rust, Node + pnpm, CMake) and offers to install what's missing, then
  `cargo xtask mac-install` builds the same bundle as `package_mac` (minus Velopack), signs it inside-out with the
  hardened runtime and installs it in /Applications. A locally built app isn't quarantined, so Gatekeeper never
  blocks it: no Open Anyway. Docker can't do this (it needs the macOS SDK, Apple's Metal compiler and codesign); it
  stays for the Linux UI test and the Linux CLI.
- **A stable local identity for self-built copies.** The first run makes a self-signed code-signing certificate
  "Shotseer Local Build" (10 years, login keychain, trusted for code signing for that user only) and records its
  SHA-1 in `~/.shotseer-signing`, unless that file (or `SHOTSEER_MAC_IDENTITY`) already names one, which is kept.
  Every rebuild signs with it, so the designated requirement (`certificate leaf = H"…"`) and with it the privacy
  grants survive rebuilds. Ad-hoc only as a last resort, with a warning. No secure timestamp: the build works offline.
- **Self-built copies don't take release updates.** `mac-install` bakes `SHOTSEER_SELF_BUILT` into the app: the
  updater never checks the feed (whose official build would replace it) and says "Built from source: update with
  `git pull && ./build-mac.sh`". Components still download at their latest (ADR 0003). It counts as installed in
  Applications, so the login item, Finder service and CLI link work as in a packaged copy.
- **Entitlements: one exception.** `com.apple.security.cs.disable-library-validation`, because ONNX Runtime is a
  downloaded component (PyPI's dylib, not signed by our team): the Mac's AI fallback (`SHOTSEER_EP=onnx`) and the
  face models' runtime (ADR 0006, M7). Nothing else is needed: networking, cards, ImageCaptureCore cameras and child
  processes (ffmpeg) aren't restricted outside the sandbox; WebKit's JIT runs in WebKit's own processes; MLX's Metal
  kernels compile in the system's Metal compiler service. Drop the entitlement if the Mac stops loading ONNX Runtime.
- **Not sandboxed, not on the Mac App Store.** Shotseer reads any mounted volume, runs ffmpeg, serves FTP and HTTP,
  opens ImageCaptureCore sessions and writes sidecars next to photos anywhere; the sandbox would need a security-scoped
  bookmark per library and card, and App Store review would refuse the self-updater.
- **Apple silicon and macOS 14 or later only.** MLX needs Apple silicon and macOS 14; Intel Macs are out for good
  (an Intel build would have no AI and ffmpeg-only video). The DMG is `Shotseer-<ver>-arm64.dmg`, its volume
  "Shotseer (Apple silicon, macOS 14+)", `LSArchitecturePriority = [arm64]`, `LSMinimumSystemVersion` 14.0, and the
  website says "Apple silicon, macOS 14 or later".
- Local symbols are stripped from the two Mac executables in `package_mac` (on 0.1.5's binaries: app 40 → 31 MB, CLI 26 → 21 MB), not in
  the shared release profile, so Windows builds are unchanged.

## Consequences

- Until notarised builds exist, Mac users need the build tools (about 10 GB with Xcode) and one long first build
  (see README "Install on a Mac (build it yourself)" for the measured times); rebuilds are quick. No DMG is offered.
- Once notarised: the DMG opens everywhere, Velopack's updates are notarised too, and the README's build-it-yourself
  section becomes the contributor route. A DMG without notarisation would need System Settings › Privacy & Security
  › Open Anyway (Control-click › Open no longer works since macOS 15).
- Privacy grants (Removable Volumes, Local Network…) are tied to the signing identity, so releases must always be
  signed with the **same long-lived identity** (the Developer ID once it exists), and each self-built Mac keeps its
  own "Shotseer Local Build" certificate. Ad-hoc signing must never be used for releases (each build would look
  like a new app).
- Notarisation adds two uploads (app, DMG) to a release build, a few minutes each.
