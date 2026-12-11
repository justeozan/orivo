#!/usr/bin/env node
/**
 * Concise Orivo benchmark for before/after refactor comparison.
 *
 * Covers the four pillars that move during the refactor:
 *   1. Structure  — god-file sizes, LOC, hardcoded CSS colors, innerHTML count
 *   2. Bundle     — JS entry chunk, JS/CSS totals (raw & gzip)
 *   3. Build/Test — typecheck, Vite build, Vitest (and Cargo with --rust)
 *   4. Runtime    — Playwright startup/nav/search/rail (and Rust catalog 10k with --rust)
 *
 * Usage:
 *   pnpm bench                                  # run and print summary
 *   pnpm bench -- --save utils/perf/baseline.json     # save snapshot
 *   pnpm bench -- --compare utils/perf/baseline.json  # run and diff against baseline
 *   pnpm bench -- --diff a.json b.json          # diff two saved snapshots
 *   pnpm bench -- --quick                       # skip Playwright (~15s)
 *   pnpm bench -- --rust                        # include cargo test + Rust 10k catalog bench
 */
import { execFileSync, spawnSync } from "node:child_process";
import { readFile, readdir, stat, writeFile } from "node:fs/promises";
import { extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { summarizeDist } from "./bundle/measure-bundle.mjs";

const ROOT = resolve(fileURLToPath(import.meta.url), "..", "..", "..");
const ANSI_RE = /\x1B\[[0-9;]*m/g;

export function stripAnsi(text) {
  return text.replace(ANSI_RE, "");
}

function countLines(text) {
  if (!text) return 0;
  return text.split(/\r?\n/).length;
}

async function walkFiles(dir, predicate) {
  const results = [];
  let entries;
  try {
    entries = await readdir(dir, { withFileTypes: true });
  } catch {
    return results;
  }
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "node_modules" || entry.name === "target" || entry.name === "dist") continue;
      results.push(...(await walkFiles(full, predicate)));
    } else if (predicate(full)) {
      results.push(full);
    }
  }
  return results;
}

function toPosix(path) {
  return path.split("\\").join("/");
}

/**
 * Static architecture/code-health metrics aligned with docs/plans/REFACTOR-PLAN.md.
 * Excludes tests and generated files from TS metrics, and excludes `src/styles/tokens/`
 * from hardcoded CSS color counts so token extraction moves the needle to 0.
 */
export async function collectCodeMetrics(rootDir = ROOT) {
  const srcDir = join(rootDir, "src");
  const rustDir = join(rootDir, "src-tauri", "src");

  const tsFiles = await walkFiles(srcDir, (file) => {
    const rel = toPosix(relative(srcDir, file));
    return (
      extname(file) === ".ts" &&
      !rel.endsWith(".test.ts") &&
      !rel.endsWith(".generated.ts") &&
      !rel.startsWith("generated/")
    );
  });

  let tsTotalLoc = 0;
  let tsMaxLoc = 0;
  let tsMaxFile = "";
  let tsOver1000 = 0;
  let innerHtmlCount = 0;
  for (const file of tsFiles) {
    const content = await readFile(file, "utf8");
    const loc = countLines(content);
    tsTotalLoc += loc;
    if (loc > tsMaxLoc) {
      tsMaxLoc = loc;
      tsMaxFile = toPosix(relative(rootDir, file));
    }
    if (loc > 1000) tsOver1000 += 1;
    innerHtmlCount += (content.match(/\.innerHTML\b/g) ?? []).length;
  }

  const rustFiles = await walkFiles(rustDir, (file) => extname(file) === ".rs");
  let rustTotalLoc = 0;
  let rustMaxLoc = 0;
  let rustMaxFile = "";
  let rustOver1000 = 0;
  for (const file of rustFiles) {
    const content = await readFile(file, "utf8");
    const loc = countLines(content);
    rustTotalLoc += loc;
    if (loc > rustMaxLoc) {
      rustMaxLoc = loc;
      rustMaxFile = toPosix(relative(rootDir, file));
    }
    if (loc > 1000) rustOver1000 += 1;
  }

  const cssFiles = await walkFiles(srcDir, (file) => {
    const rel = toPosix(relative(srcDir, file));
    return extname(file) === ".css" && !rel.startsWith("styles/tokens/");
  });
  let cssHardcodedColors = 0;
  const colorRe = /#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{4}|[0-9a-fA-F]{3})\b|\brgba?\s*\(/g;
  for (const file of cssFiles) {
    const content = await readFile(file, "utf8");
    cssHardcodedColors += (content.match(colorRe) ?? []).length;
  }

  return {
    tsFiles: tsFiles.length,
    tsTotalLoc,
    tsMaxLoc,
    tsMaxFile,
    tsOver1000,
    rustFiles: rustFiles.length,
    rustTotalLoc,
    rustMaxLoc,
    rustMaxFile,
    rustOver1000,
    cssHardcodedColors,
    innerHtmlCount,
  };
}

