# Plan de refactor et de migration — Orivo

Document de travail. Synthèse de l'audit d'architecture, des améliorations
« AI-friendly » et de la stratégie de tests. À mettre à jour au fil des PR.

## 1. Architecture actuelle (réalité, pas la cible)

- App multi-plateforme Tauri v2 (macOS, Windows, Linux, Android, iOS) : frontend vanilla TS/CSS (`src/`) + backend Rust (`src-tauri/`).
- Frontend : ~155 fichiers `.ts` (dont 69 fichiers de tests Vitest co-localisés), 6 feuilles CSS, 6 routes, pas de framework ; `src/app.ts` (~9 650 l.).
- Backend : un crate principal (`src-tauri/src/`, 66 modules plats, `lib.rs` ~11 700 l.), plus `plugins/orivo-plugin-sdk`, `plugins/quiky-host` et `tauri-plugin-orivo-saf`.
- Persistance : `catalog.json` (schéma v9) + `game-state.json` (pas SQLite, contrairement à la cible dans `docs/ARCHITECTURE.md`).
- Tests : Vitest co-localisés (69 fichiers, ~1 010 tests), contrat IPC (`src/ipc-contract.test.ts`), Playwright e2e (`e2e/`), et ~1 200 tests Rust `#[test]` dans `src-tauri/src/`.
- Données générées : `src/generated/store-catalog.ts` et `src/generated/store-exclusives.ts` (miroirs JSON dans `src-tauri/resources/`).

## 2. Problèmes identifiés (par sévérité)

### High

| Catégorie | Emplacement | Problème | Impact |
|---|---|---|---|
| Qualité code | `src-tauri/src/lib.rs` | Fichier dieu (~11,7 k l.) | Review, compile, découpage difficile |
| Qualité code | `src/app.ts` | Fichier dieu (~9,6 k l.) | Point de friction unique |
| Structure | `src/` | Fichiers plats, peu de frontières | Navigation, couplage accidentel |
| Architecture | `src-tauri/src/` | Un crate plat, pas de couches | Couplage à `catalog` et `lib.rs` |
| Performance | `src/store-model.ts` | Catalogue généré chargé avidement | Coût au premier rendu |
| Architecture | `catalog.rs`, `lib.rs` | Persistance JSON, pas SQLite | Intégrité/concurrence |
| Qualité code | `src/*.css` | Couleurs en dur, dérive avec `DESIGN.md` | Re-skin impossible |

### Medium

| Catégorie | Emplacement | Problème |
|---|---|---|
| Qualité code | `src/game-detail-page.ts`, `src/store-page.ts` | Gros modules vue + état + IPC |
| Architecture | `src-tauri/src/sources.rs` + `source_*.rs` | Pas de trait `SourceAdapter` commun |
| Architecture | `*_runner.rs`, `runner_*.rs`, `console_*`, `gamestream` | Familles de runners parallèles |
| Performance | `vite.config.ts` (`safari13`) | Bloque CSS moderne |
| Qualité code | `src/*.ts` (34 `innerHTML`) | Risque XSS (supposé) |
| Structure | `src/generated/` | Artefacts générés isolés (déjà fait) | Garde-fous en place (`src/generated-files.test.ts`) |
| Maintenabilité | `src/locales/*.ts` | Tous chargés avidement dans `i18n.ts` |

### Low

- `e2e/__screenshots__/` versionnés (baselines binaires).
- `src-tauri/gen/android/` partiellement versionné (exception documentée).
- Tests co-localisés (acceptable, à conserver).
- Constantes magiques dans `lib.rs`.

## 3. Structure cible

Voir `docs/ARCHITECTURE.md` §11 et §15 pour la vision long terme. Structure de refactor proposée :

```
src/
  main.ts
  app/            # composition root, router, state, spatial-nav, page-lifecycle
  pages/          # un dossier par route (library, store, game-detail, me, settings, onboarding)
  components/     # UI réutilisable
  models/         # logique pure (*-model.ts)
  services/       # wrappers IPC, media, profile, i18n
  ui/             # primitives vierges (button, dialog, tabs...)
  styles/
    tokens/       # tokens.css généré + skin-orivo.css
    pages/
  generated/      # store-catalog, brand-logos (DO NOT EDIT)
src-tauri/src/
  main.rs
  lib.rs          # wiring uniquement
  bootstrap/
  commands/       # handlers Tauri par domaine
  domain/         # types et règles pures
  services/       # orchestration applicative
  persistence/    # stockage, migrations
  media/
  sources/        # adapters + trait SourceAdapter
  runners/        # wine, winlator, console, gamestream
  plugins/
```

