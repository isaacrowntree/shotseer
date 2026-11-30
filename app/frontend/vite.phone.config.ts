import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";

// The phone library's web app (src/phone, ADR 0024) → app/dist-phone, which the app embeds and its
// phone server serves. Its own build: none of the desktop's code or Tauri's runtime goes with it.
export default defineConfig({
  root: "src/phone",
  publicDir: "public",
  plugins: [svelte({ configFile: fileURLToPath(new URL("./svelte.config.js", import.meta.url)) })],
  clearScreen: false,
  build: { outDir: "../../../dist-phone", emptyOutDir: true, target: "es2022", sourcemap: false, assetsInlineLimit: 0 },
});
