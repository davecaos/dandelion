import { defineConfig, devices } from "@playwright/test";

const url = "http://localhost:4173";
// @ts-expect-error process is a nodejs global
const chromiumEnabled = Boolean(process.env.PLAYWRIGHT_CHROMIUM);
const projects = [
  {
    name: "webkit",
    // The app runs on WebKit on macOS.
    use: { ...devices["Desktop Safari"] },
  },
  ...(chromiumEnabled
    ? [
        {
          name: "chromium",
          // Mirrors WebView2 / Chromium rendering for Windows and Linux checks.
          use: { ...devices["Desktop Chrome"] },
        },
      ]
    : []),
];

export default defineConfig({
  testDir: "e2e",
  fullyParallel: true,
  use: { baseURL: url },
  projects,
  webServer: { command: "npm run build && npm run preview", url },
});
