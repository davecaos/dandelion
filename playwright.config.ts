import { defineConfig, devices } from "@playwright/test";

const url = "http://localhost:4173";

export default defineConfig({
  testDir: "e2e",
  fullyParallel: true,
  // The app runs on WebKit on macOS.
  use: { ...devices["Desktop Safari"], baseURL: url },
  webServer: { command: "npm run build && npm run preview", url },
});
