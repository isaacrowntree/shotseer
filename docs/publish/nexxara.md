# Siftshot → Nexxara publishing API (contract v1)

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
`/api/photos/confirm-upload`. Every other route ignores it (scope = uploading). `last_used_at` updated.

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

Siftshot's live publishing sends each tethered frame that qualifies (picks by default) as an ordinary upload through
`presigned-url` + `confirm-upload` above, in batches of up to 10, with the same `contentHash` (so a frame retried after
a pause, a dropped connection or a restart is never added twice) and the same optional `metadata`. Nothing in contract
v1 changes. Possible additive follow-ons, not needed now: map a tether segment to a `collectionId` (the field exists;
Siftshot would need a route to list or create an edition's collections), and a Bearer route to remove a photo Siftshot
added (for a frame un-picked after it went).
