import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false, // keeps Rust's error messages on screen
  server: {
    port: 1420, // the same as devUrl in tauri.conf.json
    strictPort: true,
    // Rust's build files are locked while it compiles, and watching a locked file stops Vite
    watch: { ignored: ["**/target/**", "**/crates/**", "**/src-tauri/**"] },
  },
  // Without css, Vitest gives tests an empty file instead of the stylesheet
  test: { dir: "src", css: true },
});
