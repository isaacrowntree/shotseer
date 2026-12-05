# 0031. The product is Shotseer; what the old name left on disk moves once

- Status: accepted (owner's decision, 2026-12-05)
- Date: 2026-12-05
- Amends: 0001 (one more exception for library data), 0005 (the XMP namespace), 0025 (the phone library's names)

## Context

The product was called Siftshot until 2026-12-05; an App Store app already uses that name. The name is in every
identifier: crates and binaries, the bundle id and install id, the `shotseer://` scheme, Bonjour services, the
keychain service, the data, cache and log folders, the library's state folder, the XMP namespace of Shotseer's own
properties, the phone library's DNS names and the DNS broker Worker, the website's path and the GitHub repository.

ADR 0001 says no backwards compatibility, except for library data, which is never discarded. People (the owner
first) have libraries, sidecars, settings, sign-ins and paired phones made under the old name.

## Decision

1. **One rename, every spelling, by a script.** `scripts/rename-to-shotseer.py` rewrites every text file git knows,
   case kept letter by letter (both names are eight letters, so no line changes length), and `git mv`s file names
   that carry the old name. It is idempotent: after merging a branch made before the rename, run it again, then
   `cargo xtask gen`. It leaves alone the migration code (`src/old_name.rs`, `xtask/src/old_name.rs`) and history
   lines, which it recognises by their words: a line saying the product was "called Siftshot until …",
   one that says what was "renamed from Siftshot", or an old spelling followed by an arrow (what moves where).
2. **No aliases.** No redirects, no second URL scheme, no old environment variables, no reading the old namespace
   as a second name for the new one. What exists on disk is migrated instead (3, 4).
3. **A library moves once** (`old_name::library`): `.siftshot` → `.shotseer` by one atomic rename when the new folder
   doesn't exist (both there: reported, never merged); a marker written into the old folder before the rename
   (`name-migration-pending`) makes the sidecar pass resume if interrupted. Sidecars with the old namespace get only
   that namespace's prefix and URI changed, through the byte-preserving document (ADR 0005) and the atomic write;
   Lightroom's properties and every other byte stay. AI keyword values (`siftshot|beach` → `shotseer|beach`) are
   values, not names: the next sidecar write swaps them by its own marker, as for any change of the AI's tags.
   Runs when a library is opened (`library::root_of`, `library_id`, `Library::open`), for the libraries in Settings
   at start, and by `shotseer migrate-name [--dry-run] [--json] [LIBRARY…]` (hidden). A library still under the old
   name is never walked as photos (`skip_dir` knows both names).
4. **This computer moves once** (`old_name::at_start`, the first lines of the app and of a release CLI): the
   settings, data, cache, state and log folders (`siftshot` → `shotseer`; the Mac's `~/Library/Logs/Siftshot` →
   `Shotseer`) are renamed when the new one doesn't exist, so settings, catalogs, watermarks, looks, publish jobs
   and records, phone pairing (devices, install id, certificate), components, models and caches all keep; paths
   inside their JSON files are pointed at the new folders; uv's tool installs and its Python are removed (absolute
   paths inside) and reinstalled when next needed; keychain entries move from the service "Siftshot" → "Shotseer"
   (publish sign-ins, the phone library's install key, forget keys). The tunnel token is left: the broker gives a
   new one for the new tunnel name. Never in a debug build, a test instance or with `SHOTSEER_CONFIG` set.
5. **What can't move from inside the app** is the owner's to do (README's "Renamed from Siftshot" section): the old
   app and its login item, the old CLI link (`/usr/local/bin/siftshot` → `/usr/local/bin/shotseer`), Windows' old
   install, the DNS broker's redeploy and its old records, the GitHub repository and the website's path.

## Consequences

- The phone library's names change (`<id>.siftshot.<zone>` → `<id>.shotseer.<zone>`, tunnel `siftshot-<id>` →
  `shotseer-<id>`): the certificate is issued again for the new name by itself; phones open the new address and
  pair again (a web app's storage belongs to its address).
- A new bundle id is a new app to macOS: privacy permissions (Removable Volumes, Local Network, Accessibility for
  the UI test) are asked again, and the first keychain read of a moved secret may ask once.
- Tools' output metadata: `siftshot:Tool` → `shotseer:Tool` under the new namespace (clean-backdrop writes the old
  one); Shotseer doesn't read it back, so nothing breaks meanwhile.
