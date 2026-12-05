# Job 14: Automate with the command line

Reviewer: J14. Snapshot `shotseer-wt/REVIEW` (main 92063b1). `--help` run on the existing debug binary
(`target-main/debug/shotseer`, reports 0.1.5; its command list matches `src/main.rs` in the snapshot). Nothing built,
nothing run against files.

## 1. Steps as the user expects them

1. **Find out a CLI exists, from the app.** Windows: Settings, Help or About says "Command line: `shotseer-cli`, see
   reference". Mac: Shotseer ▸ Install Command Line Tool…, then a pointer to the reference.
2. **Install it, with one name.** One command name on both systems (or the Windows name shown everywhere it matters),
   on PATH, plus man pages and completions installed or one command away (`shotseer completions zsh`).
3. **Learn it from `--help`.** Every argument and flag described; which flags are *remembered* (they change the app's
   settings) and which are one-off; exit codes and environment variables (`SHOTSEER_CONFIG`) listed.
4. **Import a card unattended** (cron, Task Scheduler, a studio ingest box): `shotseer import --yes --photos X`. No
   prompts with no terminal; a non-zero exit when nothing happened for a reason the script cares about; a JSON summary
   (copied, duplicates, skipped, failed, target folders).
5. **Dry-run everything that writes or moves** first (`-n`), with the full plan, ideally as JSON.
6. **Cull a day to JSON** and feed it to another tool: verdicts in the app's words (Suggested, not Pick), plus the
   user's own marks.
7. **Write Lightroom sidecars** (`xmp`), set keywords/IPTC, **search**, **find duplicates**, list **collections**: each
   parseable (`--json`), each with a dry run when it writes.
8. **Sync** a travel laptop to the main library from a script, and choose explicitly whether to free space.
9. **Tether** headless for a session; **components** check/install in a provisioning script; **people** queries.
10. Rely on: exit 0 = did what was asked; non-zero = didn't; nothing deleted or moved without an explicit flag.

## 2. Walkthrough

