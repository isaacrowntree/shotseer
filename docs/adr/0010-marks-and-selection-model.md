# 0010. Marks travel with shots; selection lives in state

Accepted, 2026-11-27 (proposed 2026-11-26; implemented by Wave 1 of docs/plans/2026-11-ui-fixes.md: A1, A2)

## Context

The UI review found flags and stars dead until a day's analysis finished (they lived on cull results), the loupe from a
month or search unable to mark, clips unrateable, automatic "Soft" verdicts behaving like rejects that U couldn't clear,
and selection held only as DOM focus (invisible after a mouse click, absent on macOS where WebKit doesn't focus clicked
buttons, lost when a filter hid the focused tile).

## Decision

- Flag, stars and label are fields of `Shot`, loaded by `browse::shots_in` with the day's files. A small frontend store
  keeps optimistic pending changes (saved in order per file through the ordered writer) and undo.
- Cull results carry verdicts only. Automatic verdicts never dim or count as rejects; they are chips and a
  "Suggested rejects" filter. `flag: null` is simply unflagged, so nothing new is stored or sent to Lightroom.
- Selection is state (`ids`, `anchor`, `focus`; `lib/selection.svelte.ts`), keyed by the shot's file (`Shot.thumb`, as
  the marks store is: `Shot.id` repeats across the days of a month or a search); click selects, double-click/Enter
  opens; the loupe's photo is the selection's focus; marks apply to every selected shot shown, as one undo step.
  DOM focus follows the selection while the grid has it (roving tabindex: the grid is one tab stop, a listbox of
  options), never the other way round, so macOS, where WebKit doesn't focus a clicked button, behaves the same.
- The modifier for adding to the selection is the platform's: Ctrl-click on Windows and Linux, ⌘-click on the Mac,
  where Control-click is the context menu (WebKit sends `contextmenu`, not `click`). A right-click (or Control-click)
  on an unselected tile selects it alone first, so a menu acts on what it shows.
- With a filter on, a shot that stops matching (P under "Unflagged") leaves the view; the shot now in its place
  becomes the selection, so the next key acts there. Selected shots a filter hides stay selected but aren't
  acted on.

## Consequences

Marks work instantly in every view; analysis can be slow or cancelled without blocking culling. Lightroom sees only what
the user decided. The grid needs roving tabindex and visible selection styling; UI tests use real WebDriver input.
