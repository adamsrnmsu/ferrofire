import { defineConfig } from "@playwright/test";

declare const process: { env: Record<string, string | undefined> }; // no @types/node here

// The studio runs in a container on 127.0.0.1:17654 (make web-e2e); Chrome is the host's own (CI uses Playwright's Chromium).
export default defineConfig({
  testDir: "e2e",
  workers: 1, // every spec shares one studio and one models directory
  timeout: 60_000,
  reporter: "list",
  use: { baseURL: "http://127.0.0.1:17654", trace: "retain-on-failure", ...(process.env.CI ? {} : { channel: "chrome" }), viewport: { width: 1600, height: 1000 } },
});
