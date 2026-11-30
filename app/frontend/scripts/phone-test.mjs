// Unit tests for the phone library's page logic (src/phone/logic.ts, ADR 0024): pairing codes from
// the QR code's address, share addresses and options, swipes, zoom, file types. Run by `cargo xtask check`.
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

console.log("phone-test: pairing codes, share addresses, gestures and names are in order");
