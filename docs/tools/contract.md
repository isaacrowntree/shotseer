# Tool contract, version 1

How Shotseer (or any front end, or an agent) drives an external tool such as clean-backdrop, focalcut or
color-grade-ai. ADR 0021 is the reason. A tool that follows this contract stays a standalone program: the contract adds
two subcommands and changes nothing else.

## 1. `describe`

```
<tool> describe --json
```

Prints one JSON object and exits 0. No network, no model loading, under a second.

```json
{
  "contract": 1,
  "id": "clean-backdrop",
  "name": "Clean backdrop",
  "version": "1.4.0",
  "summary": "Removes shadows, seams and marks from studio backdrops while keeping the subject.",
  "homepage": "https://github.com/isaacrowntree/clean-backdrop",
  "licence": "MIT",
  "inputs": { "kinds": ["photo"], "formats": ["jpg", "jpeg", "png", "tif", "tiff"], "min": 1, "max": null },
  "outputs": { "kind": "photo", "suffix": "_clean", "format": "same" },
  "params": {
    "type": "object",
    "properties": {
      "lift":    { "type": "integer", "title": "Shadow lift", "minimum": 0, "maximum": 100, "default": 70, "unit": "%" },
      "texture": { "type": "integer", "title": "Texture smoothing", "minimum": 0, "maximum": 100, "default": 50, "unit": "%" },
      "floor":   { "type": "boolean", "title": "Keep real floors", "default": true }
    },
    "x-order": ["lift", "texture", "floor"]
  },
  "presets": [ { "name": "Seamless paper", "params": { "lift": 80, "texture": 60, "floor": false } } ],
  "preview": { "supported": true, "max_edge": 1600 },
  "hardware": { "uses": ["cuda", "mps", "coreml", "cpu"], "available": ["mps", "cpu"], "note": "" },
  "models": [ { "name": "birefnet-portrait", "bytes": 973000000, "present": false } ]
}
```

- `params` is JSON Schema (draft 2020-12), limited to object/integer/number/boolean/string/enum so a front end can
  draw it: integer/number with `minimum`/`maximum` → slider; boolean → switch; `enum` → choice; string → text. `title`
  is the label; optional `description` is the help; `unit` and `x-order` are display hints.
- `hardware.available` is what works on this machine now; when it's empty the tool says why in `note` ("needs an
  NVIDIA GPU with CUDA, or Apple silicon").
- `models[].present: false` means the first `run` downloads it; `prepare` (below) does it ahead of time.

## 2. `run`

```
<tool> run --json [--params FILE] [--preview] [--out DIR] INPUT...
```

- `--params` is a JSON object valid against `params`; missing keys take their defaults.
- Outputs are **new files**. Never write over an input. Default location: next to the input, named
  `<stem><suffix>.<ext>`; with `--out`, in that folder. An existing output gets ` (2)`, ` (3)`… rather than being
  replaced.
- Inputs may be photos or clips (`inputs.kinds`); outputs needn't be photos (`outputs.kind`: `clip` for clips,
  `file` for anything else, such as an editor timeline or a `.cube` LUT, with its extension in `outputs.format`).
- `--preview` writes a smaller output (long edge `preview.max_edge`) to a temporary location for a before/after
  view; the result names it.
- Keep metadata: EXIF, XMP and ICC profile copied from the input. Add `xmp:CreatorTool` = `<id> <version>` and the
  parameters in a `shotseer:Tool` property so the edit can be traced. A clip keeps its container's metadata and
  names the tool and parameters in its `comment` tag; a file that has no metadata of its own (a timeline, a .cube)
  is traced by the front end's record instead.

stdout is **JSON lines**, one event per line, flushed as written. Anything for humans goes to stderr.

