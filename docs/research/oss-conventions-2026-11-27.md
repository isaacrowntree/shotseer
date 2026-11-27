# Open-source conventions audit (2026-11-27)

Stream OSS checked siftshot's project files against the usual open-source conventions before the repository
goes public. It covers the repository (part 1) and the installed program's layout on each platform (part 2).
**Status** is one of: ok (already right), fixed (on branch `stream-OSS`), owner (needs the owner's decision),
follow-up (another stream's code, listed for them).

## Part 1: repository

### Licence and metadata

| Convention (source) | Status | Notes |
|---|---|---|
| LICENSE is the verbatim MIT text with year and holder ([OSI MIT](https://opensource.org/license/mit), [choosealicense](https://choosealicense.com/licenses/mit/)) | ok | `Copyright (c) 2026 Isaac Rowntree`. |
| `license`, `repository`, `homepage`, `authors`, `edition` set once in `[workspace.package]` and inherited ([Cargo: workspace.package](https://doc.rust-lang.org/cargo/reference/workspaces.html#the-package-table)) | fixed | Only `version` was shared; `xtask` and `siftshot-e2e` had no licence, the app no repository. All four crates now inherit. |
| `publish` set deliberately ([Cargo: publish](https://doc.rust-lang.org/cargo/reference/manifest.html#the-publish-field)) | fixed | **Decision: nothing goes to crates.io.** The library is the app's engine rather than a stable API, it pins pre-release crates (`specta =2.0.0-rc.28`), and the app needs a built frontend. `publish = false` on all four crates; `cargo install --git …` still works. So no docs.rs metadata. Revisit if the CLI should be on crates.io (`cargo install siftshot`); that needs `specta` off a pre-release pin first. |
| `rust-version` / pinned toolchain ([Cargo: rust-version](https://doc.rust-lang.org/cargo/reference/rust-version.html)) | ok (decided) | **No `rust-toolchain.toml` and no MSRV.** CI uses `dtolnay/rust-toolchain@stable`, ADR 0001 is "always the latest", and edition 2024 with let-chains already needs a recent compiler. A pin would need weekly bumps to stay in step with CI; an MSRV would be a promise nobody tests. CONTRIBUTING now says "latest stable". |
| `description`, `keywords`, `categories`, `readme` | ok | On the root crate; harmless while unpublished. |
| SPDX headers / [REUSE](https://reuse.software/spec/) | ok (decided) | Not worth it: one licence for the whole tree, declared in LICENSE, Cargo metadata and package.json. REUSE would put a header on ~250 files for no change in rights. The third-party texts are in THIRD_PARTY_NOTICES.md. |
| package.json `private`/`license` ([npm: license](https://docs.npmjs.com/cli/v10/configuring-npm/package-json#license)) | fixed | `private: true` was there; `"license": "MIT"` added. Its `version` (0.1.0) is unused by anything; left alone. |
| App copyright string (Tauri `bundle.copyright` → `NSHumanReadableCopyright`) | fixed | Was "MIT licensed"; now "Copyright © 2026 Isaac Rowntree and contributors. MIT licensed." |

### Third-party notices

| Convention | Status | Notes |
|---|---|---|
| Binaries carry their dependencies' licence notices (the MIT, BSD, Apache-2.0 §4, ISC, Unicode, Zlib conditions) | fixed | Nothing shipped them before. **`THIRD_PARTY_NOTICES.md`** (generated) has the component table, all 543 crates and 22 npm packages with licences, and 280 distinct licence texts, each naming the packages that carry it. `cargo xtask package` now copies `LICENSE` and the notices into the Windows pack folder (beside `Siftshot.exe`) and into `Siftshot.app/Contents/Resources`. |
| Generated, committed, checked for staleness like the other generated files | fixed | `cargo xtask notices` (xtask/src/oss.rs) writes it from `cargo metadata` and `app/frontend/node_modules`. `cargo xtask check` and CI's `licenses` job fail when it's stale. **Tool choice:** no cargo-about. cargo metadata already has every licence expression and source folder, and the generator is ~300 lines with no new tool to install. cargo-about would add a tool, an `about.toml` plus a Handlebars template, and clarifications for crates without licence files. cargo-deny enforces the policy (below). |
| Scope | fixed | Rust: crates reachable through normal (not dev or build) dependencies from `siftshot` and `siftshot-app`, for `aarch64-apple-darwin` and both Windows x64 toolchains. Linux isn't distributed. npm: the frontend's `dependencies` plus Svelte (its runtime is compiled into the bundle), with everything they depend on. For dual-licensed packages it takes the MIT text, else Apache-2.0. `-sys` crates are searched three folders deep for vendored licences (mlx-c, aws-lc, ring's BoringSSL). If a package ships no text, the standard MIT text with its authors, or the Apache-2.0 text, is used. |
| A licences page for people | fixed | **`site/licenses.html`** (generated with the notices), linked from the site footer. In the app, a named hunk in Settings gives the licence and where the notices are (below). A clickable "Acknowledgements" link needs a command that opens a URL: follow-up for the app stream. |
| Packages with no licence text and no standard to fall back on | owner (low) | `Inflector` (BSD-2-Clause), `alloc-stdlib` 0.2/0.3 (BSD-3-Clause) and `selectors` (MPL-2.0) ship no licence file. The notices point to their crates.io pages. BSD asks for the copyright line, which those crates don't give; asking upstream for a file is the clean fix. |

Components that are downloaded or built in, with their licences (also in the `COMPONENTS` list in xtask/src/oss.rs):

| Component | Licence | Risk |
|---|---|---|
| ffmpeg (Windows), BtbN `lgpl` variant | LGPL-2.1+ | Low. It's downloaded from BtbN on request and run as a separate process: siftshot doesn't link or redistribute it, so the LGPL's source-offer obligations belong to BtbN, the distributor. If siftshot ever **bundles** ffmpeg in an installer, it must keep the LGPL build, ship it as separate DLLs/EXEs, include the LGPL text, and offer the corresponding source (a link to the exact ffmpeg tag and BtbN build script is enough with a written offer). |
| ffmpeg (macOS), osxexperts.net | **GPL** (`--enable-gpl`, libx264, libx265) | **Owner decision.** Running it as a separate program from an MIT app is fine (an aggregate, not a derived work). But the site says its builds are "for educational purposes only", publishes no source offer, and its 9.1 build links source for `release/6.1`. For a product that tells users to install it, a source with clear terms is better: Martin Riedl's signed macOS builds (ffmpeg.martin-riedl.de, GPL with source), or Homebrew's `ffmpeg` when present (PATH already wins on Windows; do the same on macOS). README, CLAUDE.md and the notices now say GPL instead of implying LGPL. |
| NVIDIA CUDA / cuDNN / cuBLAS wheels from PyPI | NVIDIA proprietary (the PyPI pages show no licence field) | **Owner decision.** Siftshot downloads them onto the user's PC: no redistribution by siftshot, but the user never sees NVIDIA's terms. Suggest one line in the components sheet: "includes NVIDIA CUDA libraries under NVIDIA's licence (link)". Never bundle them. |
| ONNX Runtime (onnxruntime-gpu / -directml) | MIT | ok. |
| SigLIP 2 weights | Apache-2.0 (google/siglip2-base-patch16-512 model card) | ok. The `onnx-community` ONNX export states **no licence** of its own. It's a conversion of an Apache-2.0 model, so Apache-2.0 applies, but there's no statement to point to. Low risk; exporting our own (models/export_siglip.py already does) removes it. |
| `models/tags.f32` (built in) | Apache-2.0 (derived from SigLIP 2's text encoder) | ok; attributed in the notices. |
| YuNet | MIT (opencv_zoo folder licence) | ok. |
| MediaPipe Face Mesh V2 / Blendshape V2 | Apache-2.0 per Google's model cards | **Owner decision (provenance).** They're downloaded from `fernandotonon/QtMeshEditor-models`, a third party's ONNX conversion whose model card names no licence or origin for these two files. The Apache-2.0 terms come from Google's cards (as mirrored by `litert-community/MediaPipe-FaceLandmarker`), not from the repo we download. Better: convert Google's own `face_landmarker.task` (tflite) to ONNX ourselves and host it with its licence and the conversion script, or get the QtMeshEditor author to add a licence and source line. |
| MLX (mlx-sys, built in) | MIT (Apple; mlx-c "ml-explore") | ok; mlx-c's text is in the notices. MLX itself is fetched by mlx-sys's CMake at build time, so its LICENSE isn't in the crate: the component row names it. |
| Velopack (crate + Update.exe/UpdateMac added by vpk) | MIT | ok. The crate ships no licence file; the standard MIT text is used. |
| WebView2Loader.dll (Windows, when the toolchain emits it) | Microsoft WebView2 SDK licence (redistributable) | ok as a redistributable; listed. |
| Rust crates: MPL-2.0 (cssparser, selectors, dtoa-short, option-ext, webdriver in e2e) | file-level copyleft | ok: used unmodified, source on crates.io (the notices say so). |
| `mach-sys`: `GPL-3.0 OR Apache-2.0` | dual | ok: Apache-2.0 chosen (cargo-deny accepts it; it warns that the `GPL-3.0` identifier is deprecated). |
| `webpki-roots`: CDLA-Permissive-2.0 | data licence | ok, allowed explicitly. |

**Lensfun (stream LENS asks: ship or download the database?)** Lensfun's library is LGPL-3.0 and its database
(`data/db/*.xml`) is CC BY-SA 3.0 (lensfun README).
- *Code*: don't link liblensfun. Read the XML with siftshot's own Rust parser, implementing the published model
  maths (as CONTRIBUTING says: facts, not someone's implementation). Then no LGPL obligations arise at all.
  Linking LGPL-3 C++ statically into a Rust binary would mean shipping relinkable objects.
- *Downloading the database* as a component (ADR 0003 pattern) is the cleaner fit. Siftshot doesn't redistribute
  it, it stays current ("always the latest"), and the only duty is good-practice attribution (credit it in the
  components sheet and the notices). The catch is integrity: GitHub raw files have no published checksums, so
  fetch a pinned commit's archive (GitHub's archive for a commit SHA) or lensfun's versioned database tarballs, and
  verify a SHA-256 you record.
- *Shipping it* in the installers is allowed but carries duties. Keep it as **separate data files** (never
  `include_bytes!` into the MIT binary), with CC BY-SA 3.0 attribution, a licence link and a "changes" note in
  THIRD_PARTY_NOTICES (add it to `COMPONENTS`). Any adapted form siftshot generates from it (a converted or trimmed
  database) must itself be released under CC BY-SA 3.0. That's fine for a data file, but it can't be relicensed MIT.
- Sony maker-note lens corrections: reading the values out of a user's file is fine. Learn the layout from public
  documentation and samples, never by copying ExifTool's (GPL/Artistic) or LibRaw's (LGPL/CDDL) code.
- Recommendation: download, parse in Rust, attribute; ship only if offline-first matters more than freshness.

### Policy enforcement: cargo-deny

| Convention ([cargo-deny](https://embarkstudios.github.io/cargo-deny/)) | Status | Notes |
|---|---|---|
| Licence allow-list | fixed | `deny.toml`: MIT, MIT-0, Apache-2.0 (+LLVM exception), BSD-2/3, ISC, Zlib, 0BSD, CC0, Unlicense, Unicode-3.0, CDLA-Permissive-2.0, MPL-2.0, IJG. No GPL/AGPL/SSPL/non-commercial (matches CONTRIBUTING). Passes. |
| Advisories | fixed, with 3 justified ignores | `RUSTSEC-2026-0194` / `-0195` (quick-xml 0.37 DoS) come through `little_exif`, which siftshot only uses to **write** EXIF into JPEGs it just encoded (`src/develop.rs`). No untrusted XML reaches it, and little_exif 0.6.23 (latest) still needs ^0.37. `RUSTSEC-2026-0543`: **chrono is unmaintained** (no fix; jiff or time recommended), a direct dependency used widely. **Follow-up**: plan a chrono → jiff move; drop the quick-xml ignores when little_exif updates. |
| Bans, sources | fixed | Wildcard versions denied; only crates.io allowed (no git dependencies today). Duplicate versions allowed (Tauri and the windows crates bring many). |
| Wired into `cargo xtask check` and CI | fixed | `check` runs `cargo deny check` when cargo-deny is installed (else prints how to get it) plus the notices check; CI's new `licenses` job always runs both. |

### Dependabot

| Convention | Status | Notes |
|---|---|---|
| Config covers cargo, npm (app/frontend), github-actions, weekly, grouped minor/patch | ok, small fix | Actions updates are now grouped too (one PR instead of one per action). |
| Open PRs | noted, not merged | 10 open: #1 to #4 bump `actions/setup-node` 4→7, `checkout` 4→7, `pnpm/action-setup` 4→6, `upload-pages-artifact` 3→5. #5 svelte patch. #6 walkdir patch. #7 `fast_image_resize` 5→6, #8 `mdns-sd` 0.13→0.22, #9 `sha2` 0.10→0.11, #10 `jpeg-encoder` 0.6→0.7 (majors: code changes possible). **Each now also needs `cargo xtask notices` committed** (CI's licenses job fails otherwise): the cost of committing generated notices. |

### Community files

| Convention ([GitHub community health files](https://docs.github.com/en/communities/setting-up-your-project-for-healthy-contributions)) | Status | Notes |
|---|---|---|
| Code of conduct | **owner's choice: none** | The owner decided against a code of conduct. None exists, and nothing links to one. |
| Issue templates as issue forms ([syntax](https://docs.github.com/en/communities/using-templates-to-encourage-useful-issues-and-pull-requests/syntax-for-issue-forms)) | fixed | `bug_report.md` / `feature_request.md` became `.yml` forms (required fields, OS dropdown, log block). `config.yml` already turned blank issues off and routes security reports privately. |
| PR template | ok | Own words, checks, one change per PR. |
| CODEOWNERS | fixed | `* @isaacrowntree`. |
| FUNDING | not added | Only if the owner wants it. |
| SUPPORT.md | fixed | Where to ask, what to include, security route. |
| SECURITY.md with a real private route ([private vulnerability reporting](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/configuring-private-vulnerability-reporting-for-a-repository)) | **owner (at go-public)** | The link is right, but private vulnerability reporting **isn't available while the repository is private** (the API returns 404). Turn it on (Settings › Code security) the moment it's public. SECURITY.md now says what to do if the form isn't offered. |
| CONTRIBUTING | ok, small fix | Now names the licence policy (`deny.toml`, `cargo xtask notices`) and "latest stable" Rust. |

### Changelog and versions

| Convention | Status | Notes |
|---|---|---|
| [Keep a Changelog 1.1](https://keepachangelog.com/en/1.1.0/) | fixed | `## [Unreleased]`, `## [0.1.5] - 2026-11-21` (ISO date, hyphen), `### Added/Changed` sections, link references at the end. 0.1.0 to 0.1.4 are one `[0.1.4]` entry (they weren't kept apart). |
| [SemVer](https://semver.org/) and one version source | ok | One version in the root `[workspace.package]`, read by lib, CLI, app, installers and the release workflow (which refuses a tag that doesn't match). |
| Release tags | **owner** | There are no tags yet; the changelog links expect `v0.1.5`. Tag the commit 0.1.5 was cut from (or let the first public release be the first tag). |

### Editor and git hygiene

| Convention | Status | Notes |
|---|---|---|
| [.editorconfig](https://editorconfig.org/) | fixed | UTF-8, LF, final newline, 4-space Rust (140 columns like rustfmt.toml), 2-space web/YAML. |
| .gitattributes ([gitattributes](https://git-scm.com/docs/gitattributes), [linguist overrides](https://github.com/github-linguist/linguist/blob/main/docs/overrides.md)) | fixed | `* text=auto eol=lf`: files are embedded (`include_str!("eject.ps1")`) or compared byte for byte by the generated-file checks, so a Windows CRLF checkout mustn't change them. PowerShell reads LF scripts, so `.ps1` stays LF; `.bat`/`.cmd` would be CRLF. Binary assets marked. `linguist-generated` on bindings.ts, docs/cli, site/cli.html, shortcuts.html, licenses.html, the notices and lockfiles; research scripts are `linguist-documentation`. All tracked files were already LF, so no renormalisation was needed. |
| .gitignore | fixed | Added OS/editor litter (`.DS_Store`, `Thumbs.db`, `.idea/`, `.vscode/`, `*.swp`) and local secrets (`.env*`, `.envrc`, `*.local.md`, `.claude/settings.local.json`). `CLAUDE.local.md` was already ignored and **has never been committed**. |
| No secrets or machine paths in the tree | ok (tree) / **owner (history)** | Scanned every tracked file for `/Users/`, `C:\Users`, `/home/`, private IPs, e-mail addresses, keys and tokens. The current tree is clean: only placeholders like `192.168.1.20`, and one code comment, `"Studio MacBook Pro", "STUDIO-PC"` in `src/config.rs:171` (follow-up: neutral example names). **History is not clean:** older commits (before 0bc0a8a "scrubbed personal details") contain LAN addresses (`192.168.4.x`) and `/Users/…` paths, and 5 commits (e.g. f9e63eb, b0f6c18 on main) are authored with a personal address rather than the GitHub noreply address. Making the repo public publishes all of it. Options: `git filter-repo` (rewrite addresses/paths and `--mailmap` the author) then force-push, or publish a fresh squashed history. Set `user.email` to the noreply address for this repo either way. |

### CI

| Convention ([Actions security hardening](https://docs.github.com/en/actions/security-for-github-actions/security-guides/security-hardening-for-github-actions)) | Status | Notes |
|---|---|---|
| Builds and tests on the claimed OSes | ok | windows-latest, macos-latest (Apple silicon), ubuntu-22.04; app clippy on each. |
| Least-privilege `permissions:` | fixed | ci.yml now declares `contents: read` (the repo default is already read). pages.yml was already scoped. |
| Pinned actions | ok (decided) | Pinned to major tags, kept current by Dependabot. SHA pinning is stricter for third-party actions (`dtolnay`, `Swatinem`, `pnpm`, `taiki-e`, `anchore`). It's an owner choice at go-public; Dependabot updates SHAs as well. |
| Caching | ok | `Swatinem/rust-cache`, pnpm store via setup-node. |
| Concurrency | fixed | A new push cancels the PR run it supersedes. |
| Licence job | fixed | `cargo deny check` + `cargo xtask notices --check`. |
| Release workflow | fixed (can't run yet) | **`.github/workflows/release.yml`**: tag `v*` (must equal the workspace version) → `cargo xtask package` on windows-latest and macos-latest → `SHA256SUMS.txt`, an SPDX SBOM (anchore/sbom-action, from the lockfiles), build-provenance attestations (only on a public repo) → a **draft** GitHub Release with the changelog section as notes. Nothing is published until someone presses Publish. Signing: the macOS certificate comes from `MAC_CERTIFICATE_P12`/`MAC_CERTIFICATE_PASSWORD` into a throwaway keychain (password masked, file deleted); without them it's ad hoc. Windows isn't signed. Manual runs build packages only. **Untested**: it needs a public repo or Actions minutes, and it assumes `cargo xtask package` works on a fresh runner (vpk via `dotnet tool install -g vpk`, tauri-cli, uv for dmgbuild). Expect a first-run fix or two. |

### README and docs

| Convention | Status | Notes |
|---|---|---|
| Install section and platform support statement | fixed | Windows 10/11 x64 (per-user installer), macOS 14+ Apple silicon (DMG), Linux CLI/library only; Intel Macs and Windows on Arm not built. |
| Build from source | fixed | `cargo install --path . --locked` for the CLI, `cargo xtask app` for the app. |
| Licence section | fixed | Points to THIRD_PARTY_NOTICES and the licences page; component licences corrected (macOS ffmpeg is GPL; NVIDIA libraries named). |
| Screenshot path | ok | `site/img/library.webp` exists. |
| Relative links in every `*.md` resolve | ok | Checked all tracked Markdown (except the generated notices): 0 broken. |
| Badges | ok | Licence, CI, website. The CI badge shows nothing to the public until the repo is public. |

### Crate structure

| Convention | Status | Notes |
|---|---|---|
| lib + bin in one package (`src/lib.rs` + `src/main.rs`, bin `siftshot`) | ok | Standard layout. The app's binary is `Siftshot` (package `siftshot-app`): documented case clash handled by renaming the CLI to `siftshot-cli` in installers. |
| `examples/`, `tests/` at the root; e2e and xtask as unpublished members | ok | `default-members = ["."]` keeps `cargo test` light. |

## Part 2: installed program layout

| Item | What siftshot does | Platform guidance | Status / owner |
|---|---|---|---|
| Windows install folder | Velopack per-user, `%LOCALAPPDATA%\SiftshotApp` (`current\`, `Update.exe`) | Per-user apps belong under `%LOCALAPPDATA%\Programs` ([FOLDERID_UserProgramFiles](https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid)); Velopack's fixed default is `%LOCALAPPDATA%\<packId>` | ok: Velopack's convention, and the `SiftshotApp` id avoids the data folder. Not worth fighting. |
| Windows data | `%LOCALAPPDATA%\siftshot\components`, `\models` | Machine-specific data → Local AppData | ok. |
| Windows settings and device id | `dirs::config_dir()` = **`%APPDATA%\siftshot`** (Roaming): `settings.json` (library paths, **sync peers and their pairing tokens**) and `device-id` | Roaming AppData follows a user between domain PCs: paths, secrets and a per-computer id shouldn't roam | **follow-up (library stream)**: `device-id` and peer tokens to `%LOCALAPPDATA%` (or all settings; ADR 0001 says no migration). CLAUDE.md says "data dir `%LOCALAPPDATA%\siftshot`", which hides this. |
| Windows caches | `dirs::cache_dir()` = `%LOCALAPPDATA%` → `%LOCALAPPDATA%\siftshot\thumbs`, `storyboards`, `cull-v4.json` | Windows has no separate cache root; a `cache\` subfolder is conventional | follow-up (low): put caches under `%LOCALAPPDATA%\siftshot\cache` so "clear cache" can't touch components. |
| Windows CLI name | `siftshot-cli.exe` on PATH (case clash with `Siftshot.exe`) | — | owner (low): docs and examples say `siftshot`; on Windows it's `siftshot-cli`. A `siftshot.cmd` shim in a separate `bin\` folder on PATH would give one name on both systems. |
| WebView2 profile | `%LOCALAPPDATA%\io.github.siftshot` (from the bundle identifier) | — | ok, documented. |
| macOS bundle | `Siftshot.app`: `Contents/MacOS/{Siftshot, siftshot-cli, mlx.metallib → ../Resources}`, `Resources/{mlx.metallib, Siftshot.icns, LICENSE, THIRD_PARTY_NOTICES.md}` | [Bundle structure](https://developer.apple.com/documentation/bundleresources/placing_content_in_a_bundle): executables (incl. helper tools) in `MacOS/`, data in `Resources/` | ok (now with the licence files). |
| macOS bundle id | `io.github.siftshot` | Reverse-DNS of a domain you control ([CFBundleIdentifier](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleidentifier)). `io.github.siftshot` implies the GitHub account `siftshot`, which the project doesn't own | **owner → stream MAC**: `io.github.isaacrowntree.siftshot` or `com.isaacrowntree.siftshot` if it'll ever change. Changing it resets privacy permissions, the WebView2 profile folder on Windows and the update identity, so decide before the first public release or never. |
| macOS settings, data | `~/Library/Application Support/siftshot/` (settings.json, device-id, components, models) | [File System Programming Guide](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/MacOSXDirectories/MacOSXDirectories.html): Application Support, a folder named for the bundle id or app | ok. The bundle id would be the stricter choice: stream MAC. |
| macOS caches | `~/Library/Caches/siftshot/` | Caches, subfolder by bundle id | ok (same note). |
| macOS logs | none written (stderr only) | `~/Library/Logs/<app>` or unified logging (`os_log`) | follow-up (stream MAC): with an app that runs in the menu bar, a log file is what users can attach to a bug report. |
| macOS CLI install | Siftshot › Install Command Line Tool: admin `ln -sf` into `/usr/local/bin/siftshot` | Same as VS Code's `code`; on Apple silicon Homebrew uses `/opt/homebrew/bin`, but `/usr/local/bin` is on the default PATH | ok. |
| macOS minimum | 14.0 (`tauri.macos.conf.json`, `MACOSX_DEPLOYMENT_TARGET`) | — | ok, matches README. |
| Linux | `dirs`: `~/.config/siftshot` (settings), `~/.local/share/siftshot` (components, models), `~/.cache/siftshot` | [XDG Base Directory](https://specifications.freedesktop.org/basedir-spec/latest/) | ok. Logs would go to `$XDG_STATE_HOME/siftshot` when there are any. No packaged app, so no `.desktop` file or icons yet (follow-up when Linux ships). |

## Named hunks outside stream OSS's files

- `xtask/src/main.rs` (Stream T's file): `mod oss;`, the `notices` task line in the help comment (help now
  shows 10 lines: `.take(10)`), `Some("notices") => …`, `oss::check()?;` in `check()`, and
  `oss::ship(…)?;` in `package_windows` and `package_mac`. Everything else is in `xtask/src/oss.rs`;
  `serde_json` added to `xtask/Cargo.toml`.
- `app/frontend/src/components/SettingsSheet.svelte`: one display-only hint (`#set-licences`) under the settings
  path naming the licence and where the notices are.
