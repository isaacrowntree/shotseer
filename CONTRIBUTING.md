# Contributing to siftshot

Contributions are welcome: bug reports, cards and files that siftshot gets wrong, and pull requests alike.

## What I promise you

- **A reply within a week.** If a PR needs changes, you'll hear what they are in one message, not one at a time
  over months. If I go quiet, ping the PR.
- **A decision, not a limbo.** If something isn't going to be merged, I'll say so and why, while the branch is
  still fresh in your head.
- **Credit.** Merged work is credited in `CHANGELOG.md` under your GitHub handle.
- **Small PRs get taken over, not bounced.** If a change is nearly right and I have the context to finish it, I'll
  finish it and merge rather than send you round again.

## Before you open a PR

- **One change per PR.** A bugfix and a feature in one branch is two PRs.
- **Run the checks.** `cargo xtask check` (formatting, clippy, svelte-check and every test) must pass; CI runs the
  same on Windows, macOS and Linux.
- **Add a test for behaviour you change.** Anything that touches the import path needs one: siftshot moves and
  copies people's only copies of their photos. `src/testkit.rs` builds synthetic cards (real TIFF/JPEG/EXIF
  structures, RAWs with embedded previews, real clips), so tests need no media, network or GPU.
- **New or updated dependencies** must be under a licence in `deny.toml`'s allow-list (`cargo deny check`);
  then run `cargo xtask notices` and commit `THIRD_PARTY_NOTICES.md` and `site/licenses.html` (CI checks both).
- **Change Rust, not the generated files.** `app/frontend/src/lib/bindings.ts` (commands, events, types;
  tauri-specta), `docs/cli/` and `site/cli.html` (clap) are written by the tests (`cargo xtask gen`); CI fails
  if they drift. They never conflict in a merge: `.gitattributes` keeps your branch's copy (the
  `siftshot-generated` driver, set up in git's config by any `cargo xtask` run), so after merging run
  `cargo xtask gen` (it also rewrites the shortcuts page and the notices) and commit the result.
- **Commands and UI steps are listed per module.** A new Tauri command goes in its module's `<module>_commands!`
  list (a test fails on one that's missing); a new UI test step in its area's `steps` (`e2e/tests/ui/<area>.rs`).
- **Develop maths lives twice**: `src/develop/mod.rs` (exports) and `app/frontend/src/lib/gldevelop.ts` (the WebGL
  preview). Change both; the UI test checks they match.
- **Describe it in your own words.** A couple of honest sentences about what broke and what you did beats a
  generated summary. Use whatever tools you like to write the code; make sure the description is something you
  could defend out loud.

## Development setup

```sh
git clone https://github.com/isaacrowntree/siftshot
cd siftshot
cargo test                 # the library and CLI: no webview needed
cargo xtask check          # everything CI runs
cargo xtask app            # the desktop app for this OS
```

You need Rust (the latest stable: there's no pinned toolchain or MSRV, matching CI and
[ADR 0001](docs/adr/0001-always-latest-degrade-not-compat.md)) and Node 22 with pnpm for the frontend. The app needs the platform webview (WebView2 on
Windows, WKWebView on macOS, WebKitGTK 4.1 on Linux); macOS builds need Xcode with its Metal toolchain (MLX).

On a Mac, `./build-mac.sh --check` checks (and offers to install) everything the Mac build needs: the Command Line
Tools, Xcode's Metal toolchain, Rust, the Tauri CLI, Node + pnpm and CMake. `./build-mac.sh --no-install` then builds
and signs `target/release/bundle/macos/Siftshot.app` without touching /Applications; plain `./build-mac.sh`
installs it. It signs with your `~/.siftshot-signing` identity (made on the first run as "Siftshot Local Build"),
so macOS's privacy prompts don't come back after each rebuild. A copy built this way never offers release updates.
Docker can't build the Mac app (it needs the macOS SDK, the Metal compiler and codesign); it's only for the Linux UI
test and CLI.
[CLAUDE.md](CLAUDE.md) is the full map of the code, tasks and packaging, for people and coding agents alike.

## Design rules worth knowing first

- **The card is read-only** and **library data is never discarded.** Anything that could lose a photo needs a
  test that proves it can't.
- **Always the latest, degrade instead** ([ADR 0001](docs/adr/0001-always-latest-degrade-not-compat.md)): no
  migrations or shims for old formats; a missing dependency switches its feature off and the rest keeps working.
- **Windows and macOS are equals**, each native: a feature on one belongs on the other.
- Decisions and their reasons are in [docs/adr](docs/adr/README.md); read the index before changing installers,
  updates, components or AI.

## Licence

siftshot is dual-licensed under MIT OR Apache-2.0. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in siftshot by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

Please don't paste code from a source with an incompatible licence; in particular, nothing under a
non-commercial or source-available licence can go into siftshot, however small. That includes model weights
siftshot downloads (InsightFace models, for example, are non-commercial and are deliberately not used). Facts
about a file format are fine; someone else's implementation of them is not.
