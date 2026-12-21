import { fileURLToPath, URL } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// Tauri expects a fixed port and reads the dev server's output, so keep it stable and quiet.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
    // LICENSE is in the repository root; Settings > About shows it.
    fs: { allow: [".", "../../LICENSE"] },
  },
  build: {
    target: "es2022",
    sourcemap: false,
    rolldownOptions: {
      // recovery.html is the window shown instead of the app after repeated failed starts.
      input: ["index.html", "recovery.html"].map((page) => fileURLToPath(new URL(page, import.meta.url))),
    },
    // The bundle is loaded from disk inside the app, not over a network.
    chunkSizeWarningLimit: 900,
  },
  test: {
    environment: "node",
    // Tests that load all eight languages are slow on a busy PC; 5 seconds is not enough there.
    testTimeout: 30_000,
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
    // Style tests read CSS as text (?raw); CSS imported by components stays unprocessed.
    css: { include: [/tokens\.css/, /\.css\?raw$/] },
  },
});
