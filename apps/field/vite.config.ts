import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // `tauri android dev` sets the address the phone can reach.
  server: { port: 5183, strictPort: true, host: process.env.TAURI_DEV_HOST ?? "localhost" },
  preview: { port: 4183, strictPort: true },
  build: { target: "es2022" },
});
