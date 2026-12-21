import { fileURLToPath } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

/** Vite minifies scripts and styles, but leaves the page itself as it is. */
const minifyPage: Plugin = {
  name: "minify-page",
  apply: "build",
  transformIndexHtml: { order: "post", handler: (html) => html.replace(/>\s+</g, "><").trim() },
};

const server = process.env.REOXIDE_SERVER ?? "http://localhost:8090";

export default defineConfig({
  plugins: [react(), tailwindcss(), minifyPage],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  build: {
    // Embedded by crates/webui. public/.gitkeep keeps the folder there for a fresh clone.
    outDir: "crates/webui/dist",
    emptyOutDir: true,
    target: "baseline-widely-available",
    // Small fonts would become data addresses, which the content security policy does not allow.
    assetsInlineLimit: (file) => (file.endsWith(".woff2") ? false : undefined),
  },
  server: {
    proxy: {
      "/api": { target: server, changeOrigin: true },
      "/d/": { target: server, changeOrigin: true },
    },
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    setupFiles: ["src/test/setup.ts"],
    restoreMocks: true,
    // Only stops a test that hangs. Under coverage on a busy CI machine the longest take a few
    // seconds, so the default of five made them fail now and then.
    testTimeout: 30_000,
    // Only measured with --coverage.
    coverage: {
      include: ["src/**/*.{ts,tsx}"],
      exclude: ["src/api/types/**", "src/test/**"],
      reporter: ["text-summary", "json-summary", "lcovonly"],
      reportsDirectory: "coverage/frontend",
    },
  },
});
