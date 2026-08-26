import { defineConfig } from "vite";

// Tauri expects a fixed dev server port, disable HMR websocket.
// The frontend is intentionally tiny: tray window is not the main UI.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: "es2021",
    outDir: "dist",
  },
});