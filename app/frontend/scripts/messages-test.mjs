// Unit tests for failures in words (src/lib/problems.ts, ADR 0030): each kind of Problem is said with the
// action that failed, a said problem is its own sentence, cancelling isn't a failure, and anything else
// thrown (a string, an Error) still reads as words. Run by `cargo xtask check`.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const src = readFileSync(here("../src/lib/problems.ts"), "utf8");
const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const P = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

const problem = (kind, sentence = "", todo = "") => ({ kind, sentence, todo, detail: "No space left on device (os error 28)" });

let w = P.wordsOf("save the flag", problem("space"));
assert.equal(w.text, "Couldn't save the flag. The disk is full.");
assert.equal(w.todo, "Free some space, then Try again.");
assert.equal(w.detail, "No space left on device (os error 28)");

w = P.wordsOf("search", problem("said", "Set a photo library first."));
assert.equal(w.text, "Set a photo library first.", "a said problem is its own sentence");

w = P.wordsOf("install ffmpeg", problem("offline", "The download couldn't reach its site.", "Check your internet connection."));
assert.equal(w.text, "Couldn't install ffmpeg. The download couldn't reach its site.", "Rust's own words follow the action");

assert.equal(P.wordsOf("export", problem("cancelled")).text, "Cancelled.");
assert.match(P.wordsOf("rename the day", problem("other")).text, /^Couldn't rename the day\.$/);
assert.equal(P.problemText(problem("missing"), "open the photo"), "Couldn't open the photo. A file or drive it needs isn't there any more. Reconnect the drive, or Try again if it moved.");

// Anything else thrown.
assert.equal(P.problemOf("The card isn't in the reader any more.").kind, "said");
assert.equal(P.wordsOf("eject", new Error("boom")).text, "Couldn't eject.");
assert.equal(P.problemOf(new Error("boom")).detail, "boom");

// Every kind Rust can send is either worded here or falls back to the action.
const kinds = [...readFileSync(here("../src/lib/bindings.ts"), "utf8").matchAll(/^"(\w+)"/gm)].map((m) => m[1]);
for (const k of ["offline", "stalled", "space", "denied", "missing", "busy", "damaged"]) {
  assert.ok(kinds.includes(k), `bindings.ts has ProblemKind ${k}`);
  assert.ok(P.wordsOf("do it", problem(k)).todo, `${k} says what to do`);
}
console.log("messages-test: failures in words ok");