const round1 = (value) => Number(value.toFixed(1));
const round2 = (value) => Number(value.toFixed(2));

/** Bundle metrics reusing utils/perf/bundle/measure-bundle.mjs plus the entry JS chunk. */
export async function collectBundleMetrics(distDir) {
  const { totals, gzip } = await summarizeDist(distDir);
  const jsFiles = await walkFiles(distDir, (file) => extname(file) === ".js");

  let entryFile = jsFiles.find((file) => /(?:^|\/)index-[^/]+\.js$/.test(toPosix(file)));
  let entryRaw = 0;
  let entryGzip = 0;

  if (!entryFile && jsFiles.length > 0) {
    // Fallback to the largest JS chunk if the entry filename changes.
    let largest = { file: jsFiles[0], size: -1 };
    for (const file of jsFiles) {
      const { size } = await stat(file);
      if (size > largest.size) largest = { file, size };
    }
    entryFile = largest.file;
  }

  if (entryFile) {
    const buf = await readFile(entryFile);
    entryRaw = buf.length;
    entryGzip = gzipSync(buf).length;
  }

  return {
    jsEntryKb: round1(entryRaw / 1024),
    jsEntryGzipKb: round1(entryGzip / 1024),
    jsTotalKb: round1(totals.js / 1024),
    jsTotalGzipKb: round1(gzip.js / 1024),
    jsChunks: jsFiles.length,
    cssTotalKb: round1(totals.css / 1024),
    cssTotalGzipKb: round1(gzip.css / 1024),
  };
}

export function parseVitestSummary(output) {
  const clean = stripAnsi(output);
  const match = clean.match(/Tests\s+(\d+)\s+passed\s+\((\d+)\)/);
  if (!match) return { passed: null, total: null };
  return { passed: Number(match[1]), total: Number(match[2]) };
}

export function parseCargoTestCount(output) {
  const clean = stripAnsi(output);
  let passed = 0;
  let matched = false;
  for (const match of clean.matchAll(/test result:\s+ok\.\s+(\d+)\s+passed;/g)) {
    passed += Number(match[1]);
    matched = true;
  }
  return matched ? passed : null;
}

export function parseRustDurationMs(raw) {
  const match = raw.trim().match(/^([\d.]+)\s*(ns|µs|us|ms|s)$/);
  if (!match) return null;
  const value = Number(match[1]);
  switch (match[2]) {
    case "ns":
      return value / 1_000_000;
    case "µs":
    case "us":
      return value / 1_000;
    case "ms":
      return value;
    case "s":
      return value * 1_000;
    default:
      return null;
  }
}

export function parseRustPerf(output) {
  const clean = stripAnsi(output);
  const result = {};
  for (const line of clean.split(/\r?\n/)) {
    const match = line.match(
      /^PERF\s+(\S+)\s+n=(\d+)\s+min=\s*([\d.]+\S+)\s+median=\s*([\d.]+\S+)\s+max=\s*([\d.]+\S+)/,
    );
    if (!match) continue;
    const [, label, n, , medianRaw] = match;
    const medianMs = parseRustDurationMs(medianRaw);
    if (medianMs == null) continue;
    if (label === "catalog.load_with_migration" && n === "10000") {
      result.catalogLoad10kMs = round2(medianMs);
    } else if (label === "catalog.save_atomically" && n === "10000") {
      result.catalogSave10kMs = round2(medianMs);
    }
  }
  return result;
}

