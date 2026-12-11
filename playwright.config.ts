import { defineConfig, devices } from "@playwright/test";

/**
 * End-to-end and visual-golden configuration.
 *
 *   pnpm test:e2e                       run every spec at both acceptance sizes
 *   pnpm test:e2e --update-snapshots    (re)generate the golden screenshots
 *   pnpm test:e2e e2e/store.spec.ts     run one spec
 *   pnpm test:e2e --project=chromium-1040
 *
 * The suite drives `pnpm dev`, so the app runs in a plain browser with no Tauri
 * runtime. Every page detects that and renders its deterministic editorial /
 * fallback data instead of calling `invoke`, which is what the specs assert
 * against.
 */
export default defineConfig({
  testDir: "./e2e",
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  timeout: 45_000,
  expect: {
    timeout: 7_000,
    toHaveScreenshot: {
      animations: "disabled",
      caret: "hide",
      scale: "css",
      maxDiffPixelRatio: 0.01,
    },
  },
  reporter: process.env.CI ? [["github"], ["list"]] : [["list"]],
  // Failure artefacts land under an already-ignored path so the repo stays clean
  // without a .gitignore change.
  outputDir: "node_modules/.cache/playwright",
  // Golden files land in e2e/__screenshots__/<project>/<name>.png.
  snapshotPathTemplate: "{testDir}/__screenshots__/{projectName}/{arg}{ext}",
  use: {
    baseURL: "http://127.0.0.1:5173",
    colorScheme: "dark",
    screenshot: "only-on-failure",
    trace: "retain-on-failure",
  },
  projects: [
    {
      name: "chromium-1536",
      testIgnore: /compact\.spec\.ts$/,
      use: { ...devices["Desktop Chrome"], viewport: { width: 1536, height: 1024 } },
    },
    {
      name: "chromium-1040",
      testIgnore: /compact\.spec\.ts$/,
      use: { ...devices["Desktop Chrome"], viewport: { width: 1040, height: 700 } },
    },
    // A phone held sideways: the exact viewport an Android build reports on a
    // Pixel 8 (1080x2400 at 420dpi). It runs its own spec and nothing else, so
    // the goldens above can never gain a third baseline to keep in step.
    {
      name: "android-914",
      testMatch: /compact\.spec\.ts$/,
      use: {
        ...devices["Desktop Chrome"],
        viewport: { width: 914, height: 411 },
        deviceScaleFactor: 2.625,
        isMobile: true,
        hasTouch: true,
      },
    },
    // An iPhone 18 Pro held sideways, the only way iOS shows Orivo
    // (src-tauri/Info.ios.plist). Landscape gives it 62px of safe area on
    // both sides and 21px over the home indicator; no Chromium descriptor
    // carries that, so compact.spec.ts applies `safeAreaInsets` itself.
    {
      name: "iphone-874",
      testMatch: /compact\.spec\.ts$/,
      metadata: { safeAreaInsets: { top: 0, right: 62, bottom: 21, left: 62 } },
      use: {
        ...devices["Desktop Chrome"],
        viewport: { width: 874, height: 402 },
        deviceScaleFactor: 3,
        isMobile: true,
        hasTouch: true,
      },
    },
    // The smallest phone Orivo runs on, an iPhone SE held sideways: shorter
    // than the Pixel, and narrower than the 860px breakpoint drawn for desktop
    // windows dragged thin, which must never reach a phone.
    {
      name: "iphone-667",
      testMatch: /compact\.spec\.ts$/,
      use: {
        ...devices["Desktop Chrome"],
        viewport: { width: 667, height: 375 },
        deviceScaleFactor: 2,
        isMobile: true,
        hasTouch: true,
      },
    },
  ],
  webServer: {
    command: "pnpm dev --host 127.0.0.1 --port 5173",
    url: "http://127.0.0.1:5173",
    reuseExistingServer: true,
    timeout: 60_000,
    // Keep local `.env` Sentry DSNs from adding the feedback button to the
    // topbar during deterministic E2E runs (mirrors `vitest.config.ts`).
    env: { VITE_SENTRY_DSN: "" },
  },
});
