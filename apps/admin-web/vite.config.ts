import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const proxy = {
  "/api/marketing": process.env.MARKETING_URL ?? "http://localhost:8090",
  "/api": process.env.API_URL ?? "http://localhost:8080",
};

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: { port: 5173, strictPort: true, proxy },
  preview: { port: 4173, proxy },
  build: { sourcemap: true, target: "es2022" },
});
