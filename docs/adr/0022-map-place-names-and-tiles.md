# 0022. The map: GeoNames place names as a component, OpenStreetMap tiles on by default, an offline outline

Date: 2026-11-29 · Status: accepted (tiles on by default: the owner's choice, 2026-11-29)

## Context

ADR 0019 put "Map / GPS: photos on a map, place names from GPS (GeoNames as a downloaded component), place
tagging" in scope. Until now Shotseer read no GPS at all: the places search finds (stream G) came only from
IPTC City/State/Country typed by the user or carried in from a Lightroom sidecar, and exports never write GPS
(stream D). Three things had to be decided: where place names come from, what the map is drawn on, and how a
place is written so Lightroom sees it.

## Decision

**1. Where a photo was taken.** A sidecar's `exif:GPSLatitude`/`GPSLongitude` wins (what Lightroom's Map module
writes when a location is set or corrected there), then the file's own: the EXIF GPS block of RAW, JPEG and HEIF
(`media::Meta::gps`), and for clips the Sony `<clip>M01.XML` `ExifGPS` group, else the MP4's ISO 6709 location
(`moov/udta/©xyz` from phones, DJI and GoPro; QuickTime's `location.ISO6709` item). 0,0 is no fix. The catalog
keeps it per file (`catalog::Record::gps`, re-read when the file or its sidecar changes), so the map and searches
never read photos. No new per-photo store: location is read from files, and a tagged place goes into the existing
`iptc.json` store (ADR 0020), which already follows renames, moves and sync.

**2. Place names: GeoNames `cities1000` as the "Place names" component (CC BY 4.0).** About 165 000 populated places
of 1000 people or more with their first-level division and country (`admin1CodesASCII.txt`, `countryInfo.txt`),
about 11 MB to download. `cities500` adds a quarter more villages for a quarter more download; `cities1000` names
the town for nearly every photo and keeps the index small. At install the dump is built into one file,
`places.idx` (places in one-degree grid cells, 1e-5° coordinates, names with their ASCII forms; about 6 MB), and the
downloads are deleted. A lookup reads only the cells within reach (30 km for tagging; across the dateline and near
the poles too): microseconds, no network, ever. GeoNames publishes no checksums, so each file is checked against
the size its server announces (the same fallback as the osxexperts ffmpeg) and the build refuses a file that yields
no place (a captive portal's page, a wrong file); the version is the cities file's Last-Modified day. Without the
component nothing is named and tagging asks for the download; GPS, the map and everything else still work
(ADR 0001: degrade). The credit is in `ATTRIBUTION.txt` beside the index, under the map, in Settings'
acknowledgements and in THIRD_PARTY_NOTICES.

**3. Tagging writes Lightroom's own fields, never over a place.** `places::tag_many` fills IPTC City, State,
Country and Country Code (`photoshop:City`/`State`/`Country`, `Iptc4xmpCore:CountryCode` in the sidecar) from the
nearest town within 30 km, and Sublocation (`Iptc4xmpCore:Location`) when the photo is in a part of that town
GeoNames names (`PPLX`, within 3 km and nearer than the town's centre: "Baixa", Lisbon; "Bondi Beach", Sydney),
as Lightroom's own address lookup does. A photo that already has any place (Sublocation, City, State or Country) is left
alone, whoever set it: the user in Shotseer, Lightroom or another app in the sidecar, or the file's own XMP
(JPEG). Nothing further than 30 km from a town is named. The app's Map view tags the selection (or what the grid
shows) with "Tag places"; the CLI is `shotseer places tag <photos or folders> [--dry-run] [--json]`.

**4. The map is drawn by Shotseer, on OpenStreetMap tiles by default.** No map library: an SVG with Web
Mercator maths, clusters as real buttons (named, focusable, over 24 px), pan and wheel zoom, about 300 lines of
Svelte; no new npm or Cargo dependency. Under the tiles is a bundled outline of the world's land (Natural Earth
1:110m, public domain, simplified to 37 KB), which is the whole map offline or with tiles off.

Tiles are OpenStreetMap's standard layer (`tile.openstreetmap.org`), **on by default, the owner's choice**,
switchable off in Settings (`map.tiles`; `map.tile_url` holds the server). The OSMF tile usage policy (read
2026-11-29) doesn't forbid a distributed app; it asks how the tiles are used, and Shotseer follows it:
- requests go through the app's `tile://` protocol to Rust (`places::tiles`), never from the web page, with an
  honest User-Agent naming Shotseer and its repository, and nothing about the user;
- only tiles on screen are asked for (no prefetching, no "download this area", no bulk or offline packs);
- at most two requests at a time;
- a local cache (`<cache>/shotseer/map-tiles`) honours `Cache-Control` with the policy's 7-day floor, revalidates
  stale tiles with `If-None-Match`, and serves a stale tile when offline;
- "© OpenStreetMap contributors" is always visible on the map, linked to openstreetmap.org/copyright.
A tile's address says which area is being looked at, so with tiles on the tile server learns roughly where the
user is browsing; it never learns which photos exist or where they were taken beyond that, and turning tiles off
stops every request. A UI test instance asks only loopback servers. OpenFreeMap (OSM data, no key, no limits) was
considered and kept as the fallback should OSMF's terms change; it serves vector tiles only, which would need a
renderer (MapLibre, a new dependency) for no gain while raster tiles are allowed.

**5. Search.** `find::parse` reads "in Lisbon", "near Sydney" and "around São Paulo" into `Query.near` (the most
populous place of that name: 6 to 25 km by size for "in", 50 km for "near"), matched by GPS or by the IPTC place
someone wrote. A small place needs its capital letter ("kids in rain" isn't Rain, Bavaria); a big city doesn't.
Without the component these stay words, which still find IPTC places.

## Consequences

- One new component row, `place-names`; one new view (Map, in the sidebar); one Settings switch; `shotseer places
  status|lookup|find|list|tag` (all `--json`).
- The catalog version moved to 3 (rebuilt once, ADR 0001).
- Left for later: countries as search places ("in Portugal": today words that match IPTC Country), streets and
  landmarks as sublocations (GeoNames' cities name towns and their parts only), writing GPS into exports (stream D's choice stays:
  never), placing photos without GPS by dragging them onto the map, and a GPX track log to place a day's photos.
