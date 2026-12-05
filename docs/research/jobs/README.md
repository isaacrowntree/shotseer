# User jobs review, 2026-11-27 (14 jobs, 243 findings)

The owner's bar: **the UI stands on its own and satisfies every user job**: a first-time user can do each job end to
end without docs, can tell what happened, and can recover. One reviewer per job walked it through the code at
`92063b1` and the Linux UI test's screenshots (the Mac was locked; nothing was run). Each file has the job's
expected steps, a walkthrough, a findings table (id, severity, evidence, fix, owning stream) and its top 3 changes.

| # | Job | File | Findings | Worst |
|---|---|---|---|---|
| 1 | Get started | [01-get-started.md](01-get-started.md) | 14 | No first-run flow; Windows default library is all of Pictures; downloads block importing |
| 2 | Offload a card safely | [02-offload-card.md](02-offload-card.md) | 19 | **Card B (or a pulled card) can read "Safe to format"**; unknown files invisible; Import never returns |
| 3 | Cull a shoot | [03-cull.md](03-cull.md) | 21 | Bursts regroup under you; picks hide behind the shown frame; bulk undo one-at-a-time |
| 4 | Find a photo later | [04-find.md](04-find.md) | 18 | Search ignores what users typed; offline thumbnails likely blank (400/480 key) |
| 5 | Edit and share | [05-edit-export.md](05-edit-export.md) | 19 | **Export of a crop comes out half size**; RAW+JPEG crops never reach Lightroom; no share path |
| 6 | Lightroom handoff | [06-lightroom.md](06-lightroom.md) | 12 | One-way and invisible; never reads Lightroom's marks; silent failures; can overwrite catalog-only edits |
| 7 | Tethered shooting | [07-tether.md](07-tether.md) | 18 | Credentials need a restart (lockout); "Waiting" forever with no diagnosis; Sony/Canon/Fuji USB looks connected |
| 8 | Travel and sync | [08-travel-sync.md](08-travel-sync.md) | 18 | **Freeing travel copies deletes keywords/captions**; "all sent" after a stopped send |
| 9 | Tidy and reclaim space | [09-tidy.md](09-tidy.md) | 16 | **Originals on other drives deleted, backup skipped, unsaid**; Undo unreachable and overwrites the LR catalog |
| 10 | Organise | [10-organise.md](10-organise.md) | 22 | No day rename (Finder renames orphan marks/edits); LR catalog never set |
| 11 | Video clips | [11-video.md](11-video.md) | 15 | Clip marks never leave shotseer; no ffprobe → nothing plays; proxies/LRF skipped yet "safe" |
| 12 | Keep it healthy | [12-health.md](12-health.md) | 21 | Stalled download locks the app; update offers vanish; no Windows log or Report a Problem |
| 13 | Keyboard and accessibility | [13-keyboard-a11y.md](13-keyboard-a11y.md) | 17 | Screen readers can't cull on Windows; `e.key` matching breaks ⌥ and AltGr layouts |
| 14 | Automate with the CLI | [14-cli.md](14-cli.md) | 13 | `shotseer` opens the app on Windows; unattended first import switches photos off and exits 0 |

## What cuts across the jobs

1. **Data safety first.** Several paths can lose or misstate data: a wrong "Safe to format" (J2-01/03/04, J11-10),
   sync freeing travel copies loses keywords/captions and claims "all" after a stop (J8-01/02, J10-03), Tidy deletes
   originals on other drives without a backup copy and its Undo restores an old Lightroom catalog (J9-01..04),
   Finder renames orphan marks (J10-01), Lightroom catalog-only edits can be overwritten (J6-02). These outrank
   every polish item.
2. **The engines are good; the UI hides them.** Sidecars, offline catalog, phrase search, collections, near-duplicates,
   tether diagnostics and component states exist in Rust but have no visible entry, no status, or a dead-end message.
3. **Honest status everywhere.** Verdicts, sync results, tether state, update offers and component failures must say
   what is true now and offer the next step (D10), and stay visible until dealt with (no 9 s toasts for decisions).
4. **One path per job.** Picks → shared, card → safe → ejected, laptop → home → freed, Lightroom ⇄ shotseer: each needs
   one obvious flow with a finish line (Day done, Import done, Sync done).
5. **First run and recovery have no owner** in the UI plan: new stream ONBOARD.

## Where the findings go (docs/plans/2026-11-ui-fixes.md, "Jobs review additions")

- **SAFE-CARD** (now; B2's files, B2 folded in): J2-01..19, J11-10, card identity by volume id, removal/reinsertion,
  verdict over everything on the card graded by copies, drive checks, Eject in the window, import progress in the
  sidebar, Last import.
- **SAFE-DATA** (now): J8 (sync metadata, honest resumable results, keep awake, network checklist, unpair), J9 (Tidy
  says what happens to each original, backup copy, durable Undo without catalog clobbering, safe delete through the OS
  Trash for rejects/duplicates, Storage view), J10-01/02/03 (Rename for days and segments on `rename_folder`, saved
  Lightroom catalog setting), J6 (read Lightroom marks back, write sidecars on demand with preview, surface failures,
  Lightroom settings section), J5-02 (RAW+JPEG edits keyed to the shot).
- **ONBOARD** (now): J1 (first-run flow, honest defaults, existing library/Lightroom adoption), J12 (components sheet
  recoverable: stall timeout, Cancel, Try again, free space, per-row Reinstall/Remove; update badge; Windows log, crash
  screen, Report a Problem/Show Logs; unreachable-library actions incl. Mac privacy), J11-04 (no ffprobe).
- **CLI** (after SAFE-DATA): J14.
- **A2** (running, told): J3-05, J3-08, J11-03, J13 grid semantics, `e.code` matching, arrows scope, all keys in the table.
- **H** (running, told): J4-03 offline thumbnail width.
- **C2**: J7 (live-applied credentials first, diagnose why the camera can't log in, guided setup + test, direct-cable
  addresses, unlock, filing on the bar, End shoot, card import fills tethered segments, USB honesty).
- **D**: J5 (export crop size bug first, picks-to-shared flow, export location, presets for real jobs, metadata in
  exports, edited badge).
- **E**: J3 (stable burst grouping from shot times, picks shown on collapsed bursts, step through bursts, brackets ≠
  bursts, dismissable hints, Day done, visible auto-advance), J11 clip handoff.
- **F**: J13 (announce(), forced-colors/prefers-contrast, text size, no F6 for toasts), J1 empty states.
- **G**: J4 (one search box over typed text + AI + people + dates, Ctrl/⌘+F, filter bar on every grid, offline drives in
  the sidebar), J10 Rename entry points, J12 single name for Updates & components, Help menu items.
- **LIB UI / PEOPLE**: J4, J10 (albums, keyword/caption fields in collections).
