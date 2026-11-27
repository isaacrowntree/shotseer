# 0013. macOS distribution: Developer ID, hardened runtime, notarised; not sandboxed; Apple silicon only

- Status: accepted (notarisation waits for the owner's Developer ID certificate)
- Date: 2026-11-27

## Context

The Mac review (M1, M27) found the 0.1.5 DMG rejected by Gatekeeper: an *Apple Development* certificate (for the
developer's own devices), no hardened runtime, no secure timestamp, not notarised, DMG unsigned. Since macOS 15
Control-click › Open no longer gets past that; every new user has to find System Settings › Privacy & Security ›
Open Anyway. A stable signature also matters after install: macOS ties privacy grants (Removable Volumes, Local
Network, the firewall's "accept incoming connections") to it.

## Decision

- **`cargo xtask package` on the Mac signs like a notarisable app, whatever certificate it has**: nested executables
  first (`siftshot-cli`, Velopack's `UpdateMac`), then the app, each with `--options runtime` and `--timestamp`
  (no `--deep` for signing); the app with `app/Siftshot.entitlements`; the DMG signed too. `codesign --verify
  --strict` runs on every app it signs; `spctl` on the DMG is printed at the end.
- **Notarise when it can**: a *Developer ID Application* identity in the keychain (picked automatically over a
  development certificate) and a notarytool keychain profile (`SIFTSHOT_NOTARY_PROFILE` or `~/.siftshot-notary`).
  Then the app is notarised and stapled before the DMG is built, the DMG is notarised and stapled, and `vpk pack`
  gets `--notaryProfile` so update packages are notarised too. Without them the build says what's missing.
- **Entitlements: one exception.** `com.apple.security.cs.disable-library-validation`, because ONNX Runtime is a
  downloaded component (PyPI's dylib, not signed by our team): the Mac's AI fallback (`SIFTSHOT_EP=onnx`) and the
  face models' runtime (ADR 0006, M7). Nothing else is needed: networking, cards, ImageCaptureCore cameras and child
  processes (ffmpeg) aren't restricted outside the sandbox; WebKit's JIT runs in WebKit's own processes; MLX's Metal
  kernels compile in the system's Metal compiler service. Drop the entitlement if the Mac stops loading ONNX Runtime.
- **Not sandboxed, not on the Mac App Store.** Siftshot reads any mounted volume, runs ffmpeg, serves FTP and HTTP,
  opens ImageCaptureCore sessions and writes sidecars next to photos anywhere; the sandbox would need a security-scoped
  bookmark per library and card, and App Store review would refuse the self-updater.
- **Apple silicon and macOS 14 or later only.** MLX needs Apple silicon and macOS 14; Intel Macs are out for good
  (an Intel build would have no AI and ffmpeg-only video). The DMG is `Siftshot-<ver>-arm64.dmg`, its volume
  "Siftshot (Apple silicon, macOS 14+)", `LSArchitecturePriority = [arm64]`, `LSMinimumSystemVersion` 14.0, and the
  website says "Apple silicon, macOS 14 or later".
- Local symbols are stripped from the two Mac executables in `package_mac` (on 0.1.5's binaries: app 40 → 31 MB, CLI 26 → 21 MB), not in
  the shared release profile, so Windows builds are unchanged.

## Consequences

- Needs the paid Apple Developer Program for the Developer ID certificate and notarisation (owner action). Until
  then the pipeline is exercised up to signing with the Apple Development certificate; Gatekeeper rejects it on
  other Macs and the README keeps the "Open Anyway" steps.
- Notarisation adds two uploads (app, DMG) to a release build, a few minutes each.
- Privacy grants survive updates once the Developer ID signature is in place (same team, same identifier).
