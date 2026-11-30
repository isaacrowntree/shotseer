# Siftshot → Nexxara publishing API (contract v1.3)

Both sides build to this. Base URL configurable (production default `https://nexxara.media`;
tests use a local fake or `http://localhost:3000`). All bodies JSON. Errors: `{ "error": "<code or sentence>" }`.

## Device sign-in (RFC 8628 shaped)

1. `POST /api/device/code` (no auth; rate-limited per IP)
   body `{ "clientName": "Siftshot on Isaac's Mac" }` (trimmed, max 80 chars)
   → 200 `{ "deviceCode": "<opaque, 43+ chars>", "userCode": "BCDF-GHJK", "verificationUri": "<origin>/device",
            "verificationUriComplete": "<origin>/device?code=BCDF-GHJK", "expiresIn": 900, "interval": 5 }`
   userCode: 8 chars from `BCDFGHJKLMNPQRSTVWXZ`, shown as XXXX-XXXX; input is case/hyphen-insensitive.
   deviceCode and userCode stored hashed (sha256) / unique; request expires after 15 min.

2. `POST /api/device/token` (no auth; rate-limited per IP)
   body `{ "deviceCode": "..." }`
   → 400 `{ "error": "authorization_pending" }` until approved
   → 400 `{ "error": "slow_down" }` if polled faster than `interval` (client adds 5 s to its interval)
   → 400 `{ "error": "access_denied" }` user pressed Deny
   → 400 `{ "error": "expired_token" }` past expiry
   → 400 `{ "error": "invalid_grant" }` unknown code, or already exchanged (a code is exchanged once)
   → 200 `{ "accessToken": "nxd_<base64url 32 bytes>", "tokenType": "Bearer", "tokenId": "<uuid>",
            "name": "Siftshot on Isaac's Mac", "user": { "id": "<uuid>", "email": "...", "name": "..." | null } }`

3. Browser: `<origin>/device?code=BCDF-GHJK` — requires sign-in (after login, comes back to this page with the
   code). Shows the client name, the code, "lets this app upload photos to galleries you can upload to",
   Approve / Deny → `POST /api/device/approve` (cookie session) body `{ "userCode": "...", "approve": true|false }`.

4. `GET /api/device/me` (Bearer) → `{ "user": {id,email,name}, "token": { "id", "name", "createdAt" } }`

Bearer token rules: `Authorization: Bearer nxd_...`. Unknown / revoked / expired → 401 `{ "error": "invalid_token" }`.
Only these routes accept it: `/api/device/me`, `/api/device/destinations`, `/api/photos/presigned-url`,
`/api/photos/confirm-upload`, since v1.1 `/api/device/editions` (POST) and `/api/device/editions/{id}/watermark`
(PUT), and since v1.2 `/api/device/editions/{id}/photos` (GET). Every other route ignores it (scope = uploading and setting up the galleries uploaded to). `last_used_at`
updated.

## Destinations

`GET /api/device/destinations` (Bearer)
→ 200 `{ "companies": [ { "id": "<uuid>" | null, "name": "Acme Events" | "No company",
         "events": [ { "id", "name", "slug",
             "editions": [ { "id", "name", "slug", "startDate": "YYYY-MM-DD" | null,
                             "passwordProtected": bool, "url": "<origin>/events/<eventSlug>/<editionSlug>",
                             "adminUrl": "<origin>/admin/..." } ] } ] } ] }`
Only editions the token's user may upload to (`can_contribute_to_edition`: edition creator, event managers —
creator, company owner, active company/event team members, platform staff — or approved edition_access).

## Upload (existing endpoints, Bearer accepted)

`POST /api/photos/presigned-url`
body `{ "editionId", "collectionId"?, "files": [ { "fileName", "fileType": "image/jpeg", "fileSize", "contentHash"? } ] }`
contentHash: `blake3:<64 hex>` or `sha256:<64 hex>` — an idempotency key, per edition.
→ 200 `{ "files": [ { "fileName", "fileSize", "contentHash"?, "uploadUrl"?, "key"?,
                      "existing"?: { "photoId": "<uuid>" } } ] }`
   `existing` set (and no uploadUrl/key) when a photo with that contentHash is already in the edition.
   With a contentHash the key is deterministic: `photos/editions/<editionId>/<first 32 hex of hash>-<safe file name>`
   so a resumed upload overwrites the same object rather than leaving a second one.
