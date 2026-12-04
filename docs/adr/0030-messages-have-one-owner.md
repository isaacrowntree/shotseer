# 0030. Messages have one owner: failures are Problems, worded in one table, shown by one queue

- Status: accepted (Safelight, 2026-12-04; owner's request after the Safelight reviews found ~90 raw errors
  shown as toasts: "seems like it's time for a refactor of messaging in general")
- Date: 2026-12-04
- Amends: D10 (problems as a sentence, what to do, Details), stream F (toasts and announcements)

## Context

Five design reviews of Safelight (2026-12-04) found the same thing in every journey: what the app says when
something happens is built in place. 88 `showToast(String(e), true)` calls put Rust's error chain on screen
("No space left on device (os error 28)"); a failure and a confirmation used the same toast and the same five
seconds; a toast stayed beside the Moment card that replaced it. Commands returned `Result<_, String>`, so the
frontend couldn't tell a full disk from a pulled card. Only the component downloader had D10's shape
(`components::Problem`: kind, sentence, what to do, detail), classified from the error's own kind.

## Decision

### Rust: every failure is a `Problem` (`src/problem.rs`)

`Problem { kind, sentence, todo, detail }`, `ProblemKind` = offline, stalled, cancelled, space, denied,
missing, busy, damaged, said, other. `Problem::of(&anyhow::Error)` classifies by the error's own type first
(a `Problem` deeper in the chain, `Stopped`, `ureq::Error`, `io::ErrorKind`), then by its words; the detail is
the whole chain. `Problem::said("Set a photo library first.")` is a message already in the person's words;
`.worded(sentence, todo)` gives a classified one its own (the component downloader does: "The download
couldn't reach its site."). The app's commands return `Res<T> = Result<T, Problem>`; `err(e)` classifies.

### Frontend: `lib/messages.svelte.ts` words and shows them

- One table, `KIND_WORDS`, says each kind in words with what to do; `say.fail("save the flag", e, { retry })`
  joins the action that failed with it: "Couldn't save the flag. The disk is full. Free some space, then Try
  again." A said problem is its own sentence. The detail is behind Details and in Report a Problem….
- Four tones, each with its own stay: `note` (a confirmation, 5 s), `done` (a change with Undo and its key,
  10 s), `offer` (waits for an answer), `problem` (stays until dismissed, Try again when the caller can).
  Pointer or focus on a message holds it.
- A Moment (the import, day and gallery cards) clears the message it replaces (`say.clear()`).
- Screen readers hear each message once, problems at once, through `lib/announce.ts`, never a new live region.
- `scripts/a11y-check.mjs` fails on `String(e)`/`${e}` of a caught error and on a toast built outside
  `messages`; `app.showToast` is gone.

## Consequences

- The wording of a kind of failure is changed in one place, for every action.
- A sheet that shows its failure inline (Export, Publish) uses `wordsOf`/`problemText` for the same words.
- The CLI keeps its own stable codes (`cli/out.rs`); its JSON can carry `Problem` later without changing them.