export function parsePlaywrightPerf(output) {
  const clean = stripAnsi(output);
  const web = {};
  const map = {
    "startup.shell (cold)": "startupShellColdMs",
    "startup.shell (warm)": "startupShellWarmMs",
    "startup.hydrated_library (cold)": "startupHydratedColdMs",
    "startup.hydrated_library (warm)": "startupHydratedWarmMs",
    "navigate.store": "navStoreMs",
    "navigate.game_detail": "navGameMs",
    "navigate.settings_plugins": "navSettingsPluginsMs",
    "search.library_filter (warm)": "searchWarmMs",
  };

  for (const line of clean.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith("PERF ")) continue;

    const heapMatch = trimmed.match(/^PERF\s+startup\.js_heap_after_library\s+([\d.]+)\s*MB/);
    if (heapMatch) {
      web.jsHeapMb = round2(Number(heapMatch[1]));
      continue;
    }

    const ltMatch = trimmed.match(/^PERF\s+rail\.long_tasks\s+count=(\d+)/);
    if (ltMatch) {
      web.railLongTasks = Number(ltMatch[1]);
      continue;
    }

    const timingMatch = trimmed.match(
      /^PERF\s+(.+?)\s+min=\s*([\d.]+)ms\s+median=\s*([\d.]+)ms\s+max=\s*([\d.]+)ms/,
    );
    if (timingMatch) {
      const key = map[timingMatch[1].trim()];
      if (key) web[key] = round2(Number(timingMatch[3]));
    }
  }
  return web;
}

function runTimed(cmd, args, cwd = ROOT) {
  const start = performance.now();
  const res = spawnSync(cmd, args, {
    cwd,
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
    env: { ...process.env, FORCE_COLOR: "0" },
  });
  const durationMs = Math.round(performance.now() - start);
  const combined = `${res.stdout ?? ""}\n${res.stderr ?? ""}`;
  if (res.status !== 0) {
    throw new Error(`Command failed (${cmd} ${args.join(" ")}):\n${combined.slice(-1500)}`);
  }
  return { durationMs, output: combined };
}

function readGitMeta(cwd = ROOT) {
  try {
    const commit = execFileSync("git", ["rev-parse", "--short", "HEAD"], { cwd, encoding: "utf8" }).trim();
    const branch = execFileSync("git", ["rev-parse", "--abbrev-ref", "HEAD"], { cwd, encoding: "utf8" }).trim();
    return { commit, branch };
  } catch {
    return { commit: "unknown", branch: "unknown" };
  }
}

