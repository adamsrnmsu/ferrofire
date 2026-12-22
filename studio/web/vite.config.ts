import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  base: "/",
  plugins: [react()],
  build: { outDir: "dist", assetsDir: "assets" },
  // `npm run dev` proxies the API and the event stream to a studio on the default port
  server: { proxy: { "/api": "http://127.0.0.1:7654" } },
  test: { environment: "jsdom", include: ["src/**/*.test.ts"], setupFiles: ["src/testSetup.ts"] },
});
