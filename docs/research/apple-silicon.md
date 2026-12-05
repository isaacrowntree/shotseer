# Apple silicon: what the Mac does better (measured)

Stream MAC, 2026-11-27, on the owner's MacBook Pro (Apple M3 Pro, 36 GB, macOS 27.2.1). Every row is measured on
synthetic media made on this Mac (no real cards, clips or libraries were read); each "decision" points at the ADR
that records it. Scripts are in `examples/` or quoted below so the numbers can be re-run after an OS or chip change.

## 1. Sony 10-bit 4:2:2 HEVC in WKWebView (review §3, M-items "native playback")

Test clips: `testsrc2` 3840×2160 25 fps, 10 s, `libx265 -pix_fmt yuv422p10le -tag:v hvc1` (profile Rext, level
5.0), plus the same video with AAC, 16-bit LPCM in MP4 (`ipcm`, as Sony writes) and 24-bit LPCM in MOV. A small
Swift harness (`WKWebView` in an offscreen window, `mediaTypesRequiringUserActionForPlayback = []`) loads each into
`<video>`, plays 2 s, seeks to 7.3 s and draws the frame into a canvas.

| Check | Result |
|---|---|
| `canPlayType('video/mp4; codecs="hvc1.4.10.L153.B0"')` (Rext 4:2:2 10-bit) | **"probably"** (also hvc1.2.4 / hvc1.1.6 / avc1) |
| VideoToolbox hardware HEVC decode (`VTIsHardwareDecodeSupported`) | true |
| 4:2:2 10-bit 4K, no audio | plays: loaded 135 ms, `currentTime` 1.94 s after 2 s, seek 287 ms, real frame (luma 0–255) |
| … with AAC | plays, 1 audio track, seek 205 ms |
| … with 16-bit LPCM in MP4 (Sony's audio) | plays, 1 audio track, seek 217 ms |
| … with 24-bit LPCM in MOV | plays, 1 audio track, seek 212 ms |
| 4:2:0 10-bit 4K (for comparison) | loaded 22 ms, seek 138 ms |

Chromium / WebView2 says "no" to the same type (CLAUDE.md), so Windows keeps the 720p ffmpeg preview.

**Decision** ([ADR 0014](../adr/0014-mac-native-video-and-imageio.md)): on macOS `video::probe` gives 4:2:2 HEVC the
Rext `codecs=` string, so the player plays the original at full resolution (no ffmpeg process, instant seek
within the file). Fallback chain unchanged and still tested by the UI: `canPlayType` "" or a decode error →
the ffmpeg live preview. `SHOTSEER_APPLE=0` restores the preview route on a Mac. Still to confirm by the owner: a
real A7 V clip in the installed app, and a base M1 (its media engine is older than the M3 Pro's).

## 2. Clip thumbnails: AVFoundation vs ffmpeg (review §3 "VideoToolbox frames")

Five 3 s 4K 10-bit 4:2:2 HEVC clips (`noise` on `testsrc2`, ~400 Mb/s: a worst case for the decoder), first frame
at ≤ 512 px, 4 passes over the 5 clips (n = 20), files in the page cache.

| Route | Median | Min | Max |
|---|---|---|---|
| ffmpeg 9.0.2 (the component), software decode, as `video::frame` does today | 2268 ms | 2189 ms | 6140 ms |
| same ffmpeg with `-hwaccel videotoolbox` | 573 ms | 553 ms | 639 ms |
| **`AVAssetImageGenerator`** (`maximumSize` 512, exact first frame, track transform) | **85 ms** | 82 ms | 374 ms |

**Decision** (ADR 0014): `preview::decode` asks `apple::avframe::first_frame` first on a Mac, then ffmpeg, then the
card's THMBNL JPEG. AVFoundation also needs no ffmpeg, so a fresh Mac shows clip thumbnails before any component is
installed. `SHOTSEER_APPLE=0` switches it off (tested: `tests/apple_fallback.rs`).

## 3. HEIF / HEIC / Sony HIF through ImageIO (M6)

Before: `media.rs` classifies `.hif/.heif/.heic` as `Kind::Jpeg` and `preview::decode` handed their HEVC bytes to the
JPEG decoder: no thumbnail, no culling, no AI, silently. Now on a Mac `apple::imageio::decode`
(`CGImageSourceCreateThumbnailAtIndex`, from the full image, colour-managed into sRGB through a `CGBitmapContext`,
orientation from the file) serves every route (`decode`, `decode_from`, `decode_at_least`, `decode_unoriented`).
Tests (`src/apple/tests.rs`) make HEICs on the fly with `sips -s format heic`. On Windows there's no decoder yet:
`preview::undecodable` gives the plain sentence the thumbnail server shows on the tile instead of a blank.

## 4. MLX SigLIP: the 136 MB metallib, JIT kernels, throughput

The 0.1.5 bundle is 200 MB: `Resources/mlx.metallib` 136 MB (every MLX kernel for every dtype and shape class),
`Shotseer` 40 MB, `shotseer-cli` 26 MB (it links MLX too, for `shotseer index/search`), `UpdateMac` 7.7 MB. The
Windows package is ~31 MB with everything heavy downloaded as components (ADR 0003).

mlx-sys 0.7 has a `metal-jit` feature (CMake `MLX_METAL_JIT=ON`): the metallib keeps a few kernels and MLX compiles
the rest from source the first time a kernel is used, through Metal (whose shader cache keeps them across runs).
`examples/mlxbench.rs` loads the SigLIP 2 vision weights, times the first and second inference in a fresh process
and images/s per batch size, and writes the embedding of a fixed input. Both builds release, same weights. The
Mac was heavily loaded by other builds during the runs (load average 25–100), so absolute images/s are lower than
ADR 0004's 22.3; the runs below were interleaved so the comparison holds.

| | Full metallib (0.1.5 route) | JIT kernels |
|---|---|---|
| metallib | 136 MB (xz: 9.5 MB) | **1.5 MB** |
| First inference, first run ever (cold caches) | 554 ms | 1208 ms (kernels compiled once) |
| First inference, next runs (Metal cache warm) | 61 ms | 55 ms |
| Images/s, batch 1 / 4 / 8 / 16 / 32 (quiet machine) | 21.3 / 22.2 / 22.0 / 22.2 / 22.2 | 17.2 / 18.7 / 19.0 / 19.1 / 18.7 (loaded) |
| Images/s, interleaved, batch 8 / 16 (both loaded) | 18.1, 17.6 / 17.9, 17.7 | 17.2, 17.5 / 17.8, 17.8 |
| Embedding vs the other build | | cosine 1.000000 |

Throughput tuning: batch size makes no difference from 4 up (the GPU is busy either way); weights are already fp16
(bf16 isn't faster on M3's GPU for these matmuls). The rest of the gap to Python MLX's 24.5/s is graph compilation
(`mx.compile`), and decode overlap is already done (`ml::embed::prepare` runs on the CPU while the GPU infers).

**Decision** ([ADR 0015](../adr/0015-mlx-jit-kernels.md)): ship the JIT build. The app loses 134 MB, the only cost
is ~0.65 s once on the first AI run after install, and nothing version-locked to the linked MLX has to be
downloaded separately (a metallib component would have to match the exact MLX in each app build).

Built and signed end to end with `cargo xtask package` (Apple Development certificate, so not notarised):

| | 0.1.5 | This branch (measured) |
|---|---|---|
| `Resources/mlx.metallib` | 136 MB | 1.5 MB |
| `MacOS/Shotseer` | 40 MB | 36 MB (`strip -x`; more code, MLX JIT kernel sources inside) |
| `MacOS/shotseer-cli` | 26 MB | 26 MB |
| `MacOS/UpdateMac` | 7.7 MB | 7.7 MB |
| **Installed app** | **200 MB** | **68 MB** |
| DMG download | | 26 MB (`Shotseer-0.1.5-arm64.dmg`) |
| Velopack full update package | | 28 MB (Windows: ~31 MB) |

Still bigger than Windows' 31 MB because the CLI is a second executable with MLX linked in (on Windows ONNX Runtime
is a downloaded DLL both share). Folding the CLI into the app binary (one executable, CLI mode by argv[0]) would
save ~25 MB more; not done (the app and CLI have separate `main`s and dependency sets).

## 5. Card detection: DiskArbitration vs the poll

The card watcher's 2 s sleep became `apple::volumes::wait`, woken by DiskArbitration's disk appeared / disappeared /
description-changed (mount, unmount) callbacks; the 2 s timeout stays as the poll, and `SHOTSEER_APPLE=0` or a
failed `DASessionCreate` leaves only the poll.