```json
{"event":"start","total":12}
{"event":"progress","input":"/a/IMG_1.jpg","done":3,"total":12,"stage":"segmenting"}
{"event":"result","input":"/a/IMG_1.jpg","output":"/a/IMG_1_clean.jpg","ms":1840}
{"event":"error","input":"/a/IMG_7.jpg","message":"not a photo this tool can read","code":"unsupported"}
{"event":"end","ok":11,"failed":1}
```

- One `result` or `error` per input, in any order. An `error` for one input doesn't stop the rest.
- **Several inputs, one output** (a timeline of clips, a reel): one `result` whose `inputs` lists every input it
  was made from, `input` being the first of them. It covers each of them; `end.ok` counts inputs, not results.
- **One input, several outputs** (per-subject clips): one `result` whose `outputs` lists every file, `output` being
  the first. A front end that only reads `input` and `output` still sees a valid result.
- `result.kind` (`photo`, `clip`, `file`, `folder`) says what the output is when a parameter changes it from
  `describe`'s `outputs.kind` (a tool that makes a timeline or clips by a `make` choice).

```json
{"event":"result","input":"/a/C0001.MP4","inputs":["/a/C0001.MP4","/a/C0004.MP4"],"output":"/a/C0001_selects.xml","kind":"file","ms":140}
{"event":"result","input":"/a/C0002.MP4","output":"/a/C0002_subject01.mp4","outputs":["/a/C0002_subject01.mp4","/a/C0002_subject02.mp4"],"kind":"clip","ms":9100}
```
- Exit codes: `0` every input succeeded; `1` some failed (see `error` events); `2` bad arguments or params;
  `3` can't run on this machine (missing hardware or model, with an `error` event saying why); `130` cancelled.
- **Cancel:** SIGINT/SIGTERM on macOS and Linux, Ctrl-Break (CTRL_BREAK_EVENT) on Windows. The tool finishes or drops
  the current file (no partial output left behind: write to a temp name, then rename) and emits `end`.

## 3. `prepare` (optional)

```
<tool> prepare --json
```

Downloads models and warms caches; emits `progress` events with `bytes`/`total_bytes`, then `end`. Lets the front
end show a download with sizes instead of a slow first run.

## 4. Installing a tool

Shotseer installs tools as components. Python tools run through a `uv` component (one static binary that brings
its own Python), installed from a pinned git revision or a package version:
`uv tool install --python 3.12 git+https://github.com/isaacrowntree/clean-backdrop@<rev>`. A tool may instead ship a
single binary per platform. Either way it lives in Shotseer's components folder, versioned and replaced atomically
like every other component; the user never sets up Python.

## 5. Conformance

`shotseer tools check <tool>` (and the same test in a tool's own CI) runs `describe`, validates it against
`docs/tools/describe.schema.json`, runs `run --json --preview` on a bundled sample (a JPEG photo, or for a tool that
takes clips a 2 s MP4 made with ffmpeg), checks the event stream (every input covered once, counting `inputs`), the
exit code, that the input is unchanged and that metadata was copied (JPEG outputs), then cancels a second run and
checks nothing partial is left.

Shotseer's side: `src/tools/check.rs` (the steps above, each reported with what it saw), `src/tools/schema.rs`
(the schema subset it validates), and `shotseer tools fake` (a hidden command: a tool that follows this contract,
used by `tests/tools.rs` and the UI test; `SHOTSEER_FAKE_TOOL=slow=<ms>,nohw,leave-partial,no-metadata,bad-describe,
overwrite` makes it slow or break one rule, and the check must catch each; `timeline` and `split` make it a clip
tool with one output for all its inputs, or several outputs per input).

Optional additions a front end may use and others ignore (§6): `preview.format` (the preview's file type),
`hardware.selected` (the device a run will use), `result.device`/`result.width`/`result.height`, `start.device`,
and (2026-11-29) `result.inputs`, `result.outputs` and `result.kind` (§2).

## 6. Versioning

`contract` is an integer. Additions that old front ends can ignore keep the number; anything else raises it, and
Shotseer says "this tool needs a newer Shotseer" (or the reverse) instead of guessing.
