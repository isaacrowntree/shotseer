# 0014. On the Mac, Apple's decoders come first: native 4:2:2 HEVC playback, AVFoundation clip frames, ImageIO for HEIF

- Status: accepted
- Date: 2026-11-27

## Context

Three things were slow or missing on the Mac, each with an Apple framework that does it in hardware
([measurements](../research/apple-silicon.md)):

- Sony's 10-bit 4:2:2 HEVC clips always went through the ffmpeg 720p live preview because Chromium refuses them.
  WKWebView on Apple silicon says "probably" to the Rext `codecs=` string and plays 4K 4:2:2 (with Sony's LPCM
  audio), seeking in ~200 ms.
- Clip thumbnails took ~2.3 s each through ffmpeg in software on a 4K 4:2:2 clip; 573 ms with
  `-hwaccel videotoolbox`; **85 ms** with `AVAssetImageGenerator`, which needs no ffmpeg at all.
- HEIF stills (Sony `.HIF`, iPhone `.HEIC`) weren't decoded anywhere (HEVC bytes went to the JPEG decoder).

## Decision

On macOS, `src/apple/` routes come first and the portable route stays as the fallback (ADR 0001: degrade, don't fail):

| What | Mac route | Fallback |
|---|---|---|
| 4:2:2 HEVC playback | `video::codec_mime` gives Rext `hvc1.4.10.L153.B0`, the player plays the original | `canPlayType` "" or a decode error → ffmpeg live preview (as on Windows) |
| Clip first frame | `apple::avframe` (AVFoundation) | ffmpeg `video::frame`, then the card's THMBNL JPEG |
| HEIF / HEIC / HIF | `apple::imageio` (ImageIO, sRGB, file orientation) | Windows: none yet; the tile says so (`preview::undecodable`) |

`SIFTSHOT_APPLE=0` switches all of them off. Windows is unchanged (a WIC/libheif decoder for HEIF there is open work
for stream H).

## Consequences

- Two decode paths for clips' first frames and for HEIF; colour comes out as sRGB from Core Graphics, which may
  differ slightly from ffmpeg's Rec.709 → RGB conversion. Thumbnails are previews, so acceptable; develop and export
  of HEIF use the same ImageIO pixels.
- The `v4f` video-thumbnail cache key (`app/src/thumbs.rs`) still names ffmpeg; cached frames from before stay valid.
- Still to check with real media (owner): a real A7 V clip in the installed app, a real `.HIF`, and a base M1.
