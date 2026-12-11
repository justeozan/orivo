# Benchmark Orivo — Baseline avant refacto

Référence concise pour comparer le code actuel au code futur après les étapes de [`REFACTOR-PLAN.md`](../plans/REFACTOR-PLAN.md).
Les chiffres ci-dessous sont produits par [`utils/perf/bench.mjs`](../../utils/perf/bench.mjs) et archivés dans [`utils/perf/baseline.json`](../../utils/perf/baseline.json).

## Baseline (`dce8c44` · `v0.4.32` · 2026-12-11 · macOS arm64 · Node v22.23)

### 1. Structure du code

| Métrique | Baseline | Pourquoi la suivre |
| --- | ---: | --- |
| Plus gros fichier TS (`src/app.ts`) | **9 665 LOC** | Découpage par route (`src/app/`, `src/pages/`) |
| Fichiers TS > 1 000 LOC *(hors tests/générés)* | **8** | Réduction des fichiers monolithiques |
| Plus gros fichier Rust (`src-tauri/src/lib.rs`) | **13 147 LOC** | Extraction en `commands/`, `services/`, `persistence/` |
| Fichiers Rust > 1 000 LOC | **32** | Découpage modulaire backend |
| Couleurs CSS en dur *(hors `src/styles/tokens/`)* | **1 249** | Migration vers les design tokens |
| Appels `.innerHTML` (`src/`, hors tests) | **40** | Surface XSS à réduire |

### 2. Bundle frontend (`vite build`)

| Métrique | Baseline | Pourquoi la suivre |
| --- | ---: | --- |
| JS entry (`index-*.js`, brut) | **587,9 kB** | Lazy-load catalogue Store & split par route |
| JS entry (`index-*.js`, gzip) | **150,6 kB** | Poids réel au premier chargement |
| JS total (gzip) | **309,5 kB** | Poids total livré (10 chunks) |
| CSS total (gzip) | **41,8 kB** | Poids CSS après factorisation tokens |

### 3. Build & tests

| Métrique | Baseline |
| --- | ---: |
| `pnpm typecheck` | **668 ms** |
| `vite build` | **1 043 ms** |
| `pnpm test` (Vitest) | **13 517 ms** (1 031 tests) |

### 4. Runtime web (Playwright, mode navigateur)

| Métrique | Baseline | Budget cible |
| --- | ---: | ---: |
| Shell (cold / warm) | **132,6 ms** / **3,85 ms** | < 20 ms warm |
| Library hydrated (cold / warm) | **145,91 ms** / **5,73 ms** | < 30 ms warm |
| JS heap après hydratation | **14,08 MB** | — |
| Nav → Store (warm) | **7,47 ms** | — |
| Nav → Game detail (warm) | **3,69 ms** | — |
| Nav → Settings › Plugins (warm) | **23,22 ms** | — |
| Recherche locale (warm, 1 frappe) | **0,30 ms** | < 4 ms |
| Rail long tasks (navigation clavier) | **0** | 0 |

## Comparer après une étape de refacto

```sh
# Lancer le benchmark complet et afficher le diff Avant / Après / Delta
pnpm bench -- --compare utils/perf/baseline.json

# Mode rapide (~15 s, sans Playwright : structure + build/tests + bundle)
pnpm bench -- --quick --compare utils/perf/baseline.json

# Inclure cargo test + bench Rust catalogue 10k (--release, avant/après SQLite)
pnpm bench -- --rust --save utils/perf/baseline-rust.json

# Diff entre deux snapshots déjà enregistrés
pnpm bench -- --diff utils/perf/baseline.json utils/perf/after.json
```

## Limites

- Le banc web tourne contre `pnpm dev` (IPC mocké, bibliothèque de repli à 10 jeux) : il détecte les régressions de rendu/bundle/navigation mais ne mesure pas le pont Tauri natif.
- Les temps Rust détaillés (catalogue 10 → 10 000 jeux, cache Wasmtime, runners) sont documentés dans [`performance.md`](performance.md).
