# 0009. The UI's commands, events and types are generated from Rust with tauri-specta (ts-rs removed)

- Status: accepted
- Date: 2026-11-26

## Context

The Rust wire types already reached the frontend as TypeScript (ts-rs, one file per type, written by
`cargo test`). The ~50 Tauri commands and ~25 events did not: `api.ts` held hand-written
`invoke<T>("name", {args})` wrappers and `listen<T>("event-name")` calls were spread through the
frontend, so a renamed command, argument or payload only failed at runtime. tauri-specta generates
typed command functions and events, but needs every type they carry to implement `specta::Type`.

Keeping ts-rs beside it would mean two derives on every wire type and two TypeScript definitions of
each (ts-rs's files and specta's copy in the bindings), which can disagree (renames, optional fields).

## Decision

1. **specta replaces ts-rs.** Library wire types derive `specta::Type` (`#[serde(rename = "…")]` names
   the TypeScript type where the Rust name differs); the app's builder (`specta()` in `app/src/main.rs`)
   collects every command and event, and a test there writes one file, `app/frontend/src/lib/bindings.ts`
   (`commands`, `events`, and every type they reach). Versions: specta `=2.0.0-rc.28`,
   specta-typescript `0.0.15`, tauri-specta `=2.0.0-rc.29` (pinned, as tauri-specta requires while it is
   a release candidate; ADR 0001 still applies: move them together to the newest).
2. **Events are types.** Each event is a newtype in `app/src/events.rs` with its wire name
   (`"import-done" => ImportDoneEvent(DoneDto)`), sent with `.emit(&app)`; the frontend listens with
   `events.importDone.listen(…)`. Names and payloads are unchanged on the wire.
3. **Serde phases on.** A type that deserialises differently (fields with `#[serde(default)]` or
   `Option`s may be missing) is exported as `X_Serialize` and `X_Deserialize`; command arguments take
   the deserialise shape, results and `lib/types.ts` (what the UI uses) the serialise shape.
4. **Floats are `number`** (`enable_lossless_floats`; shotseer never sends NaN or infinity), and
   64-bit integers are `number` (`dangerously_cast_bigints_to_number`: sizes and counts stay far below
   2^53), as they were under ts-rs.
5. **Generation runs in the app's tests**, so it needs the app to build: natively on Windows, macOS and
   Linux CI; from WSL the tests are a Windows binary run through interop (`cargo xtask check` and
   `cargo xtask gen` handle this). The CLI's docs are generated the same way from its clap definitions
   (`src/cli/docs.rs`). `cargo xtask check` and CI fail when a generated file differs from what's committed.

## Consequences

- One source of truth: changing a command's arguments or an event's payload breaks `svelte-check`.
- The library's own `cargo test` no longer writes TypeScript; only the app's does (WSL needs the
  Windows cross toolchain it already uses for `check`).
- specta and tauri-specta are release candidates; an upgrade may change the generated file's shape.