Then `PUT <uploadUrl>` with the bytes and `Content-Type: <fileType>`.
Same quota (413) / access (403) / validation (400) answers as today.

`POST /api/photos/confirm-upload`
body `{ "editionId", "collectionId"?, "useAI"?: bool,
        "files": [ { "fileName", "fileSize", "fileType", "key", "title"?, "description"?, "contentHash"?,
                     "metadata"?: {
                        "capturedAt"?: "2026-11-20T18:30:12.345"   // WALL CLOCK as the camera wrote it, no zone
                        "captureOffsetMinutes"?: 600 | null,        // the photo's own EXIF offset, if known
                        "keywords"?: ["ceremony", "Town Hall"],
                        "people"?: ["Anna Smith"],                  // only names the user chose to share
                        "qualityScore"?: 0.82,                      // 0..1
                        "faces"?: { "count": 2, "boxes"?: [ { "x":0.1, "y":0.2, "w":0.1, "h":0.15 } ] }  // fractions of the upright image
                     } } ] }
→ 200 `{ "results": [ { "fileName", "status": "success" | "error", "photoId"?, "duplicate"?: true, "error"? } ],
         "successCount", "errorCount", "quotaExceeded", "message" }`
Idempotent: a contentHash already in the edition → success, the existing photoId, `duplicate: true`, no storage
charged twice, no second row; an uploaded object under a different key is deleted. Same r2 key → existing (as today).

capturedAt → exif_date_taken (an INSTANT): wall clock minus captureOffsetMinutes when given; else resolved
with editions.timezone, then user_profiles.timezone, then UTC (Nexxara CLAUDE.md "Timestamps").
Supplied values are written at insert; the queue consumer skips the Workers AI steps whose answers were supplied
(tags ← keywords, quality, face count; title/description if given) and never overwrites them; EXIF (camera, lens,
dimensions, GPS) and geocoding still run; exif_date_taken from EXIF never replaces a supplied capture time.
If every AI answer was supplied the vision model isn't called at all.

## Server implementation notes (Nexxara branch `siftshot-publish`), no breaking deviations

- 401 bodies from presigned-url / confirm-upload are `{ "error": "invalid_token", "status": 401 }` (an extra
  `status` field, same as their existing `{ error: "Unauthorized", status: 401 }`). /me and /destinations return
  exactly `{ "error": "invalid_token" }`. Clients should key on `error` only.
- 503 `{ "error": "Device sign-in is not configured" }` from Bearer routes if the server lacks SUPABASE_JWT_SECRET.
- 429 (per-IP limiter): code 10/min, token 60/min, approve 20/min. Body `{ error: "Too many requests", retryAfter }`.
- `slow_down` is only answered while the request is still pending (an approved code exchanges even if polled early);
  1 s jitter tolerance; server-side interval also grows by 5 s on each slow_down (max 60).
- `access_denied` repeats until expiry; `invalid_grant` also for a malformed/short deviceCode.
- POST /api/device/approve: 404 `{ error }` when the code is unknown/expired/already decided; 400 for a malformed code.
- /api/device/destinations also accepts a cookie session. `slug` on an event can be null (url then uses the event id).
- confirm-upload validation failures are 400 for the whole request, `error` = `File "<name>": <reason>`. capturedAt with a
  `Z` or offset is REJECTED (must be a zone-less wall clock; seconds and up to 9 fractional digits optional).
  keywords/people are trimmed and de-duplicated (empty strings dropped). title ≤ 300 chars, description ≤ 5000.
- A supplied `captureOffsetMinutes` is stored only when `capturedAt` is also given.
- Local dev (scripts/dev-local.sh): `uploadUrl` is `http://localhost:3000/api/dev/local-upload?key=...` (plain PUT with
  Content-Type, no signature). Production returns R2 presigned URLs as before.

