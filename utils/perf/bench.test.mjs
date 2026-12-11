/**
 * `node --test utils/perf/bench.test.mjs`
 *
 * Uses Node's built-in test runner (same pattern as utils/perf/bundle/measure-bundle.test.mjs)
 * so the benchmark stays zero-dependency and out of `pnpm test`.
 */
import assert from "node:assert/strict";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  collectBundleMetrics,
  collectCodeMetrics,
  formatComparison,
  parseCargoTestCount,
  parsePlaywrightPerf,
  parseRustDurationMs,
  parseRustPerf,
  parseVitestSummary,
} from "./bench.mjs";

test("collectCodeMetrics excludes tests, generated TS, and CSS tokens", async () => {
  const dir = await mkdtemp(join(tmpdir(), "orivo-bench-code-"));
  try {
    await mkdir(join(dir, "src", "generated"), { recursive: true });
    await mkdir(join(dir, "src", "styles", "tokens"), { recursive: true });
    await mkdir(join(dir, "src-tauri", "src"), { recursive: true });

    await writeFile(join(dir, "src", "app.ts"), "el.innerHTML = 'x';\n".repeat(1005));
    await writeFile(join(dir, "src", "app.test.ts"), "el.innerHTML = 'test';\n".repeat(1500));
    await writeFile(join(dir, "src", "generated", "catalog.ts"), "export const x = 1;\n".repeat(2000));
    await writeFile(join(dir, "src", "styles.css"), "a { color: #fff; background: rgba(0,0,0,0.5); }\n");
    await writeFile(join(dir, "src", "styles", "tokens", "tokens.css"), ":root { --bg: #111111; }\n");
    await writeFile(join(dir, "src-tauri", "src", "lib.rs"), "fn main() {}\n".repeat(1200));

    const metrics = await collectCodeMetrics(dir);

    assert.equal(metrics.tsFiles, 1);
    assert.equal(metrics.tsOver1000, 1);
    assert.equal(metrics.tsMaxFile, "src/app.ts");
    assert.equal(metrics.innerHtmlCount, 1005);
    assert.equal(metrics.rustFiles, 1);
    assert.equal(metrics.rustOver1000, 1);
    assert.equal(metrics.rustMaxFile, "src-tauri/src/lib.rs");
    assert.equal(metrics.cssHardcodedColors, 2);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("collectBundleMetrics identifies the index JS entry chunk and gzip totals", async () => {
  const dir = await mkdtemp(join(tmpdir(), "orivo-bench-bundle-"));
  try {
    await mkdir(join(dir, "assets"), { recursive: true });
    await writeFile(join(dir, "assets", "index-abc123.js"), "const a = 1;\n".repeat(400));
    await writeFile(join(dir, "assets", "store-xyz.js"), "const b = 2;\n".repeat(200));
    await writeFile(join(dir, "assets", "index-abc123.css"), "body { margin: 0; }\n".repeat(100));

    const bundle = await collectBundleMetrics(dir);

    assert.equal(bundle.jsChunks, 2);
    assert.ok(bundle.jsEntryKb > 0 && bundle.jsEntryKb < bundle.jsTotalKb);
    assert.ok(bundle.jsEntryGzipKb > 0 && bundle.jsEntryGzipKb < bundle.jsEntryKb);
    assert.ok(bundle.cssTotalGzipKb > 0);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("parsers extract Vitest, Playwright, and Rust perf numbers", () => {
  assert.deepEqual(
    parseVitestSummary("\x1B[32m Tests  1031 passed (1031)\x1B[0m"),
    { passed: 1031, total: 1031 },
  );

  assert.equal(
    parseCargoTestCount("test result: ok. 42 passed; 0 failed;\ntest result: ok. 8 passed; 0 failed;"),
    50,
  );

  assert.equal(parseRustDurationMs("4.60ms"), 4.6);
  assert.equal(parseRustDurationMs("450µs"), 0.45);
  assert.equal(parseRustDurationMs("1.2s"), 1200);

  const rustPerf = parseRustPerf(
    [
      "PERF catalog.load_with_migration              n=10000  min=    4.10ms median=    4.60ms max=    5.00ms",
      "PERF catalog.save_atomically                  n=10000  min=   10.20ms median=   11.50ms max=   12.80ms",
    ].join("\n"),
  );
  assert.deepEqual(rustPerf, { catalogLoad10kMs: 4.6, catalogSave10kMs: 11.5 });

  const web = parsePlaywrightPerf(
    [
      "PERF startup.shell (cold)             min=  139.69ms median=  139.69ms max=  139.69ms n=1",
      "PERF startup.hydrated_library (warm)  min=    5.07ms median=    5.83ms max=   19.39ms n=5",
      "PERF startup.js_heap_after_library         13.10 MB",
      "PERF navigate.store                   min=    3.00ms median=    4.20ms max=    5.10ms n=5",
      "PERF rail.long_tasks                   count=0 total=0.00ms",
    ].join("\n"),
  );
  assert.deepEqual(web, {
    startupShellColdMs: 139.69,
    startupHydratedWarmMs: 5.83,
    jsHeapMb: 13.1,
    navStoreMs: 4.2,
    railLongTasks: 0,
  });
});

test("formatComparison computes deltas and improvement markers", () => {
  const before = {
    meta: { commit: "aaa1111" },
    code: { tsMaxLoc: 9000 },
    bundle: { jsEntryGzipKb: 150 },
    build: { vitestPassed: 1000 },
  };
  const after = {
    meta: { commit: "bbb2222" },
    code: { tsMaxLoc: 450 },
    bundle: { jsEntryGzipKb: 180 },
    build: { vitestPassed: 1200 },
  };

  const md = formatComparison(before, after);
  assert.match(md, /Max TS file \(LOC\) \| 9000 LOC \| 450 LOC \| -8550 LOC \(-95\.0%\) ✓/);
  assert.match(md, /JS entry \(gzip\) \| 150 kB \| 180 kB \| \+30 kB \(\+20\.0%\) !/);
  assert.match(md, /Vitest tests \| 1000 \| 1200 \| \+200 \(\+20\.0%\) ✓/);
});
