import { defineConfig, type Plugin } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";
// @ts-expect-error: a plain .mjs build script (tested by scripts/phone-test.mjs)
import { finish, splashLinks } from "./scripts/phone-build.mjs";

const outDir = fileURLToPath(new URL("../dist-phone", import.meta.url));

/** iOS launch screens linked from the page, and the service worker stamped with this build. */
function pwa(): Plugin {
  return {
    name: "shotseer-phone-pwa",
    apply: "build",
    transformIndexHtml: (html) => html.replace("<!--splash-->", splashLinks()),
    closeBundle: () => void finish(outDir),
  };
}

// The phone library's web app (src/phone, ADR 0024) → app/dist-phone, which the app embeds and its
// phone server serves. Its own build: none of the desktop's code or Tauri's runtime goes with it.
export default defineConfig({
  root: "src/phone",
  publicDir: "public",
  plugins: [svelte({ configFile: fileURLToPath(new URL("./svelte.config.js", import.meta.url)) }), pwa()],
  clearScreen: false,
  build: { outDir, emptyOutDir: true, target: "es2022", sourcemap: false, assetsInlineLimit: 0 },
});
