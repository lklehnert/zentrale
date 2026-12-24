import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests",
  workers: 1,
  timeout: 60000,
  forbidOnly: Boolean(process.env.CI),
  reporter: process.env.CI
    ? [
        ["line"],
        ["github"],
        ["html", { open: "never" }],
        ["json", { outputFile: "artifacts/playwright-results.json" }],
      ]
    : "list",
  use: {
    baseURL: process.env.ZENTRALE_E2E_URL ?? "http://127.0.0.1:18080",
    headless: true,
    colorScheme: "dark",
    // Keep page.route and request observers in control of mocked API calls.
    // Tests that exercise a service worker opt in explicitly.
    serviceWorkers: "block",
    launchOptions: {
      executablePath: process.env.CHROMIUM_PATH,
      args: ["--no-sandbox", "--disable-dev-shm-usage"],
    },
    screenshot: "only-on-failure",
  },
  webServer: process.env.ZENTRALE_E2E_URL
    ? undefined
    : {
        command:
          process.env.ZENTRALE_E2E_SERVER_COMMAND ??
          "npm run build:browser && cd ../backend && go run -tags native_test_ssh . -addr 127.0.0.1:18080 -db :memory: -frontend ../frontend/dist",
        url: "http://127.0.0.1:18080",
        reuseExistingServer: false,
        timeout: 600000,
      },
});
