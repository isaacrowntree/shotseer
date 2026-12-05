// The website's home page links its CSS and JS by a hash of their contents (site/index.html: home.css?v=…,
// home.js?v=…): Cloudflare caches them for a year in front of isaacrowntree.com, so a changed file needs a
// new address or visitors get the new page with the old styles. `--check` fails on a stale stamp.
//   node scripts/site-stamp.mjs [--check]
import { readFileSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";

const site = fileURLToPath(new URL("../../../site/", import.meta.url));
const check = process.argv.includes("--check");
const page = site + "index.html";
const html = readFileSync(page, "utf8");
let out = html;
for (const f of ["home.css", "home.js"]) {
  const h = createHash("sha1").update(readFileSync(site + f)).digest("hex").slice(0, 10);
  const re = new RegExp(`${f.replace(".", "\\.")}(\\?v=[0-9a-f]+)?"`, "g");
  if (!re.test(out)) throw new Error(`site/index.html doesn't link ${f}`);
  out = out.replace(re, `${f}?v=${h}"`);
}
if (out === html) console.log("site-stamp: up to date");
else if (check) { console.error("site-stamp: site/index.html links stale home.css/home.js: run `cargo xtask gen`"); process.exit(1); }
else { writeFileSync(page, out); console.log("site-stamp: wrote site/index.html"); }