Justifications clés :
- `app/` + `pages/` remplacent `app.ts` monolithique et donnent un owner par route.
- `models/` + `services/` séparent logique pure et effets de bord → testables.
- `ui/` + `styles/tokens/` implémentent la couche tokens/primitives (§15.6).
- `commands/`, `services/`, `persistence/`, `sources/`, `runners/` découpent `lib.rs` en gardant un seul crate (moins risqué que l'extraction multi-crate).
- `generated/` clarifie la propriété des artefacts codegen.

## 4. Stratégie de tests

### Structure

```
src/.../foo.ts + foo.test.ts          # unitaires co-localisés
src-tauri/tests/                      # intégration Rust
tests/e2e/                            # Playwright
tests/contract/                       # contrat IPC frontend↔Rust
tests/fixtures/                       # données partagées
tests/visual/                         # baselines
```

### Niveaux

| Niveau | Outil | Cible |
|---|---|---|
| Unitaire pur | Vitest | `*-model.ts`, helpers, validateurs Rust |
| Unitaire composant | Vitest + jsdom | primitives `ui/`, composants isolés |
| Intégration frontend | Vitest | mount avec mock IPC |
| Contrat IPC | Vitest + parsing Rust | chaque `invoke()` existe dans `generate_handler!` |
| Intégration backend | `cargo test` | persistance, sync source, media scheme |
| E2E | Playwright | parcours utilisateur |
| Visuel | Playwright screenshots | régression visuelle |
| Performance | `utils/perf/` | frame budget, bundle, sync |

### Ce qui est testable dans Orivo

- Frontend pur : `store-model`, `game-detail-model`, `me-model`, `settings-model`, `updater-model`, `source-model`, `library-browse`, `ambient-colour`, `logo-fit`, `image-quality`, `i18n`, `spatial-nav`, `page-lifecycle`.
- Frontend avec mock : `services/ipc`, `media`, `profile`.
- Rust pur : normalisation d'IDs, `wine_catalog_game`, validateurs (`valid_wine_opaque_id`, `valid_catalog_game_lookup_id`), `parse_media_byte_range`, `media_format`.
- Rust intégration : persistance catalog, sync source (mock HTTP), media scheme (range).
- Non testable directement : WebView natif (E2E), appels OS (abstraire derrière un trait), fichiers générés (tester le script).

### Ère IA (Lauren Tan)

- Les tests deviennent la spécification : assertions explicites, noms de tests en phrases, tests de régression par bug.
- Boucle de feedback rapide : `pnpm check` en < 2 min ; tests flaky = zéro tolérance.
- Tests générés par IA : review humaine obligatoire ; vérifier qu'ils échouent quand on casse le code.
- Property-based (`fast-check`, `proptest`) sur les parsers/normalizers.
- Golden tests / snapshots contrôlés pour le rendu.
- Tests d'architecture : règles structurelles codées (pas de hex dans `src/ui/`, taille de fichier, dépendances).
- Contrats comme tests : `ts-rs`/`specta` pour générer les types TS depuis Rust.
- Évals pour les fonctionnalités IA (`evals/` avec datasets et métriques).

### Anti-patterns

- Tests qui testent le mock plutôt que le code.
- Snapshots massifs mis à jour sans réflexion.
- Tests dépendants de l'ordre ou du temps.
- Tests de logique pure nécessitant un vrai navigateur.
- Absence de tests sur le chemin d'erreur.

## 5. Améliorations « AI-friendly » du repo

- `AGENTS.md` court (< 200 l.) à la racine : vrais chemins, commandes exactes, invariants.
- `docs/AI-CONTEXT.md` : les 10 fichiers clés et leurs rôles.
- `docs/PITFALLS.md` : pièges à éviter (ne pas éditer `generated/`, pas de hex dans `ui/`, pas d'`innerHTML` avec données catalogue, pas de secret via IPC, pas de modification de `gen/android`).
- `docs/decisions/` : ADR courts.
- Skills projet (`.claude/skills/`) pour les conventions frontend/Rust/refactor.
- `pnpm check` + hooks pre-commit + CI.
- Marquer clairement le généré (`src/generated/`, header DO NOT EDIT, `.claudeignore`).
- Réduire l'état global : encapsuler dans `AppState`, éviter les `static`.
- Mesurer l'impact IA : temps de tâche agent, fichiers touchés par PR, taux de succès de `pnpm check`.

## 6. Plan de migration priorisé

1. ~~Créer `AGENTS.md`~~ (fait).
2. ~~Déplacer les fichiers générés dans `src/generated/` + guards CI~~ (fait).
3. Découper `src-tauri/src/lib.rs` en modules (`media/`, `commands/`, helpers).
4. Découper `src/app.ts` en contrôleurs de route + store.
5. Réorganiser les dossiers frontend (`pages/`, `models/`, `services/`, `generated/`).
6. Réorganiser les modules backend (`commands/`, `sources/`, `runners/`, `plugins/`, `persistence/`) + traits.
7. Lazy-load du catalogue store + remontée de `build.target` à `safari15.4`.
8. Tokens + `src/ui/` (pilote page `settings`).
9. Types TS générés depuis Rust (`ts-rs`/`specta`) — ~~test de contrat IPC~~ (fait : `src/ipc-contract.test.ts`).
10. ~~`pnpm check`~~ (fait) + hooks pre-commit.
11. Property-based + tests d'architecture.
12. Migration JSON → SQLite (dernier, haut risque, avec fallback).
13. ADR + skills projet.

## 7. Hypothèses et limites

- `gen/android` et les baselines e2e sont traités comme intentionnels (documentés).
- Le risque XSS des `innerHTML` est inféré, non vérifié sur les données réelles.
- Les worktrees `builtin-streaming/` et `moonlight-bridge/` sont exclus (worktrees OpenCode, pas le projet tracké).
- La migration SQLite est volontairement placée en dernier : haut risque de données, à ne faire qu'après stabilisation des tests.
