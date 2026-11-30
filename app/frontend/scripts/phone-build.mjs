// The phone library's build steps after Vite (vite.phone.config.ts): iOS launch screens, and the
// service worker stamped with this build's version and its list of files to keep (sw.js
// `VERSION`, `PRECACHE`). Tested by scripts/phone-test.mjs.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { deflateSync } from "node:zlib";

/** The page's colour (manifest background_color, index.html theme-color). */
export const BACKGROUND = [0x1a, 0x1b, 0x1d];

/** iPhones' screens in points and their scale (portrait): iOS shows the matching launch screen while
 * a Home Screen app starts, instead of a white flash. Keep index.html's links in step (`splashLinks`). */
export const SPLASH = [
  [440, 956, 3], // 16 Pro Max, 17 Pro Max
  [420, 912, 3], // Air
  [402, 874, 3], // 16 Pro, 17, 17 Pro
  [430, 932, 3], // 14 Pro Max, 15 Plus/Pro Max, 16 Plus
  [393, 852, 3], // 14 Pro, 15, 15 Pro, 16
  [428, 926, 3], // 12/13 Pro Max, 14 Plus
  [390, 844, 3], // 12, 13, 14
  [375, 812, 3], // X, XS, 11 Pro, 12/13 mini
  [414, 896, 2], // XR, 11
  [375, 667, 2], // SE
];

export function splashName([w, h, s]) {
  return `/splash-${w * s}x${h * s}.png`;
}

/** The `<link rel="apple-touch-startup-image">` tags for index.html. */
export function splashLinks() {
  return SPLASH.map(
    (d) =>
      `<link rel="apple-touch-startup-image" href="${splashName(d)}" media="(device-width: ${d[0]}px) and (device-height: ${d[1]}px) and (-webkit-device-pixel-ratio: ${d[2]}) and (orientation: portrait)" />`,
  ).join("\n    ");
}

function crc32(buf) {
  let c = ~0;
  for (const b of buf) {
    c ^= b;
    for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
  }
  return ~c >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(td));
  return Buffer.concat([len, td, crc]);
}

/** A PNG of one colour (8-bit RGB): a few KB even at 1320×2868. */
export function solidPng(w, h, [r, g, b]) {
  const row = Buffer.alloc(1 + w * 3);
  for (let x = 0; x < w; x++) row.set([r, g, b], 1 + x * 3);
  const raw = Buffer.alloc(row.length * h);
  for (let y = 0; y < h; y++) row.copy(raw, y * row.length);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

function files(dir) {
  const out = [];
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) out.push(...files(p));
    else out.push(p);
  }
  return out;
}

/** Write the launch screens into `dir`, then stamp `dir/sw.js` with a version made from every
 * other file's content and the list of them, so a new build is a new worker with a new cache. */
export function finish(dir) {
  for (const d of SPLASH) writeFileSync(join(dir, splashName(d).slice(1)), solidPng(d[0] * d[2], d[1] * d[2], BACKGROUND));
  const sw = join(dir, "sw.js");
  const list = files(dir)
    .map((p) => "/" + relative(dir, p).split(sep).join("/"))
    .filter((p) => p !== "/sw.js")
    .sort();
  const h = createHash("sha256");
  for (const p of list) h.update(p).update(readFileSync(join(dir, p.slice(1))));
  const version = h.digest("hex").slice(0, 12);
  // The page itself is kept as "/" (index.html is its file).
  const precache = list.map((p) => (p === "/index.html" ? "/" : p));
  let src = readFileSync(sw, "utf8");
  src = stamp(src, version, precache);
  writeFileSync(sw, src);
  return { version, precache };
}

/** sw.js with its version and file list filled in. */
export function stamp(src, version, precache) {
  const out = src.replace(/const VERSION = "[^"]*";/, `const VERSION = ${JSON.stringify(version)};`).replace("/*PRECACHE*/ []", JSON.stringify(precache));
  if (out === src || !out.includes(JSON.stringify(version))) throw new Error("sw.js has no VERSION/PRECACHE to stamp");
  return out;
}