## Live publishing while tethering (Siftshot stream LIVEPUB): no API change

Siftshot's live publishing sends each tethered frame the photographer picks as an ordinary upload through
`presigned-url` + `confirm-upload` above, in batches of up to 10, with the same `contentHash` (so a frame retried after
a pause, a dropped connection or a restart is never added twice) and the same optional `metadata`. Nothing in contract
v1 changes. Possible additive follow-ons, not needed now: map a tether segment to a `collectionId` (the field exists;
Siftshot would need a route to list or create an edition's collections), and a Bearer route to remove a photo Siftshot
added (for a frame un-picked after it went).

## Contract v1.1 (additive; every v1 request and answer is unchanged)

Owner's decisions: creating a gallery belongs in the contract (no direct database writes), and a gallery's brackets
come from Siftshot (the agent decides them from what's in the photos), not Nexxara's AI auto-bracketing.

### Creatable companies

`GET /api/device/destinations` also answers `"creatableCompanies": [ { "id": "<uuid>", "name": "Acme Events" }, …,
{ "id": null, "name": "No company" } ]`: the companies the user owns or is an active team member of (sorted by
name), then "No company" (an event of the user's own). Platform staff may name any company's id; it isn't listed.
A v1 server leaves the field out: a client treats that as an empty list.

### Create a gallery

`POST /api/device/editions` (Bearer; a cookie session works too)
body `{ "companyId": "<uuid>" | null, "eventName": "Summer Gala" | "eventId": "<uuid>", "editionName": "Day 1",
        "startsAt"?: "2026-12-05" | "2026-12-05T18:00:00+11:00", "endsAt"?: …, "timezone"?: "Australia/Sydney" }`
→ 201 `{ "edition": { "id", "name", "eventId", "companyId" }, "created": true, "eventCreated": bool }` (new)
→ 200 the same shape with `"created": false` when the gallery exists already.

- Exactly one of `eventName` / `eventId`. Names are trimmed, inner spaces collapsed, 1–200 characters.
- Idempotent on (company, event name, edition name), compared case-insensitively after trimming: an event with that
  name in the company (for `companyId: null`, one the user created with no company) is reused, else created
  (`event_type: recurring`, slug unique, `created_by` the user); an edition with that name in the event is returned,
  else created (`recurrence_pattern: once`, slug unique within the event, active). Concurrent first calls may race
  (no unique index over names, existing data has duplicates): call it once per gallery.
- Dates: only the date part is used; `startsAt` defaults to today in `timezone` (else UTC), `endsAt` to `startsAt`;
  an end before the start is 400. `timezone` must be an IANA zone (400 otherwise); it is stored in
  `editions.timezone` and resolves capture wall clocks for that gallery.
- Permissions are the web UI's (`src/lib/auth/permissions.ts`): a company the user may use (`getCompanyAccess`:
  owner, active team member, platform staff; the events INSERT policy's `can_use_company`), and for an existing
  event `can_manage_event` (creator, company owner, active company/event team, staff; the editions INSERT policy).
  Every write runs as the user, so RLS checks again.
- 400 `{ error }` validation (and an `eventId` in another company), 403 company or event not allowed, 404 unknown
  company or event, 401 `invalid_token`.

### Gallery watermark

`PUT /api/device/editions/{id}/watermark?position=bottom-right&opacity=0.8&fileName=logo.png` (Bearer)
body: the image bytes (any `Content-Type`; the kind is sniffed from the bytes).
→ 200 `{ "edition": { "id", "watermark": { "enabled": true, "key", "fileName", "contentType", "position", "opacity" } } }`

- PNG, JPEG or WebP, at most 5 MB (413 above). `position`: `top-left`, `top-right`, `bottom-left`, `bottom-right`
  (default), `center`, `tile`; `opacity` 0–1 (default 0.8); `fileName` defaults to `watermark.<ext>`. 400 for a bad
  setting, 415 for anything else.
- **SVG is refused** (415, "SVG watermarks aren't accepted: Cloudflare's image overlay doesn't rasterise SVG…").
  Cloudflare Image Resizing's `draw` overlay accepts any supported input format, but "Cloudflare does not resize SVG
  files and will ignore any optimization parameters" (SVG is sanitised and passed through, never rasterised), so the
  overlay's width/fit would not apply; Cloudflare's advice is "For watermarks or non-rectangular overlays, use PNG or
  WebP images." Siftshot draws an SVG as a PNG (1600 px wide, `resvg`) before sending it.
- Stored exactly as the web UI stores an edition watermark: the object at `watermarks/editions/<id>/<time>-<rand>-
  <name>` in R2, and `editions.watermark_enabled = true`, `watermark_file_name`, `watermark_r2_key`,
  `watermark_r2_bucket`, `watermark_opacity`, `watermark_position`; the image worker draws it (`editionWatermark`
  in `src/lib/r2-url.ts`). Only for editions the user manages (`can_manage_edition`, as the web UI's watermark
  route): 403, 404 for an unknown edition.

### Supplied brackets

confirm-upload's per-photo `metadata` gains `"bracket"?: { "key": "first-dance", "name": "First dance", "order"?: 2 }`:

- `key`: 1–100 of letters, digits, `.`, `_`, `:`, `-`, starting with a letter or digit: the uploader's stable id for
  the bracket within the edition. `name`: 1–200 characters (trimmed). `order`: 0–100000, its place among the
  edition's brackets (`sort_order`); without it the bracket sorts by time.
- The queue message carries it as `supplied.bracket`. After EXIF, the consumer reuses the edition's
  `photo_brackets` row with that `key`, or creates it (`source = 'supplied'`, `auto_generated = false`, in the
  photo's collection, created by the uploader; its name is the one first sent, so a rename on the web stays), links
  the photo, takes it out of any AI moment it was put in meanwhile, and widens the bracket's `start_time`/`end_time`
  to its capture time.
- A photo with a supplied bracket is never AI-bracketed: regenerating moments only replaces `auto_generated`
  brackets and leaves every other bracket's photos where they are. AI still writes labels and descriptions only when
  the upload allowed it (`useAI`, Siftshot's `--no-ai`). Photos without a supplied bracket are bracketed as before.
- A photo already in the edition (`duplicate: true`) isn't queued again, so a bracket sent with a re-upload doesn't
  move it.
- Schema (migration `20261130000000_supplied_brackets`): `photo_brackets.source` (`'ai'` | `'supplied'` | NULL =
  made by hand; existing auto brackets backfilled `'ai'`), `photo_brackets.key`, unique `(edition_id, key)` where
  `key` is set.

### Siftshot's side

`Publisher::companies`, `create_edition`, `set_edition_watermark`; each `Job` item keeps its `Bracket` (resume keeps
it). CLI: `publish nexxara destinations --json` (`companies`), `publish nexxara create-edition --company <id|name>
--event "…" --edition "…" [--starts DATE] [--ends DATE] [--timezone ZONE] [--dry-run] [--yes] --json`,
`publish nexxara edition-watermark --edition ID <file> [--position bottom-right] [--opacity 0.8] [--dry-run] --json`,
`publish nexxara upload … [--bracket "Name"] [--brackets manifest.json]` (manifest: `{ "file.jpg": "Name" |
{ "name", "key"?, "order"? } }`, paths relative to the manifest, its files uploaded too; a bracket's key is its name
lowercased with other characters as `-`). The fake (`publish::fake`) implements all of it.

## Contract v1.2 (additive; every v1.1 request and answer is unchanged)

Owner's decision: a photo re-edited after it was uploaded replaces the one in the gallery instead of arriving
beside it. The re-edited render has a new `contentHash` (the edit is part of the key), so without this it was a new
photo and the old one had to be deleted by hand.

### A gallery's photos

`GET /api/device/editions/{id}/photos?after=<photoId>&limit=500` (Bearer; a cookie session works too)
→ 200 `{ "photos": [ { "id", "fileName": "DSC01019.jpg", "contentHash": "blake3:…" | null, "fileSize": 123 | null,
                       "collectionId": "<uuid>" | null, "createdAt": "<ISO>" } ], "next": "<photoId>" | null }`

- Ordered by id; `next` is the `after` of the following page, null on the last. `limit` 1–1000 (default 500;
  400 otherwise), `after` a uuid (400 otherwise).
- Only for an edition the token's user may upload to (as presigned-url: edition manager or approved edition
  access); an unknown edition or one they can't upload to is 404 `{ "error": "Edition not found" }`.
- What an uploader needs to match its local files to the gallery: `fileName` is the name the photo was sent as
  (`DSC01019.jpg` for a render of `DSC01019.ARW`).

### Replacing a photo's file

presigned-url and confirm-upload take `"replacesPhotoId": "<photo uuid>"` per file. A replacement needs a
`contentHash` (400 `File "<name>": a replacement needs a contentHash`); a photo may be replaced once per request
(400 otherwise); the id must be a uuid (400).

`POST /api/photos/presigned-url` per file `{ "fileName", "fileType", "fileSize", "contentHash", "replacesPhotoId" }`
- → `{ …, "replacesPhotoId", "uploadUrl", "key" }`: the key is the usual deterministic one for the new hash, so it
  never collides with the photo's current object.
- → `{ …, "replacesPhotoId", "existing": { "photoId": "<that photo>" } }` when the photo already has this
  `contentHash`: nothing to upload (idempotent: a retried replacement after a lost answer lands here).
- 404 `{ "error": "Photo <id> not found" }` for the whole request when the photo isn't in `editionId` (another
  gallery's photo, a deleted one, or one the user can't see: never 403).
- 409 `{ "error": "File \"<name>\": this file is already photo <other> in the edition", "photoId": "<other>" }`
  when the hash is another photo of the edition (a hash is unique per edition; replacing would make two
  identical photos).
- Quota: a replacement counts only what it grows by (`max(0, new size − current size)`).

`POST /api/photos/confirm-upload` per file `{ …, "key", "contentHash", "replacesPhotoId", "metadata"? }`
- → `{ "fileName", "status": "success", "photoId": "<the same id>", "replaced": true }`: the photo's row now holds
  the new file. Kept: id, edition, `collection_id`, bracket membership (`photo_bracket_photos`), downloads,
  favourites, `uploaded_by`, storage attribution, `created_at` and the capture time (until EXIF is read again,
  unless `metadata.capturedAt` is sent), title/description unless sent. Changed: `r2_key`, `file_name`,
  `file_size` and `mime_type` (from the stored object, as for a new upload), `content_hash`,
  `metadata_source = 'siftshot'`. Cleared so they regenerate: `thumbnail_r2_key`, `width`/`height`,
  `ai_analyzed_at`, `ai_description`; and the supplied set is the replacement's (`ai_tags` ← keywords,
  `ai_quality_score`, `ai_faces_detected`/`face_boxes`, `people_names`, `capture_offset_minutes`: a value not
  sent again is cleared).
- → `{ …, "photoId", "unchanged": true }` when the photo already has this hash: nothing changes, nothing is queued
  (a stray object uploaded under another key is deleted).
- → `{ "status": "error", "error": "This file is already photo <other> in the edition" }` for a hash that is
  another photo's (the uploaded object is deleted); `"Uploaded file not found in storage"` as for a new upload;
  `"The photo changed while replacing it; try again"` when another replacement won the race (the update only
  applies while the row still points at the file it read).
- 404 for the whole request when a `replacesPhotoId` isn't in `editionId`, as presign.
- The row is updated as the token's user (RLS: the photo's uploader or an edition manager); after it, the old
  original and thumbnail are deleted from R2 best-effort (an R2 failure leaves an orphan, never a half-replaced
  photo). Storage usage moves by the size difference (the photo count is unchanged).
- The photo is queued again with the same message as confirm-upload (`supplied` carries the replacement's
  metadata), so EXIF, dimensions, the thumbnail and (if allowed) AI labels come back from the new file.
- Brackets: without `metadata.bracket` the photo stays in its brackets. With one, the consumer files it there and
  takes it out of any other supplied (and AI) bracket, so it moves; brackets made by hand on the web keep it.
  Re-filing the bracket it is already in links it once.
- No schema change (no migration).

### Siftshot's side

- `Publisher::edition_photos` (`RemotePhoto`: id, file name, content hash, size, created); `Prepared.replaces` and
  `ItemState.replaces` (kept for resume) send `replacesPhotoId`; `Outcome::Done.replaced`, `Report.replaced`.
- `publish::records`: `publish-records.json` beside the settings (beside `publish-jobs/`), one record per
  (server, gallery, local photo path) → remote photo id + the key it went with + its name, written after every
  batch for each photo that's in the gallery (sent, already there, replaced). Not in the library's `.siftshot`:
  a photo moved since is found by its name.
- `publish::replace::plan`: a local photo matches its record (while that photo is still in the gallery), else a
  gallery photo by file stem, ignoring case (several with one name: the oldest); each gallery photo matches one
  local photo. Then: its key already in the gallery → skip; matched with a new key → replace; else new.
  `publish::gather::content_key` gives the key without rendering.
- CLI: `publish nexxara upload --edition ID --picks DIR --send full --replace [--dry-run] [--bracket "…"]`:
  a `plan` line (each photo new / replace / skip, how it matched, counts); skipped photos don't go; `--bracket` /
  `--brackets` still give new photos their bracket, and a replaced photo keeps its own unless one of them names a
  bracket for it (it moves there). `--dry-run` reads the gallery and sends nothing (without `--replace` it plans
  changed photos as new, as `upload` sends them). `publish nexxara match --edition ID --picks DIR [--send full]
  [--dry-run]`: the same matching, and remembers the matches (backfill for a gallery uploaded before records).
- The fake (`publish::fake`) lists photos and replaces in place (`seed_photo` puts one in a gallery as if from
  the web).
- The app's Publish sheet (stream UICLUB): a **Bracket** field (free text; the brackets Siftshot sent to that
  gallery before are offered, the last one filled in: Settings `publish.brackets`, per edition id, last used
  first, at most 12; the device API doesn't list a gallery's brackets, so ones made on the web aren't offered),
  a **Replace photos already in the gallery that changed** switch (`--replace`; on by default when the gallery
  already has photos from Siftshot: a record, or a photo with a `blake3:` key), and a summary before sending
  (new / to replace / already there and not sent, as `--dry-run`; the `publish_plan` command, the library's
  `replace::plan_against`, shared with the CLI). Unchanged photos aren't sent; a gallery that can't be read
  first (offline) sends everything, as before. "What to send" starts at "Full-size JPEG with your edits" when
  any chosen photo has an edit.

## Contract v1.3 (additive; Nexxara has it, Siftshot doesn't use it yet)

- confirm-upload's `files[]` take `"featured": true | false`: the confirmed photo is featured in the company
  portfolio (or not). The gallery's team only: anyone else sending it gets 403 `Only the gallery's team can
  feature photos` for the whole request.
- `POST /api/device/editions/{id}/photos/featured` (Bearer; a cookie session works too) body
  `{ "photoIds": ["<uuid>", …], "featured": true | false }` (1–500 ids) → 200 `{ "featured", "photoIds" }`:
  photos already in the gallery, all or nothing (404 naming the first that isn't in it); 404 for a gallery the
  caller can't upload to, 403 for a contributor not on its team. Idempotent.
- The gallery's photos (`GET /api/device/editions/{id}/photos`) carry `"featured": true | false`.
- `POST /api/device/editions` takes `"accessMode": "signed_in" | "public"` (default `signed_in`; password
  galleries are set up on the web; ignored for a gallery that exists: its mode is the owner's) and answers with
  the gallery's `accessMode` (`public` | `password` | `signed_in`).
