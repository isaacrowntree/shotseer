// Unit tests for the phone library's page logic (src/phone/logic.ts, ADR 0024): pairing codes from
// the QR code's address, share addresses and options, swipes, zoom, file types, the timeline's
// layout and fetching, install routes and resuming. Then its service worker and build steps
// (phone-sw-test.mjs). Run by `cargo xtask check`.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const src = readFileSync(fileURLToPath(new URL("../src/phone/logic.ts", import.meta.url)), "utf8");
const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const L = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

// The code travels in the fragment and reads as the computer compares it.
assert.equal(L.codeFromHash("#code=7kq2m-x9d4r"), "7KQ2MX9D4R");
assert.equal(L.codeFromHash("#x=1&code=ABCDEFGHJK"), "ABCDEFGHJK");
assert.equal(L.codeFromHash(""), null);
assert.equal(L.codeFromHash("#code=<script>"), null);
assert.equal(L.normaliseCode(" o1l-I "), "0111");

// 2048 px without watermarks unless chosen; clips go as they are.
const base = "/m/s/p.abc?d=dev&x=1&s=sig";
assert.equal(L.shareUrl(base, false, { size: "2048", watermark: false }), `${base}&size=2048&wm=0`);
assert.equal(L.shareUrl(base, false, { size: "full", watermark: true }), `${base}&size=full&wm=1`);
assert.equal(L.shareUrl("/m/c/v.abc?d=1", true, { size: "full", watermark: true }), "/m/c/v.abc?d=1");

assert.equal(L.mimeOf("DSC01019.jpg"), "image/jpeg");
assert.equal(L.mimeOf("C0001.MP4"), "video/mp4");
assert.equal(L.mimeOf("clip.MOV"), "video/quicktime");

// A swipe is fast, mostly sideways and far enough.
assert.equal(L.swipe(-120, 10, 200), "next");
assert.equal(L.swipe(120, -10, 200), "prev");
assert.equal(L.swipe(30, 0, 200), null);
assert.equal(L.swipe(-120, 100, 200), null);
assert.equal(L.swipe(-120, 0, 2000), null);
assert.equal(L.clampZoom(0.4), 1);
assert.equal(L.clampZoom(9), 6);

assert.equal(L.bytes(830_000_000), "830 MB");
assert.equal(L.bytes(2_400_000_000), "2.4 GB");
assert.deepEqual(L.dayTitle("2026-11-08 Fiesta del Sol"), { title: "Fiesta del Sol", date: "8 Nov 2026" });
assert.deepEqual(L.dayTitle("2026-11-08"), { title: "8 Nov 2026", date: "" });
assert.equal(L.canShareFiles(undefined, []), false);
assert.equal(L.canShareFiles({ canShare: () => { throw new Error("no"); } }, []), false);
assert.equal(L.canShareFiles({ canShare: () => true }, []), true);
assert.ok(L.MAX_SHARE >= 1 && L.MAX_SHARE <= 20);

// ---------- the timeline ----------