export const METRICS = [
  // 1. Structure
  { group: "Structure", path: "code.tsMaxLoc", label: "Max TS file (LOC)", unit: "LOC", better: "lower" },
  { group: "Structure", path: "code.tsOver1000", label: "TS files > 1000 LOC", unit: "", better: "lower" },
  { group: "Structure", path: "code.rustMaxLoc", label: "Max Rust file (LOC)", unit: "LOC", better: "lower" },
  { group: "Structure", path: "code.rustOver1000", label: "Rust files > 1000 LOC", unit: "", better: "lower" },
  { group: "Structure", path: "code.cssHardcodedColors", label: "Hardcoded CSS colors", unit: "", better: "lower" },
  { group: "Structure", path: "code.innerHtmlCount", label: "innerHTML calls (src)", unit: "", better: "lower" },

  // 2. Bundle
  { group: "Bundle", path: "bundle.jsEntryKb", label: "JS entry (raw)", unit: "kB", better: "lower" },
  { group: "Bundle", path: "bundle.jsEntryGzipKb", label: "JS entry (gzip)", unit: "kB", better: "lower" },
  { group: "Bundle", path: "bundle.jsTotalGzipKb", label: "JS total (gzip)", unit: "kB", better: "lower" },
  { group: "Bundle", path: "bundle.cssTotalGzipKb", label: "CSS total (gzip)", unit: "kB", better: "lower" },

  // 3. Build & Tests
  { group: "Build/Test", path: "build.typecheckMs", label: "Typecheck", unit: "ms", better: "lower" },
  { group: "Build/Test", path: "build.viteMs", label: "Vite build", unit: "ms", better: "lower" },
  { group: "Build/Test", path: "build.vitestMs", label: "Vitest", unit: "ms", better: "lower" },
  { group: "Build/Test", path: "build.vitestPassed", label: "Vitest tests", unit: "", better: "higher" },
  { group: "Build/Test", path: "build.cargoTestMs", label: "Cargo test", unit: "ms", better: "lower" },
  { group: "Build/Test", path: "build.cargoTestPassed", label: "Rust tests", unit: "", better: "higher" },

  // 4. Runtime
  { group: "Runtime", path: "web.startupShellColdMs", label: "Shell (cold)", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.startupHydratedColdMs", label: "Library hydrated (cold)", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.startupHydratedWarmMs", label: "Library hydrated (warm)", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.jsHeapMb", label: "JS heap", unit: "MB", better: "lower" },
  { group: "Runtime", path: "web.navStoreMs", label: "Nav -> Store (warm)", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.navGameMs", label: "Nav -> Game detail (warm)", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.navSettingsPluginsMs", label: "Nav -> Settings/Plugins", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.searchWarmMs", label: "Local search (warm)", unit: "ms", better: "lower" },
  { group: "Runtime", path: "web.railLongTasks", label: "Rail long tasks", unit: "", better: "lower" },
  { group: "Runtime", path: "rustPerf.catalogLoad10kMs", label: "Catalog load 10k", unit: "ms", better: "lower" },
  { group: "Runtime", path: "rustPerf.catalogSave10kMs", label: "Catalog save 10k", unit: "ms", better: "lower" },
];

function getPath(obj, dotted) {
  return dotted.split(".").reduce((acc, part) => (acc == null ? undefined : acc[part]), obj);
}

function fmtVal(value, unit) {
  if (value == null) return "—";
  return unit ? `${value} ${unit}` : `${value}`;
}

export function formatReport(snapshot) {
  const lines = [
    `# Orivo Benchmark (${snapshot.meta.commit} @ ${snapshot.meta.branch} — ${snapshot.meta.date})`,
    "",
    "| Pilier | Métrique | Valeur |",
    "| --- | --- | ---: |",
  ];
  for (const metric of METRICS) {
    const val = getPath(snapshot, metric.path);
    if (val == null) continue;
    let extra = "";
    if (metric.path === "code.tsMaxLoc" && snapshot.code?.tsMaxFile) extra = ` (${snapshot.code.tsMaxFile})`;
    if (metric.path === "code.rustMaxLoc" && snapshot.code?.rustMaxFile) extra = ` (${snapshot.code.rustMaxFile})`;
    lines.push(`| ${metric.group} | ${metric.label}${extra} | ${fmtVal(val, metric.unit)} |`);
  }
  return lines.join("\n");
}

export function formatComparison(before, after) {
  const lines = [
    `# Orivo Benchmark Diff: ${before.meta.commit} -> ${after.meta.commit}`,
    "",
    "| Pilier | Métrique | Avant | Après | Delta |",
    "| --- | --- | ---: | ---: | ---: |",
  ];

  for (const metric of METRICS) {
    const a = getPath(before, metric.path);
    const b = getPath(after, metric.path);
    if (a == null && b == null) continue;

    let deltaStr = "—";
    if (typeof a === "number" && typeof b === "number") {
      const diff = round2(b - a);
      const sign = diff > 0 ? "+" : "";
      const pct = a !== 0 ? ` (${sign}${(((b - a) / a) * 100).toFixed(1)}%)` : "";
      let tag = "";
      if (diff !== 0) {
        const improved = metric.better === "lower" ? diff < 0 : diff > 0;
        tag = improved ? " ✓" : " !";
      }
      deltaStr = `${sign}${diff}${metric.unit ? ` ${metric.unit}` : ""}${pct}${tag}`;
    }

    lines.push(
      `| ${metric.group} | ${metric.label} | ${fmtVal(a, metric.unit)} | ${fmtVal(b, metric.unit)} | ${deltaStr} |`,
    );
  }
  return lines.join("\n");
}

function parseArgs(argv) {
  const opts = { quick: false, rust: false, save: null, compare: null, diff: null };
  const args = argv.filter((arg) => arg !== "--");
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === "--quick") opts.quick = true;
    else if (arg === "--rust") opts.rust = true;
    else if (arg === "--save") opts.save = args[++i];
    else if (arg === "--compare") opts.compare = args[++i];
    else if (arg === "--diff") opts.diff = [args[++i], args[++i]];
    else if (arg === "-h" || arg === "--help") {
      console.log(
        [
          "Usage: node utils/perf/bench.mjs [options]",
          "  --quick                 Skip Playwright runtime bench",
          "  --rust                  Include cargo test + Rust 10k catalog bench (--release)",
          "  --save <file.json>      Write snapshot JSON",
          "  --compare <base.json>   Run now and print diff vs saved baseline",
          "  --diff <a.json> <b.json> Diff two saved snapshots without running",
        ].join("\n"),
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }
  return opts;
}

async function runBenchmark({ quick, rust }) {
  const meta = {
    ...readGitMeta(ROOT),
    date: new Date().toISOString().slice(0, 10),
    node: process.version,
    platform: `${process.platform}-${process.arch}`,
  };

  console.error("[1/4] Structure...");
  const code = await collectCodeMetrics(ROOT);

  console.error("[2/4] Build & tests (web)...");
  const typecheck = runTimed("pnpm", ["typecheck"]);
  const vitest = runTimed("pnpm", ["test"]);
  const vitestCounts = parseVitestSummary(vitest.output);
  const vite = runTimed("pnpm", ["exec", "vite", "build"]);

  const build = {
    typecheckMs: typecheck.durationMs,
    viteMs: vite.durationMs,
    vitestMs: vitest.durationMs,
    vitestPassed: vitestCounts.passed,
  };

  console.error("[3/4] Bundle...");
  const bundle = await collectBundleMetrics(join(ROOT, "dist"));

  let web = {};
  if (!quick) {
    console.error("[4/4] Runtime (Playwright)...");
    const pw = runTimed("pnpm", ["exec", "playwright", "test", "-c", "utils/perf/web/playwright.perf.config.ts"]);
    web = parsePlaywrightPerf(pw.output);
  }

  let rustPerf = {};
  if (rust) {
    console.error("[+Rust] cargo test --workspace...");
    const cargoTest = runTimed("cargo", ["test", "--workspace"]);
    build.cargoTestMs = cargoTest.durationMs;
    build.cargoTestPassed = parseCargoTestCount(cargoTest.output);

    console.error("[+Rust] perf_bench::bench_catalog_10000_games (--release)...");
    const cargoPerf = runTimed("cargo", [
      "test",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--release",
      "perf_bench::bench_catalog_10000_games",
      "--",
      "--ignored",
      "--nocapture",
      "--test-threads=1",
    ]);
    rustPerf = parseRustPerf(cargoPerf.output);
  }

  return { meta, code, bundle, build, web, rustPerf };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));

  if (opts.diff) {
    const [beforePath, afterPath] = opts.diff;
    const before = JSON.parse(await readFile(resolve(ROOT, beforePath), "utf8"));
    const after = JSON.parse(await readFile(resolve(ROOT, afterPath), "utf8"));
    console.log(formatComparison(before, after));
    return;
  }

  const snapshot = await runBenchmark(opts);

  if (opts.save) {
    const dest = resolve(ROOT, opts.save);
    await writeFile(dest, `${JSON.stringify(snapshot, null, 2)}\n`, "utf8");
    console.error(`Saved snapshot -> ${relative(ROOT, dest)}`);
  }

  if (opts.compare) {
    const before = JSON.parse(await readFile(resolve(ROOT, opts.compare), "utf8"));
    console.log(formatComparison(before, snapshot));
  } else {
    console.log(formatReport(snapshot));
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main();
}