**Discovery (Windows).** The installer's Velopack hook adds `%LOCALAPPDATA%\ShotseerApp\current` to the user PATH
(`app/src/platform/windows.rs:100`). Nothing in the UI says so: `rg -i "shotseer-cli|command line" app/frontend/src`
finds nothing. The only pointer is `site/cli.html`, linked from the website footer. A user who guesses `shotseer`
gets **the GUI**: Windows resolves `shotseer` to `Shotseer.exe` in the same folder (case-insensitive), and the app
treats any argument that exists as a path to open (`app/src/main.rs:286`, `open.rs resolve_open`). So
`shotseer import D:\` opens D:\ in the app window and the script carries on with exit 0. Every help string, error and
hint also says `shotseer …` (`shotseer components --install`, `shotseer sync role main`, `run shotseer import once`),
and the PowerShell completion registers for `-CommandName 'shotseer'`, so it never fires for `shotseer-cli`.
`docs/research/oss-conventions` already flags the name split as "owner (low)". For this job it is the first blocker.

**Discovery (Mac).** Shotseer ▸ Install Command Line Tool… links `/usr/local/bin/shotseer` (admin prompt; refuses
from the DMG). Toast: "Installed: type `shotseer` in Terminal." Good. There's no link to the reference, no Uninstall
(M19), and Help has only Keyboard Shortcuts. `build-mac.sh --cli` does the same link. Man pages and completions are
"in the source, under docs/cli" (site/cli.html); no installer ships them and the CLI has no `completions` subcommand.

**`--help`.** The top level is good: 21 commands with one-line summaries in mostly app words ("Main library ⇄ travel
machine", segments, smart collections). Weak spots:
- Bare `shotseer` (no command) runs `watch`: it waits for cards forever and imports interactively. Most CLIs print
  help.
- Positional args have no description (`[SOURCE]`, `<DIR>`, `<ROLE>`, `<CODE>`); flags without help: `organize/merge
  -n/-y` (blank), `similar -n/--duplicates`, `search/collections/catalog --library`, `catalog --offline`,
  `components --install`, `keywords --add/--remove` and 8 IPTC fields, `picks --library/--exports`.
- The doc comment "Per-run overrides. Destination and on/off choices are remembered for next time." is attached to
  `SyncCmd` by mistake (`src/main.rs:278`), so `import --help` never says `--photos/--videos` are saved.
- `sync role <ROLE>` and `sync push --then` take free strings; `--then` defaults to `ask`, help says "keep 30 days"
  but the code uses `s.sync.keep_days`; `all` works as an undocumented alias.
- `-n` means **dry run** in import/organize/merge/xmp/exports-reorg and **a count** in search/similar.
- No EXIT STATUS or ENVIRONMENT section in help, man pages or site (`SHOTSEER_CONFIG` exists, `src/config.rs:232`).

**Import a card unattended.** `shotseer import --yes` with a card. On a machine where the photo library isn't set,
`ask_path` reads stdin: with no terminal it gets EOF → `photos.dest = None` → `photos.enabled = false` → the
settings are **saved** (`src/cli/import.rs:17-44`) → "Nothing new to import." → **exit 0**. The unattended first run
turns photos off for the app as well and reports success. Pass `--photos X` and it works, but it also saves X as the
app's photo library for good (`Overrides::apply` + `settings.save()`): a test script with `--photos /tmp/t` re-points
the user's app. Without `--yes`, `ask("Import N files?")` reads EOF → no → `return Ok(())` → **exit 0** with nothing
imported; the prompt goes to stdout, mixed into the captured output. `--dry-run` also asks for a missing
destination before it dry-runs. The dry run lists 20 copies then "… and N more", with no `--verbose` or `--json`.
Progress is `\r`-redrawn to stdout twice a second whatever stdout is (no TTY check anywhere in `src/`), so log files
fill with progress lines. Real failures do exit 1 ("N files failed (re-run to retry just those)"): good, and the
idempotent ledger makes re-runs safe. Counts are files ("Photos: 120 new (3 GB) of 240"), not D10's photos and clips.

**Cull a day to JSON.** `shotseer cull DAY --json`: good shape (`shots[] {name, path, signals, verdict}`,
`stacks[]`). But the verdict field is `pick: true` for what the app calls **Suggested** (D2/D3: suggestions "never
counted as Picks"), and the text mode prints "N picks". The JSON has no user marks (flag/stars/label), no schema
version, and stacks refer to shots by index. There's no CLI way to *set* marks, so "cull to JSON, then flag the
rejects" can't be done from a script. `cull` writes its cache (`cull-v4.json`) with no `--no-save` (unlike `dust`).

**Lightroom sidecars.** `shotseer xmp DIR -n` is the model citizen: exact list of create/update with the changed
fields, "kept" lines, skips, a summary and the Lightroom round-trip instructions. But `run` returns `Ok(())` even
when `failed > 0` (`src/cli/xmp.rs:42`): **exit 0 with failed sidecars**. No `--json`. `keywords` writes keywords
and IPTC (to sidecars, per its help) with no dry run and no help on most flags.

**Search, duplicates, collections.** `search` and `similar --duplicates` print human lists only ("keep" column for
duplicates) with no `--json`, no `--print0`/paths-only. Zero hits exit 0. `collections show` prints a count line,
then indented paths. `collections list` prints `id  name  {json}`, half machine-readable. `--person` is accepted and
documented ("A person id (face identities)") but evaluates against `NoPeople`, so any person filter silently returns
0 shots. There's no `people` command, so the job's "people" step is a dead end. Duplicates never delete anything:
good.

**Sync.** `sync status|role|serve|pair|push` matches the app's words. `push --then free|recent|keep` is explicit, and
the default `ask` reads EOF → no → nothing freed (safe). But `--then Free` (wrong case or a typo) also falls to `ask`
silently instead of erroring. `push` exits 0 when some files failed (prints "N failed", then `Ok`). `serve` prints
events as JSON lines (good) but the pairing code goes in a human line.

**Tether.** `tether` runs until Ctrl+C. It prints the FTP **password** to stdout every run (in logs). Its instructions
are Sony menu paths only (D9 has per-brand text in Settings). Segment control is through stdin lines (Enter, `= name`,
`.`); under a service with no stdin the reader thread just ends (fine). No `--json` events, unlike `sync serve`.

**Components.** `components` / `--install` / `--only ai-model`: fine for provisioning. Exit 1 on errors. Not
JSON; `--only` doesn't list the valid ids in help. `index` without models: "local AI models are not installed in X"
doesn't say how to fix it (D10 wants a next step; `search` already says `shotseer components --install`).

**Moves and renames.** `organize`, `merge`, `exports-reorg` have `-n` and `-y` and write undo logs: good (`merge
--undo LOG` also undoes exports-reorg). Declining their prompt exits 0. `dust --remove` writes spot edits into every
photo's edit for a whole library, with no dry run and no confirmation (`--sheet` previews, but it's a separate run).
`segment rename` renames a folder and edits the Lightroom catalog with no `-n`. `sync role main` marks library
folders with no `-n`. `picks` (a report) also always writes the export record.

**Comparison.**
- rclone documents its exit codes (0 success, 1 syntax/usage, 3 directory not found, 4 file not found, 5 temporary
  error, 6 less serious errors, 9 nothing transferred with `--error-on-no-transfer`; https://rclone.org/docs/#exit-code).
  Its `--dry-run` / `-i` apply to every writing command, and it has `lsjson` for machine output. shotseer's 9 that
  matter here collapse to 0/1, and "declined" or "nothing done" is 0.
- exiftool has `-json`/`-X` on every read and `-overwrite_original` opt-in (it keeps `_original` backups by default;
  https://exiftool.org/exiftool_pod.html). shotseer's sidecar writers (`xmp`, `keywords`, `dust --remove`) have no
  common backup or dry-run rule.
- Photo Mechanic's ingest settings are explicit, saved presets that a session uses, not side effects of flags
  (from memory of its Ingest dialog; not checked against current docs). shotseer's `--photos` silently
  rewrites the app's library setting.
- General guidance (https://clig.dev): detect a TTY, never prompt without one, `--no-input`, `--json`, help as the
  default for no arguments.

## 3. Findings

| id | sev | problem | evidence | fix | owner |
|---|---|---|---|---|---|
| J14-01 | **High** | On Windows `shotseer …` launches the GUI (`Shotseer.exe` on the same PATH folder, case-insensitive), which opens any existing path argument and exits 0. All help, errors, hints and the PowerShell completion say `shotseer`; the real name `shotseer-cli` appears only on the website. | `platform/windows.rs:100` (install folder on PATH), `app/src/main.rs:286` + `open.rs resolve_open`, `_shotseer.ps1:5`, hint strings in `cli/cull.rs`, `cli/find.rs`, `cli/sync.rs`, `cli/tether.rs` | One name: put a `bin\shotseer.cmd` (or `shotseer.exe` shim) in a separate PATH folder that execs `shotseer-cli`, and take the app folder off PATH. Until then, print `env!`-free hints from `argv[0]`'s stem, and register completions for both names. | new (CLI) + G (platform) |
| J14-02 | **High** | Unattended first import silently turns photos off and saves that, then exits 0 ("Nothing new to import."). Every prompt reads EOF as "no", and the command still succeeds. | `cli/import.rs:17-44` (`ask_path` → `enabled=false` → `settings.save()`), `main.rs ask/ask_path` (no TTY check) | No TTY (or `--no-input`): never prompt; a missing destination is an error ("No photo library set. Pass --photos DIR or choose it in Shotseer ▸ Settings.") with exit 2; a declined or unanswerable confirmation exits non-zero. Never save a destination that came from an empty answer. | new (CLI) / B2 |
| J14-03 | **High** | `--photos/--videos` are permanently saved as the **app's** libraries, and help doesn't say so (the "remembered" doc comment sits on `SyncCmd`). A test or one-off script re-points the user's app. | `main.rs:278` (misplaced doc), `Overrides::apply`, `import.rs:43` `settings.save()` | Per-run by default; `--save` (or `shotseer config set photos DIR`) to remember. Document `SHOTSEER_CONFIG` in help for isolated scripts. | new (CLI) |
| J14-04 | **High** | Exit codes don't tell a script what happened: `xmp` and `sync push` exit 0 with failures; declined prompts exit 0; "nothing to import" and "imported 500" are both 0; no documented codes. | `cli/xmp.rs:42`, `cli/sync.rs:96-106`, `tidy.rs:21,119,211`, `main.rs:417` (only 0/1) | Document and use: 0 done, 1 error, 2 usage/missing setting (clap already uses 2), 3 partial failure, 4 declined/aborted; optional `--error-on-nothing` like rclone's 9. EXIT STATUS section in man/site. | new (CLI) |
| J14-05 | Med | No machine-readable output where scripts need it: import/organize/merge (plan and result), xmp, search, similar/duplicates, collections, keywords, info, sync status/push, components, catalog. `--json` means stdout for `cull`/`dust` but a *file path* for `picks`. | `--help` for each; `cli/ai.rs:73` | A global `--json` (stdout, one object per command, `"version": 1`), progress and prompts to stderr. `picks --json` → `--json-out FILE` or stdout. | new (CLI) + LIB |
| J14-06 | Med | `cull --json` says `"pick": true` for what the app calls Suggested (D3: never counted as Picks); text says "N picks". No user marks in the output and no way to set marks from the CLI. | `src/cull.rs:72`, `cli/cull.rs:37,44` | Serialize as `suggested` (keep `pick` as a deprecated alias for one version); add each shot's flag/stars/label; add `shotseer mark FILE… --flag pick|reject|none --stars N --label Red` with `-n`. | V / A1 (verdict), new (mark) |
| J14-07 | Med | Writing commands without a dry run: `dust --remove` (edits every photo in a library, no confirm), `keywords` (sidecars), `segment rename` (folder + Lightroom catalog), `sync role main` (marks folders); `cull`/`picks` write caches/records with no opt-out. | `main.rs` Dust/Keywords/SegmentCmd defs; `cli/dust.rs:39`, `cli/ai.rs:94` | Rule: every command that writes user files takes `-n/--dry-run` listing exactly what changes (as `xmp -n` does); bulk edits (`dust --remove` on >1 day) ask or need `-y`. | DUST, LIB, C2, new |
| J14-08 | Med | Discoverability from the app: Windows UI never mentions the CLI; Mac has the menu item but no link to the reference, no Uninstall; man pages/completions not shipped or generatable from the binary. | `rg` over `app/frontend/src` finds nothing; `platform/macos.rs:60,94`; CLAUDE.md "Not shipped in the installers yet" | Settings ▸ About (both OS): "Command line: `shotseer` — Reference" (opens site/cli.html), Mac "Uninstall Command Line Tool…"; `shotseer completions <shell>` and `shotseer man` subcommands (clap_complete/clap_mangen already used by `cli/docs.rs`). | G / MAC + new |
| J14-09 | Med | Help text gaps: bare `shotseer` starts `watch` (an endless interactive loop); positional args undescribed; ~25 flags blank (incl. `organize/merge -n -y`, `components --install`, `--library`, keywords/IPTC); `sync role`, `--then` free strings, `--then` help says 30 days (code: `keep_days`), `all` alias hidden; `-n` = dry run in 5 commands but a count in 2. | `--help` output; `main.rs`, `cli/find.rs` QueryArgs/IptcArgs, `cli/sync.rs:96` | No command → help (exit 2). `value_enum` for role/then/flag/label/component id; help on every arg; count flag `--limit` (keep `-n` only for dry run). | new (CLI) |
| J14-10 | Med | `collections --person` is accepted and documented but always matches nothing (`NoPeople`); no `people` command. | `cli/find.rs:106,151`; `src/collections.rs:27` | Until PEOPLE lands, reject `--person` with "People aren't available yet." (exit 2); later `shotseer people list|name`. | LIB / V |
| J14-11 | Low | Progress `\r` redraws and prompts go to stdout even when piped; logs fill with progress and scripts parse prompts. | `cli/import.rs:59`, `sync.rs:83`, `components.rs:30`, `ai.rs:12`; no `IsTerminal` in `src/` | Progress to stderr only when it's a TTY; `--quiet`. | new (CLI) |
| J14-12 | Low | `tether` prints the FTP password to stdout on every run; camera steps are Sony-only (D9 has per-brand text). | `cli/tether.rs:20-22` | Show the password only on a TTY (or `--show-password`); reuse D9's per-brand text (`--brand nikon`). | C2 |
| J14-13 | Low | D10 copy: import counts files, not photos and clips; card shown as a path ("Card at /Volumes/…"), not "Sony card (S:)"; `index` error lacks the fix (`shotseer components --install`); `sync push --then Fre` silently asks instead of erroring. | `plan.rs:971`, `import.rs:89`, `ai.rs:8` | Reuse the app's `shots_in_words` and `card_info`; every error gets a sentence + next step. | B2 / G copy sweep |

## 4. Top 3 changes

1. **One command name on both systems, and the CLI never launches the GUI** (J14-01): a `shotseer` shim on the
   Windows PATH in its own folder, with the app folder off PATH. Then the help, man pages, completions and website all
   become true on Windows. Show it in Settings ▸ About with a link to the reference (J14-08).
2. **Never prompt or save from an empty answer when there's no terminal** (J14-02, J14-03): TTY detection,
   `--no-input`, per-run `--photos/--videos` unless `--save`, and a missing setting is a clear error with a non-zero
   exit. That makes `import --yes` safe in cron and Task Scheduler and stops scripts re-pointing the app.
3. **A documented exit-code table and a global `--json`** (J14-04, J14-05), with progress and prompts on stderr
   (J14-11), and `cull` JSON speaking the app's vocabulary (`suggested`, plus user marks; J14-06). Together with one
   dry-run rule for every writing command (J14-07), this is the contract a studio script needs.