const days = [["2026-11-08", 5], ["2026-10-01", 1], ["2025-12-31", 8]];
const l = L.layout(days, 4, 400); // 100 px tiles
assert.equal(l.total, 14);
// A header per day, then rows of four: 1 + 2, 1 + 1, 1 + 2.
assert.deepEqual(l.rows.map((r) => (r.kind === "day" ? "D" : r.count)), ["D", 4, 1, "D", 1, "D", 4, 4]);
assert.equal(l.height, 3 * L.DAY_HEADER + 5 * 100);
assert.deepEqual(l.days.map((d) => d.start), [0, 5, 6]);
// Finding rows: a binary search that agrees with a walk.
for (let y = 0; y < l.height; y += 7) {
  const walk = l.rows.findIndex((r) => r.y + r.h > y);
  assert.equal(L.rowAt(l, y), walk, `row at ${y}`);
}
assert.deepEqual(L.visible(l, 0, 10, 0), [0, 0]);
assert.deepEqual(L.visible(L.layout([], 4, 400), 0, 100), [0, -1]);
// The same shot on top after the columns change: its row (its day's header for a day's first).
assert.equal(L.yOf(l, 6), l.rows[5].y, "shot 6 starts its day: land on the header");
assert.equal(L.yOf(l, 4), l.rows[2].y);
assert.equal(L.yOf(l, 13), l.rows[7].y);
assert.equal(L.dayOf(l, 5).day, "2026-10-01");
assert.equal(L.dayOf(l, 13).day, "2025-12-31");
assert.equal(L.dayLabel("2026-11-08"), "Sun 8 Nov 2026");
assert.equal(L.dayLabel("0000-00-00"), "Unknown date");
assert.equal(L.monthLabel("2026-11-08"), "November 2026");
assert.deepEqual(L.months(l).map((m) => m.label), ["November 2026", "October 2026", "December 2025"]);
// The scrubber: the track's ends are the timeline's ends.
assert.equal(L.scrubY(0, 5000, 800), 0);
assert.equal(L.scrubY(1, 5000, 800), 4200);
assert.equal(L.scrubY(2, 5000, 800), 4200);
assert.equal(L.scrubY(0.5, 500, 800), 0);
// Pinch: spread for bigger tiles (fewer columns), kept between 2 and 7.
assert.equal(L.pinchCols(4, 2), 2);
assert.equal(L.pinchCols(4, 0.5), 7);
assert.equal(L.pinchCols(4, 1.1), 4);
assert.equal(L.pinchCols(3, 0), 3);
// Drag-select: from the first tile touched, either way, never more than can be shared.
assert.deepEqual(L.dragRange(3, 6, 10), [3, 4, 5, 6]);
assert.deepEqual(L.dragRange(6, 3, 10), [6, 5, 4, 3]);
assert.deepEqual(L.dragRange(0, 50, 10).length, 10);
// What to fetch: a day's start by date, then onwards by cursor; nothing once it's all here.
const have = new Set([0, 1, 2, 3]);
const cursors = new Map([[4, "c4"]]);
assert.deepEqual(L.nextFetch(l, (p) => have.has(p), cursors, 0, 4), { pos: 4, after: "c4" });
assert.deepEqual(L.nextFetch(l, (p) => have.has(p), cursors, 6, 9), { pos: 6, at: "2025-12-31" });
assert.deepEqual(L.nextFetch(l, (p) => have.has(p), new Map(), 2, 4), { pos: 0, at: "2026-11-08" }, "no cursor: the day from its top");
assert.equal(L.nextFetch(l, () => true, cursors, 0, 13), null);
assert.equal(L.nextFetch(l, () => false, cursors, 20, 30), null, "past the end");
// Picks only unless this paired phone chose All.
assert.equal(L.picksFrom(null), true);
assert.equal(L.picksFrom("picks"), true);
assert.equal(L.picksFrom("all"), false);
assert.notEqual(L.picksKey("dev1"), L.picksKey("dev2"));
assert.equal(L.shotWords({ name: "DSC1", video: false, flag: "pick", rating: 2, label: null, edited: true }), "DSC1, photo, Pick, 2 stars, edited");

// ---------- the installed app ----------

// Swipe back: past a third of the width, or a flick.
assert.equal(L.swipeBack(140, 0.1, 390), true);
assert.equal(L.swipeBack(60, 0.8, 390), true);
assert.equal(L.swipeBack(60, 0.2, 390), false);
assert.equal(L.swipeBack(10, 2, 390), false);
// Install routes (Rampset's table, iPhone and Android).
const UA = {
  iosSafari: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
  iosChrome: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0 Mobile/15E148 Safari/604.1",
  iosInstagram: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 Instagram 350.0",
  ipad: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15",
  android: "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36",
  androidWebview: "Mozilla/5.0 (Linux; Android 15; Pixel 9; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/131.0 Mobile Safari/537.36",
};
const env = (userAgent, o = {}) => ({ userAgent, maxTouchPoints: 5, canPrompt: false, standalone: false, ...o });
assert.equal(L.installRoute(env(UA.iosSafari)), "ios");
assert.equal(L.installRoute(env(UA.iosChrome)), "ios");
assert.equal(L.installRoute(env(UA.iosInstagram)), "in-app-ios");
assert.equal(L.installRoute(env(UA.ipad)), "ios", "iPadOS says Mac; touch points tell");
assert.equal(L.installRoute(env(UA.ipad, { maxTouchPoints: 0 })), null, "a real Mac: nothing");
assert.equal(L.installRoute(env(UA.android, { canPrompt: true })), "prompt");
assert.equal(L.installRoute(env(UA.android)), null, "Chrome before its prompt: say nothing");
assert.equal(L.installRoute(env(UA.androidWebview, { canPrompt: true })), "in-app-android");
assert.equal(L.installRoute(env(UA.iosSafari, { standalone: true })), null, "the installed app never offers itself");
// Coming back from the background.
assert.equal(L.onResume(1000, 60_000), "nothing");
assert.equal(L.onResume(L.RECHECK_AFTER, 60_000), "check");
assert.equal(L.onResume(0, L.RELOAD_AFTER), "reload");

console.log("phone-test: pairing codes, share addresses, gestures, names, the timeline and installing are in order");
await import("./phone-sw-test.mjs");
