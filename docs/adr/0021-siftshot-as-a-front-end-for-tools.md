# 0021. Siftshot as the desktop front end for the owner's other tools, and publishing to Nexxara

Date: 2026-11-28 · Status: accepted (owner's direction, 2026-11-28)

## Context

The owner has several working tools, each with its own CLI and agent skill: clean-backdrop (studio backdrop
clean-up, better than anything on the market), color-grade-ai (.cube LUTs for Resolve/Premiere), focalcut (cut event
video by subject, timelines, recap reels), shutterdrop (phone as a wireless tethered camera), deflicker-runner (LED
flicker in video; not finished), and Nexxara (event media platform: editions, galleries, watermarks, access codes,
downloads and tips). The owner's direction: Siftshot brings them together as the desktop front end that calls out to
them, and the tools become more useful and pluggable because of it. ADR 0019 said "plugins: not now"; this ADR
replaces that line for out-of-process tools. In-process plugins and docking stay out.

## Decision

**1. Tools are separate programs behind one contract, not in-process plugins.** Each tool stays a standalone
repository with its own CLI, web UI or skill, usable without Siftshot. Siftshot talks to it only through:
- `<tool> describe --json`: name, version, what it takes (photos, clips, a folder), parameters as a JSON schema with
  ranges and defaults, what it writes, and what hardware it can use (CUDA, Metal/Core ML, CPU).
- `<tool> run --json --params <file> <inputs…>`: progress, results and errors as JSON lines on stdout; exit codes
  documented; cancel by signal; outputs written as new files next to the input (never over an original), named in
  the result.
Siftshot builds the tool's panel from the schema (sliders, toggles, presets), shows before/after in the loupe, runs
the tool over a selection with progress and cancel, adds the outputs to the library stacked with their original
(ADR 0019 stacks), and records which tool and parameters made each one. The same contract is the agent route: a
tool's CLI is already agent-native, and `siftshot tools run <tool> --json` wraps it with the selection.

**2. Tools install as Siftshot components.** They use the existing components system (downloaded, versioned,
"prefer latest and degrade gracefully", Python packages resolved with markers), so a user never sets up Python by
hand. A tool that can't run on this machine (say CUDA-only) shows why and what would make it run.

**3. Publishing to Nexxara.** "Publish to Nexxara" sends picks (or a selection) to an edition through Nexxara's
existing presigned upload and confirm endpoints, with resume, a per-file result and a CLI route
(`siftshot publish nexxara --edition … --json`). Siftshot sends what it already knows (capture time with offset,
keywords, people names the user chose to share, quality and faces) so Nexxara can skip re-analysing those with
Workers AI. Watermarking, access codes, downloads and tips stay on Nexxara's side. Live publishing during tethering
(photos on the gallery the same night) is a follow-on. Sign-in uses a device token from Nexxara; secrets live in the
OS keychain.

**4. What comes in directly instead of as a tool:** shutterdrop's receiver protocol (Bonjour + three HTTP endpoints)
becomes a tether source inside Siftshot next to FTP and USB, so the shutterdrop phone apps tether straight into a
Siftshot library. Small protocol, already the same job as tethering.

## Consequences

- Each tool gains `describe` and `run --json`; that change lives in the tool's own repository and makes it pluggable
  into anything, not only Siftshot.
- clean-backdrop needs an Apple-silicon route (Core ML or MPS for segmentation; its shadow lift and frequency
  separation are plain maths) to run on a Mac; a Rust port of the maths is an option later if speed calls for it.
- color-grade-ai fits within ADR 0019 only as a handoff: Siftshot makes a .cube (match a clip to another, fix a
  clip) for the editor, and may preview a conversion LUT on log clips; it does not grade photos.
- deflicker-runner joins when it is finished.
- Plan items: stream TOOLS (contract, components, panel from schema, stacked outputs, CLI), stream PUBLISH (Nexxara),
  shutterdrop tether source in C2's follow-on.

## Addendum: live publishing while tethering (2026-11-29, stream LIVEPUB)

**Decision.** While a tether session runs (FTP, USB or Phone) and live publishing is switched on for a gallery, each
frame the importer files is considered for that gallery (`publish::live`). By default **only the frames the
photographer picks go** (`Which::Picks`); the other choice is **picks plus every frame the cull calls nothing on**
(no misfire, softness, closed eyes or missed focus) **and that isn't rejected** (`Which::Passing`). A reject never
goes; a frame queued but not yet sent that is rejected or un-picked goes back to waiting; a pick always goes, even
over the cull's call.

**Why picks by default.** A live gallery is seen by clients and guests the same night, and Nexxara has no "unpublish"
in contract v1: whatever goes stays until someone deletes it there. "Everything not rejected" would publish every
frame the moment it lands, before anyone could reject it (frames arrive unmarked), so a blink or a misfire would be
public first. The cull is good at blur and misfires but it is a suggestion (D3), never a mark, and it can't judge an
unflattering expression or a private moment. Picking is one key (P) in the loupe or grid, already how the
photographer marks keepers while tethering, so the safe default costs one keystroke per frame. "Passing" is there for
volume shoots where speed matters more, chosen explicitly, and it still never sends a reject.

**How it reuses the publish path.** One resumable `Job` per session (saved beside the settings, its id in
`publish-live.json` so a restart mid-shoot carries on; frames waiting for a pick are kept in the job's `held` list),
the same `gather` (send-as and the metadata ticked in the Publish sheet; People's names only when ticked there, off by
default), the same idempotency keys, retries with backoff and `Fatal` errors. Pausing tether pauses sending (an upload
under way is cancelled and stays queued); failures (offline, the site busy) are tried again after a wait that grows
from 15 s to 5 min, or as soon as anything new happens; signed out, no access or a full quota stop sending and say
why. Stopping tether finishes what's queued in the background; anything unsent stays in the job for the Publish
sheet's Resume or `publish nexxara upload --resume`. Waiting frames are let go at the end of the session (publish
them from the day later). It never writes the library.

**Nexxara side.** The PUBLISH plan note said live publishing "needs a small Nexxara API addition for the metadata".
That addition is the supplied `metadata` on `confirm-upload` (capture time with offset, keywords, people, quality,
faces) plus `contentHash` idempotency, built in stream PUBLISH and already on Nexxara's main (merge `2f87cac`). Live
publishing needs nothing more: a frame is an ordinary upload. Not added (possible later, additive to contract v1):
a segment → collection mapping (`collectionId` exists), and a delete/unpublish route for a frame un-picked after it
went.

**UI and CLI.** The tether bar's "Publish live…" (gallery, which frames, what's shared, each frame's state: waiting,
held, queued, sending, sent, failed with the reason; Try failed again). CLI `siftshot publish nexxara live --edition
ID [--which picks|passing] [--send …] [--share-names …] [--source …] [--dry-run] [--yes] --json`: tethers as `tether`
does; `--dry-run` checks the sign-in and gallery and receives nothing; without a terminal it needs `--yes`.
