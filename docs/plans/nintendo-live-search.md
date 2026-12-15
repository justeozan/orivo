# Recherche live Nintendo — plan

**État : implémenté dans ce worktree** (recherche live Nintendo sur l'onglet
Nintendo, deux appels maximum par requête, tests inclus). Les étapes ci-dessous
décrivent ce qui a été fait ; la phase 2 (découverte US) reste à faire.

Objectif : chercher n'importe quel jeu Nintendo sans clé d'API, sans télécharger de
catalogue et sans 429, avec le même coût que la recherche Steam : **au plus deux
requêtes par frappe utile** (découverte + prix), une seule pour les réponses vides.
Local-first conservé : les identifiants restent dans le trousseau, aucun secret
n'entre dans la WebView, aucune dépendance ajoutée.

## Ce qui est vérifié (12 décembre 2026)

Deux points publics répondent sans clé, depuis Rust :

1. Découverte — `https://searching.nintendo-europe.com/en/select`
   - `q=<terme>&fq=type:GAME&rows=24&wt=json`, avec `fl` limité aux champs lus.
   - Réponse Solr : `title`, `nsuid_txt`, `image_url_h16x9_s`, `image_url_sq_s`,
     `system_names_txt`, `url`, `price_regular_f`. `nsuid_txt` contient l'id
     eShop. Les images sont servies par `www.nintendo.com/eu/media/…`.
   - Vérifié : `q=zelda`, `fq=type:GAME AND nsuid_txt:7001*` renvoie 9 jeux,
     dont *Tears of the Kingdom* (`70010000063715`).
2. Prix — `https://api.ec.nintendo.com/v1/price?country=<cc>&lang=<lg>&ids=<nsuids>`
   - Plusieurs ids en une seule requête, séparés par des virgules.
   - `prices[].regular_price.raw_value` est une chaîne décimale (`"69.99"`),
     `currency` la devise, `sales_status` vaut `onsale` ou `not_found`.
   - Vérifié : `70010000063715` → `69,99 €` en `country=FR`, mais `not_found`
     en `country=US`. **Le nsuid dépend de la région** : un id trouvé dans
     l'index européen ne donne pas un prix américain. On ne devine jamais un
     prix ; `not_found` reste une carte sans prix.

Le point d'entrée Algolia de nintendo.com/us fonctionne aussi, mais ses
identifiants sont des clés publiques embarquées dans le site et changent à
chaque build : on ne les embarque pas dans Orivo.

## Étapes

1. **Généraliser les lignes live dans `store.rs`.** `LiveSearchGame` porte un
   `provider` et un identifiant externe au lieu d'un `app_id` implicite ; le
   writer accepte `steam:<appid>` et `nintendo:<nsuid>`, garde la borne à 120,
   le remplacement par requête et la priorité des lignes curatées. Les urls
   d'offres restent construites par le host : Steam garde
   `store.steampowered.com/app/<id>` ; Nintendo ne reçoit une URL que si le
   chemin `url` fourni par l'index peut être converti en
   `https://www.nintendo.com<chemin>` et passe `validate_store_url`. Sinon la
   ligne garde son prix et aucune destination, comme les autres boutiques.
2. **Ajouter `www.nintendo.com` à `ALLOWED_ARTWORK_HOSTS`** et faire transiter
   `image_url_h16x9_s` / `image_url_sq_s` par `validated_artwork_url`. Le
   paysage et la vignette sont tous deux fournis par le fournisseur : pas
   d'URL fabriquée à partir du titre.
3. **Refactorer `store_search.rs` en deux sources partageant la même
   infrastructure** : cache LRU (200 entrées, 15 min, 2 min pour le vide),
   coalescing des requêtes identiques, limiteur à 4 appels concurrents,
   `Retry-After` plafonné à 5 s, 3 tentatives puis disjoncteur 60 s. Une
   requête = 1 appel découverte + 1 appel prix groupé. Les statuts
   `provider_statuses` annoncent Nintendo `Available` / `Degraded` selon ce
   qui a répondu, sans jamais inventer de prix.
4. **Brancher l'onglet Nintendo.** Aujourd'hui `search()` ne tourne que sur
   « Tout ». Faire accepter un `provider` à `browse`, l'envoyer dans
   `search_store` quand l'onglet est une boutique, et étendre
   `selectStoreGames` au-delà de `state.store === "all"`. Le filtre local reste
   le repli hors Tauri et pour les onglets sans recherche live. Le debounce de
   240 ms et l'annulation des réponses périmées restent inchangés.
5. **Région.** Utiliser `store_region()`. Pour `US`, l'index européen ne donne
   pas de nsuid valable : soit le prix reste absent (`not_found`), soit une
   phase 2 ajoute une source de découverte US. La phase 1 vise les régions où
   le nsuid et le `country` coïncident (FR vérifié) et dégrade proprement
   ailleurs. Mettre à jour le message de `unconfigured_status(Nintendo)` qui
   affirme aujourd'hui qu'aucun flux public n'existe.

## Tests

- Rust, HTTP simulé : parsing d'une réponse Solr réelle (champs tronqués),
  regroupement des nsuids en un seul appel prix, `not_found` → prix `None`,
  `raw_value` `"69.99"` → `6999` centimes, devise lue dans la réponse.
- Rust : lignes `nintendo:<nsuid>` bornées/remplacées, non-duplication d'une
  ligne curatée, artwork validé par l'allowlist, url d'offre vide quand le
  chemin du fournisseur ne valide pas.
- TypeScript : un `browse` sur l'onglet Nintendo appelle bien `search_store`
  avec le provider ; une réponse plus ancienne reste ignorée ; une erreur
  réseau garde l'étagère curatée.
- Contrat IPC : la commande est déjà enregistrée ; aucun nouveau secret, aucune
  dépendance.

## Risques

- Points publics non contractuels : ils peuvent changer de forme ou limiter.
  Le cache, le disjoncteur et le repli sur le catalogue embarqué absorbent une
  panne ; un test de fumée manuel reste nécessaire avant chaque release.
- Pas de catalogue complet : seules les réponses des requêtes sont mises en
  cache, comme pour Steam.
- Pas de prix sur certaines régions : préférer une carte sans prix à un prix
  inventé.
- Un seul concern par PR : la recherche Steam et ce correctif d'artwork
  restent dans leur propre PR ; celle-ci est dédiée à Nintendo.
