import { defineConfig, devices } from "@playwright/test";

// Needs Docker, `npm run build` and `cargo build`. The setup starts everything else.
export default defineConfig({
  testDir: "e2e",
  globalSetup: "./e2e/setup.ts",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: [["list"], ["html", { open: "never" }]],
  use: {
    // The certificate of the ad server is made by the setup.
    ignoreHTTPSErrors: true,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    { name: "chromium", use: devices["Desktop Chrome"] },
    // Ads are shown in whatever browser visitors of a website have.
    { name: "firefox", use: devices["Desktop Firefox"], testMatch: "delivery.spec.ts" },
    { name: "webkit", use: devices["Desktop Safari"], testMatch: "delivery.spec.ts" },
  ],
});
