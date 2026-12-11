# Performance bench (O1)

Reference numbers live in [`docs/perf/benchmark.md`](../../docs/perf/benchmark.md)
(refactor baseline) and [`docs/perf/performance.md`](../../docs/perf/performance.md)
(detailed O1/P5 benches); this
directory holds the tooling that produced them. Nothing here optimises
anything — it measures, so a later change can be judged against a real number
instead of a guess.

```
perf/
  bench.mjs      unified benchmark + before/after diff (`pnpm bench`)
  baseline.json  pre-refactor reference snapshot
  bundle/        dist/ size by category (JS, CSS, media), plus its own test
  web/           Playwright bench for startup, navigation, search and rail pacing
```

Two rules that make this different from `e2e/`:

- **Never `pnpm test:e2e`.** `utils/perf/web/playwright.perf.config.ts` is a separate
  Playwright config with its own port, its own `webServer`, and no golden
  screenshots — it must never run inside the suite that gates a pull request.
- **No new dependency.** The Rust side of this bench lives in
  `src-tauri/src/perf_bench.rs` (`#[cfg(test)]`, `#[ignore]`) and reuses
  `cargo test`; nothing here needed a benchmarking crate.

Run it:

```sh
# Unified benchmark (structure + build/test + bundle + Playwright)
pnpm bench -- --save utils/perf/baseline.json
pnpm bench -- --compare utils/perf/baseline.json    # after refactor
pnpm bench -- --quick                               # skip Playwright (~15s)
pnpm bench -- --rust                                # include cargo test + 10k catalog bench

# Individual benches
pnpm exec vite build
node utils/perf/bundle/measure-bundle.mjs
pnpm exec playwright test -c utils/perf/web/playwright.perf.config.ts
cargo test --manifest-path src-tauri/Cargo.toml --release perf_bench -- --ignored --nocapture --test-threads=1
```
