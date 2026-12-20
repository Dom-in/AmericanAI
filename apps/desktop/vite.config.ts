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
  },
  build: {
    target: "es2022",
    sourcemap: false,
    // The bundle is loaded from disk inside the app, not over a network.
    chunkSizeWarningLimit: 900,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
    // Style tests read CSS as text (?raw); CSS imported by components stays unprocessed.
    css: { include: [/tokens\.css/, /\.css\?raw$/] },
    // Tests read these two stylesheets as text (?raw); other CSS stays unprocessed.
    css: { include: [/tokens\.css/, /avatar\.css/] },
  },
});
