# Design System: Orivo

Référence visuelle principale du Selector: `assets/moc-images/orivo-full-screen.png`.
Référence secondaire pour le futur Home / Game Hub: `assets/moc-images/orivo_example_image.png`.

Ce document décrit le système visuel partagé d'Orivo et ses modes d'interface. La direction est celle d'un launcher gaming premium: sombre, cinématographique, translucide, dense mais respirant, avec une interface macOS-like et un accent violet froid.

Le **Selector fullscreen** est la cible prioritaire du premier prototype. Le **Home / Game Hub** est une surface plus dense, dérivée de la référence secondaire, qui viendra ensuite. Les tokens, la typographie, le verre, les jaquettes et la motion sont partagés, mais la structure et la densité ne le sont pas.

The shipped application is neither of those two references in isolation: it is a routed multi-page shell built on the same tokens, described in **§4.3 Application pages mode**. That section, plus §14 and §15, is the specification a developer follows when adding a new surface.

L'implémentation de référence est le frontend TypeScript/CSS de Tauri v2. Les règles CSS de ce document sont donc la spécification directe du WebView : le verre utilise le vrai `backdrop-filter` du navigateur, pas une image du hero floutée et recopiée dans chaque contrôle.

## 1. Theme Visuel & Atmosphere

- **Ambiance generale**: cockpit gaming nocturne, verre depoli, lumiere chaude issue des jaquettes et des paysages, controles froids et precis.
- **Densite**: 7/10. Beaucoup d'informations visibles sans sensation de tableau de bord enterprise.
- **Variance**: 6/10. Structure claire en colonnes, mais profondeur creee par le hero image, les cartes flottantes, les rails horizontaux et la sidebar.
- **Motion**: 5/10. Interactions calmes, rapides, tactiles. Pas d'animation decorative.
- **Signature visuelle**: grande image de jeu en fond, overlay sombre progressif, panneaux glassmorphism, textes blancs doux, accent violet pour selection et action primaire.
- **Surface Selector**: scene fullscreen, navigation horizontale, hero dominant, rail de jeux et HUD de contrôleur.
- **Surface Home / Game Hub**: application desktop dans une grande fenêtre arrondie, fond noir externe, chrome macOS visible, navigation latérale fixe.

## 2. Palette Couleur & Roles

### Neutres

- **Void Window** (`#0B0B0D`) - fond exterieur et zones les plus profondes. Ne jamais utiliser `#000000`.
- **Abyss Sidebar** (`#151618`) - fond de la sidebar et des zones fixes.
- **Obsidian Surface** (`#1D1C1D`) - surface principale sombre, panneaux bas, arriere-plan sous l'image.
- **Smoked Glass** (`rgba(255,255,255,0.08)`) - remplissage des cartes, boutons secondaires et search bar.
- **Frosted Rail** (`rgba(255,255,255,0.13)`) - etat selectionne dans la sidebar, hover appuye, blocs de navigation.
- **Hairline Glass Border** (`rgba(255,255,255,0.14)`) - bordures de cartes, separation sidebar, contours des boutons.
- **Soft Divider** (`rgba(255,255,255,0.08)`) - lignes internes tres discretes.

### Texte

- **Moon White** (`#F4F2F7`) - titres principaux et labels actifs.
- **Mist Text** (`#C8C5CF`) - texte secondaire lisible.
- **Ash Metadata** (`#9B97A3`) - metadonnees, sous-titres, timestamps, labels systeme.
- **Dim Hint** (`#6F6A76`) - placeholders, labels des barres, elements inactifs.

### Accent unique

- **Orivo Violet** (`#7D54F4`) - action primaire, logo, selection active, focus ring, barres de progression principales.
- **Violet Frost** (`#DAD8FF`) - surface du bouton primaire quand il doit paraitre lumineux.
- **Violet Deep** (`#4B2BB8`) - etat pressed, gradient interne subtil, ombres teintees.

Utiliser le violet comme seul accent de marque. Les autres couleurs vives sont reservees aux statuts fonctionnels.

### Couleurs fonctionnelles

- **Online Green** (`#43D66B`) - statut ami en ligne, FPS sain, indicateur positif.
- **Away Gold** (`#F2C94C`) - statut menu/idle, avertissement leger.
- **System Blue** (`#5C8DFF`) - jauge CPU ou information systeme froide.
- **Warm Art Glow** (`#D0BAA2`) - lumiere venant des images de jeu uniquement, jamais comme couleur UI de bouton.

## 3. Typographie

- **Police principale**: `SF Pro Display`, `SF Pro Text`, `Geist`, `Segoe UI`, sans-serif.
- **Police mono**: `SF Mono`, `Geist Mono`, `JetBrains Mono`, monospace pour raccourcis clavier, chiffres systeme et mesures.
- **Display title**: 44-52px desktop, weight 650-700, line-height 1.0, letter-spacing `0`.
- **Section title**: 16-18px, weight 600, couleur Moon White.
- **Navigation label**: 13-14px, weight 500, couleur Mist Text; actif en Moon White.
- **Body / metadata**: 12-14px, line-height 1.35-1.5, couleur Ash Metadata.
- **Numerique**: chiffres alignes visuellement, mono ou tabular nums pour durees, pourcentages et stats systeme.
- **Interdit**: pas d'Inter, pas de serif generique, pas de texte uppercase systematique, pas de letter-spacing negatif.

## 4. Modes & Structures d'Ecran

### 4.1 Selector fullscreen — cible principale

Le Selector est une scène de sélection, pas un dashboard. Un seul jeu possède la priorité visuelle à la fois. L'écran doit rester compréhensible en trois secondes, depuis un clavier comme depuis une manette.

#### Canvas et zones

- Référence: 1536 x 1024, viewport plein écran sans sidebar ni colonne de widgets.
- Le hero occupe toute la surface et reste visible jusque derrière le rail inférieur.
- La barre supérieure est une couche flottante horizontale, sans cadre de fenêtre visible.
- Le rail `Recently Played` occupe la bande basse du hero; il ne doit jamais recouvrir le titre ou les actions.
- Le HUD de navigation reste ancré au bord inférieur, avec catégorie à gauche, progression au centre et commandes à droite.
- Les zones de sécurité sont de 32px minimum sur les bords et d'environ 10% de la largeur pour le bloc hero.

#### Barre supérieure Selector

- Une seule capsule de verre flottante, en haut à gauche: tout le reste de l'écran appartient à l'image. Voir **§4.3 › Global topbar** pour son contenu.
- Pensée pour la manette et le grand écran: une cible ronde par contrôle, qui grandit avec la fenêtre (`--halo-item`, 40 à 48px).
- Aucune sidebar permanente, aucun glyphe de bouton (LB, RB, Y) affiché.
- La barre peut se réduire visuellement pendant une transition de sélection, mais ne doit pas provoquer de reflow du hero.

#### Bloc hero sélectionné

- Artwork ou vidéo en plein fond; le sujet principal reste centre-droit.
- Bloc texte à gauche, largeur maximale 560-620px, ancré dans le tiers inférieur du hero.
- Eyebrow de genre en capsule discrète.
- Titre Selector: 64-76px, poids 650-700, ligne unique si possible, maximum deux lignes.
- **Le titre est le repli, pas la cible.** Quand le store publie le wordmark du jeu, c'est lui qui s'affiche, à la place et au poids exacts du titre — même marge haute, même espace en dessous, pour que logo et texte ne déplacent jamais les métadonnées. Il est borné en hauteur et non en largeur: une marque large et une marque haute doivent lire comme le même meuble. Le texte reste dans le markup, porte le nom accessible et revient immédiatement si l'image manque, 404 ou ne décode pas.
- **Le wallpaper du hero est choisi sans logo incrusté.** Maintenant qu'Orivo dessine le wordmark lui-même, une key art déjà brandée en afficherait deux. Ordre: le wallpaper choisi par le joueur, puis l'artwork que le store publie nu (`library_hero.jpg` côté Steam, que le client compose lui-même avec `logo.png`), et seulement en dernier recours la capsule brandée.
- Pas de résumé du jeu dans le hero: le synopsis appartient à la page du jeu. Le hero nomme le jeu et dit dans quel état il est, rien de plus.
- Métadonnées en ligne: temps joué, dernière session, progression ou statut local. La dernière session est toujours écrite en clair (`2 days ago`), jamais sous la forme brute renvoyée par un connecteur.
- Action: Play, seul. La page d'un jeu s'ouvre depuis sa carte (second clic) et depuis la route directe; un chevron à côté de Play était une affordance de trop pour la seule chose que cette scène sert à faire.
- Flèches précédent/suivant: cercles 48px, centrés verticalement sur la scène, à 24-32px des bords.

#### Rail de jeux

- Label aligné à gauche, au-dessus du rail: c'est le nom du segment affiché (`Recently Played`, `RPG`, `Xbox`…), jamais un titre figé. Une recherche le remplace par `Search results`.
- La jaquette reste nue: ni titre, ni temps de jeu, ni dégradé par-dessus l'artwork. Ces informations vivent dans le hero.
- Cartes de 220-240px de large, ratio image 16:9, hauteur totale environ 180-196px avec métadonnée.
- La carte sélectionnée possède une bordure Orivo Violet de 1.5-2px et une élévation très légère.
- Les cartes adjacentes restent visibles et légèrement moins lumineuses; elles ne sont jamais floutées au point de perdre leur identité.
- Le rail peut dépasser le bord droit du canvas pour suggérer la suite, sans overflow global de la page.
- Grand écran et télévision: à partir de 1920px de large et 900px de haut, un seul facteur `--ui-scale` (1.25 à 1920, 1.6 à 2560, 2.1 à 3200 et plus) agrandit ensemble cartes (ratio 0,672 conservé), hero, Play, flèches et marges, pour que titre, Play et première carte restent sur la même ligne. Une fenêtre large mais courte garde l'échelle de base; compact et téléphone ne reçoivent aucune règle grand écran. Dans le Store, la longue grille passe de 3 à 4 colonnes dès 1920px, 5 dès 3200px.

#### Barre de navigation

La barre du bas est le seul contrôle de la bibliothèque: il n'y a ni menu déroulant ni bouton de vue au-dessus du rail.

- Centre: une seule rangée, toujours la même — les sources. `All Games` d'abord, puis chaque source que la bibliothèque contient vraiment, dans un ordre fixe pour qu'une source garde sa place quand la bibliothèque grandit:
  - les bibliothèques (Steam, Epic Games, GOG, Ubisoft, Xbox, Microsoft Store, Instant Gaming, Android). Un jeu d'une boutique reste à sa boutique quoi qui le lance: un jeu Epic lancé par Winlator, un jeu Steam qu'on peut aussi streamer;
  - ce qu'apportent les plugins, rangé par console (`Switch` pour Ryujinx, `PSP`, `SNES`… selon le profil d'émulateur), ou par le nom du plugin quand il n'a pas de console;
  - `Local`: tous les dossiers de jeux, Wine et Winlator compris;
  - `Stream`: tout ce qu'un client streame depuis une autre machine (Moonlight, ou un profil de plugin réglé sur stream), quel que soit l'hôte.
- Chaque segment est la même chose: une marque puis un nom, dans la typo de l'interface, à la même taille. Les marques sont des vecteurs en `currentColor` (`src/source-marks.ts`, provenance dans `assets/brands/SOURCES.md`): nettes à toutes les densités, atténuées avec le mot, allumées avec lui. Une marque de boutique ou de console quand on peut la livrer; sinon un glyphe d'`icons.ts` (`All Games`, `Local`, `Stream`, un plugin, une console rétro). Trop de sources pour la largeur: la rangée défile et se fond aux bords au lieu de couper un mot.
- Droite: le bouton de tri, une pastille de verre sans chevron, fait tourner l'ordre du rail: `Recent` → `New` → `Most played` → `Recent`. `New` met d'abord ce qui n'a jamais été lancé, le dernier arrivé en tête, puis le moins joué. Il ne change jamais la rangée; un nouveau tri se lit depuis son début, son premier jeu prend le hero. Une recherche garde le tri choisi.
- Gauche: l'humeur de l'application, un vrai interrupteur — piste et pastille qui glisse, `role="switch"` — entre `Orivo` et `Rage`. Rage ne filtre rien: la marque devient la spirale et l'accent change.
- La barre garde la géométrie de l'ancien bandeau de raccourcis manette, mais elle est un contrôle: elle reste à pleine intensité même sans manette connectée.

#### États de sélection

- `Selected`: hero complet, titre lisible, action Play disponible.
- `Adjacent`: carte visible, luminosité réduite, metadata secondaire.
- `Loading media`: conserver la géométrie finale avec placeholder sombre, jamais de déplacement de layout.
- `Missing media`: fallback artwork ou surface Obsidian avec message court et action pour corriger le chemin.
- `Reduced motion`: fondu simple de 160-220ms; pas de parallax, scale ou particules.

#### Règles média et performance

- Une seule vidéo hero active est décodée à la fois.
- Le jeu sélectionné reçoit le média haute résolution; les voisins utilisent des dérivés légers préchargés.
- Le changement de jeu anime uniquement `opacity`, `transform` et les propriétés GPU dédiées.
- Aucun décodage, redimensionnement lourd ou chargement disque ne doit bloquer la navigation.
- Le blur est limité aux petites surfaces glass : il ne s'applique ni au hero ni au viewport complet. En l'absence de `backdrop-filter`, les contrôles utilisent une surface Obsidian plus opaque sans modifier la géométrie. La lisibilité sur l'artwork est l'affaire de l'ombre portée, pas du flou : un voile flou derrière le texte a été essayé et se lit comme une tache posée sur l'image.
- Le Selector doit rester utilisable avec une image statique si le backend vidéo, le fichier ou le décodage matériel est indisponible.

### 4.2 Home / Game Hub — référence secondaire (surface non livrée)

> **Statut : non implémenté.** Cette section décrit une surface Home / Game Hub qui n'existe pas dans l'application livrée. La navigation réelle est la topbar globale décrite en **§4.3**, et la seule sidebar de l'application est interne à Settings. Ne pas lire cette section comme une description du shell actuel : elle reste ici comme référence visuelle pour un éventuel Home futur.

Le Home / Game Hub reprend les mêmes fondations visuelles, mais ajoute une navigation persistante, des widgets et plusieurs sources d'information. La référence `orivo_example_image.png` sert pour cette surface, pas pour le Selector initial.

### Fenetre du Home / Game Hub

- Canvas 1536 x 1024 en reference desktop.
- Fenetre principale avec rayon 14-18px, bordure `1px rgba(255,255,255,0.12)`, fond sombre.
- Chrome macOS visible: trois pastilles 12px en haut gauche, espace top interne de 28-36px.
- Aucune page blanche. Tout part d'une scene sombre.

### Sidebar gauche du Home / Game Hub

- Largeur desktop: 240px.
- Position fixe, hauteur totale, fond Abyss Sidebar avec leger verre depoli.
- Separation droite: `1px rgba(255,255,255,0.08)`.
- Logo violet en haut, taille 36-42px.
- Items navigation: hauteur 40-44px, rayon 8px, icone 16-18px, gap 12px.
- Etat actif: Frosted Rail, texte Moon White, icone blanche.
- Quick launch: petites jaquettes 32px, rayon 6px, labels 13px.
- Lecteur audio en bas: pochette 48px, titre 13px, progress bar violet 2-3px.

### Barre superieure du Home / Game Hub

- Search bar centree, largeur 390-430px, hauteur 40px, rayon 22px.
- Fond Smoked Glass, bordure Hairline Glass Border, blur 18-24px.
- Icone search 16px, placeholder Ash Metadata.
- Raccourci clavier affiche dans des mini-kbd translucides 24-28px.
- Avatar utilisateur en haut droite: 32-36px, cercle ou rayon 50%, avec bordure fine.

### Zone principale du Home / Game Hub

- Marge gauche apres sidebar: 50px environ.
- Colonne contenu centrale + colonne widgets droite.
- Grille desktop: contenu fluide, colonne droite 266-300px, gap 28-36px.
- Max-width global: 1280-1360px apres sidebar.
- Espacement vertical entre sections: 22-30px.

### 4.3 Application pages mode — shipped shell

Orivo runs as a routed multi-page application. Library, Store, game detail, Settings and not-found are **pages**, not overlays stacked on a single screen. One shell hosts all of them and survives every navigation.

#### Global topbar

- The topbar (`header.topbar`) is rendered exactly once by the shell and is the same on every page. Only *what the search searches* and which page is lit change; the bar itself is never rebuilt, moved or duplicated per page.
- It is **one floating glass capsule**, on the top-left edge (`.topbar-capsule`). Contents, left to right: the **mark** — a coin, the player's picture on its face and the Orivo ring on its back, one control — then the page links (`Library`, `Store`, `Me` behind Beta, `Settings`), a hairline, the search, the feedback button when Sentry is configured, and the bell **only when it holds something unread**.
- The capsule is quiet glass: a .5px hairline, no colour of its own, no glow. Its blur is painted by `::before`, never by the capsule itself — an element with a backdrop filter becomes the backdrop root of everything inside it, and the menus it opens would blur nothing.
- A pointer resting on the mark turns the coin over (one 620ms turn, the same curve back); nothing else in the bar animates on hover.
- The mark opens one menu: the profile card (picture, name) on top, then the library sources. There is no separate avatar button.
- Page links are glyphs (`src/topbar-nav.ts`), all from Phosphor (MIT) so the bar is one family: `squares-four`, `storefront`, `user`, `gear-six`, plus `magnifying-glass` and `bell`. The regular outline elsewhere, Phosphor's fill for the page on screen. Glyphs are picked from that set, not drawn. No page shows its name: every link is the same round slot, its name in `aria-label`. Glyphs never grow or move; a state changes only their opacity (.5 at rest, .85 under the pointer, 1 for the current page), never with a translucent colour, so crossing strokes do not paint twice.
- The current page sits on a travelling plate: plain white at 10%, no rim, no light. It slides on one eased CSS transition, no overshoot (`placeNavIndicator`, `.nav-indicator.is-moving`).
- **One focus look.** With the keys or a pad, the reached control wears a 14% plate and a 1.5px white inner hairline — the same on every control, on the same 200ms. On a page link the travelling plate itself takes it: the link draws no ring of its own over the plate.
- **Reaching a link opens its page.** With the keys or a pad (`body[data-input-mode]` keyboard or gamepad), focus landing on a link navigates at once — no second press. The pointer still clicks. Coming up into the bar always lands on the current page's link (`data-nav-selected`), so entering the bar never changes page. LB / RB still cycle the pages from anywhere.
- Exactly one navigation link carries `aria-current="page"`. A game detail page resolves to the entry it was opened from: `?from=store` marks Store, everything else marks Library.
- The search is a magnifier until it is reached (focus, the keys, or a query typed); the field then opens out of it and the capsule widens around it. A hover alone does not open it.
- The capsule grows to the right only, so a longer page name or an open search never moves the mark; nothing else on the page moves.
- On a phone — the compact height with only a finger to point (`html[data-device="phone"]`, set by `src/form-factor.ts`) — the capsule loses its glass and the bar at rest is the mark and, when there is a notice, the bell. The navigation comes out of the mark with its menu and goes back with it: the pills keep their place hidden (`visibility`), so nothing in the bar moves when they appear, and a press on a pill counts as inside the menu, so the finger landing on it never hides it before its click. Icons alone have no text shadow to read by over the artwork, so on a phone every pill and the bell sit on a dark glass plate, the current page's lit. The search is not shown on a phone at all. A desktop window dragged as short is compact but not a phone, and keeps the whole bar.
- `--topbar-height` (76px on desktop, declared on `:root`) is the single source of truth for the vertical space the topbar occupies; the capsule (`--topbar-bar-h`, from `--halo-item` and `--halo-pad`) always fits inside it.

#### Notifications — the one surface that speaks unasked

- The bell sits at the right end of the capsule, and only while it holds something unread (`bellShown`): once its panel has been opened and closed again, or the last notice dismissed, the bell goes, and focus that was in its panel lands on the mark. A new notice brings it back. Everything it carries is optional advice about something optional (an artwork key, a store price feed), so it is the quietest control in the shell: an unread dot, one short shake on arrival, and a card that waits.
- It is a **disclosure, not a dialog**. The shell has no `role="dialog"` anywhere and no focus trap; `aria-expanded` on the bell plus a named `role="group"` panel say everything a dialog role would. Escape closes it and returns focus to the bell.
- A notice never fires on arrival — each waits out its own delay of app time. It is delivered once, and never again after it is dismissed. It is also re-checked against the app as it stands on every tick: a key added, or a page visited, retires the notice about it before it is ever shown.
- No counts, no badges with numbers, no toast, no modal, no sound. If something genuinely needs a response, it belongs on the surface it is about, not here.

#### The Library with nothing in it — the welcome screen

- An empty catalogue is an answer, not a gap. It is never filled in with fixtures: the showcase games exist behind a debug toggle in Settings › General › Experimental and nowhere else.
- The welcome screen stands **inside the Library page host**, in front of the same wallpaper, with the Library's own furniture (hero, rail, browse bar, arrows) taken out of the layout rather than merely covered — so nothing behind it is tabbable. Connecting a store dissolves into the library instead of navigating away from it.
- Nothing is shown until the first library load has answered. A hero with no game in it, and a welcome screen shown to someone whose library is about to arrive, are both a lie told for one frame.
- The name in the heading is the **brand wordmark** (`/media/orivo-logo.png`), never type the app sets itself. A logo redrawn in the interface font drifts from the logo everywhere else the moment either one changes. Its `alt` completes the heading, so the accessible name stays "Welcome to Orivo" even if the artwork never decodes, and the intrinsic size on the tag holds the box open until it does.
- Its right-hand panel is a task, not a place: at most three views deep (choice → stores → one store), each one press from the one before it, and no address of its own. It calls the same connectors Settings does — never a second copy of them — so the two surfaces can never disagree about a sign-in.
- It is one of three moments in Orivo staged with motion — the other two are starting Orivo and starting a game, below: a single arrival, `transform` and `opacity` only, and a slow drift on the artwork. Under reduced motion all of it is removed outright rather than shortened, because a staged screen's *delays* are what would otherwise leave it blank.

#### Starting Orivo — the startup animation

- One light in a dark room: the void, the ring's own light cast behind it (violet up and to the left, blue down and to the right, the way the mark is lit), the ring, a single glint travelling once around it, and the wordmark. Nothing else, and no words.
- It belongs to the app starting. The markup lives in `index.html`, outside `#app`, held back (`hidden`) until the bundle reveals it just before mounting the shell — in the desktop and mobile apps. The browser preview reloads all day, and an arrival on every load cost the end-to-end suite a fifth of its time in repaints, so there it plays only with `?boot`. Its sheet (`src/boot-splash.css`) is a render-blocking link — never an inline `<style>`: Tauri gives every inline style a nonce, and a nonce in `style-src` turns `'unsafe-inline'` off for the whole application. The native window is created `#0b0b0d` (`backgroundColor`) and the page is that same void, so nothing white ever shows before it.
- It stands until the first library load has answered and the scene's artwork has decoded (that wait is capped at 700 ms), so what it uncovers is the real scene and never the empty backdrop. The arrival holds the screen for 1.4 s from the start of the page, once per session; it never stays longer than 6 s, whatever the library does. Its exit is the void lifting off the scene while the mark comes forward a touch.
- It never takes input: `pointer-events: none` and `aria-hidden`. A click during the arrival reaches the shell behind it.
- Every element rests in its arrived state; keyframes only say where it arrives from, filled backwards and never forwards — a forwards fill holds the very values the exit transitions change, and a transition never starts on a value an animation holds.
- Under reduced motion there is no arrival, no hold and no exit: it is there, then it is not. The Animations preference (Settings › General) is remembered by the WebView itself, so the first frame of the next start already honours it before the host is asked.

#### Starting a game — the launch splash

- Play, Enter, the controller and the game page's Play all open it, over the whole shell, topbar included: the artwork and the wordmark the Library's hero shows for the game (the title when there is no wordmark), the word "Starting", an indeterminate bar, and the ring in the corner the browse bar would be in. Pressing Play changes the scene around the art rather than the art itself. The art pushes in slowly, never fast enough to be noticed doing it.
- It is a task, not a page: no route, and the shell behind it is `inert` while it stands. Escape — B on a controller — takes the player back to Orivo; the launch carries on. No other key reaches the shell, and Enter never starts a second game.
- A launch that fails gets the splash out of the way of its error, which the scene reports exactly as before. A Wine game that gives up inside its startup window does the same.
- Once the game is on screen, Orivo steps aside: hidden on macOS, as ⌘H would (⌘-Tab and the Dock bring it back exactly as it was), minimised on Windows and Linux. "On screen" is what the WebView can know: Orivo was covered (the page went hidden), or — for a game Orivo started itself — Orivo lost the foreground. A store's client takes the foreground the moment it is asked, long before its game exists, so for those only being covered counts. The splash stands 1.6 s first whatever happens, and a launch that shows neither signal still steps aside 12 s after it was accepted, so a game that opened behind Orivo is never left there. A player who comes back to Orivo while the game starts has decided something: Orivo stays.
- *When a game starts* (Settings › General) can keep Orivo open instead; the splash then fades back to the library after its beat. Phones switch to the game's app by themselves, so there the setting does not exist.
- Reduced motion keeps the splash and drops its motion: no push-in, no travelling light — the bar glows evenly instead, which still reads as busy rather than stuck — and no fades.

#### Settings sidebar — the only sidebar

- Settings owns the one vertical sidebar in the application (`nav.settings-sidebar`, `role="tablist"`, `aria-orientation="vertical"`). It is internal to the Settings page: it does not exist on Library, Store, game detail or not-found, and it is not a second level of global navigation.
- Sections behave like tabs: `aria-selected`, `aria-controls`, and roving Arrow / Home / End keyboard navigation scoped to the Settings host.
- On narrow widths the layout collapses to a single column and the sidebar becomes a static horizontal list instead of a sticky column.

#### Settings is a page, not a modal

This replaces the old modal/backdrop pattern. Settings now has:

- no backdrop and no dimmed page behind it,
- no close button — leaving is a navigation (another nav entry, or Back),
- no focus trap,
- no Escape-to-close.

#### Places vs tasks — the rule for the next surface

- A **place** is a destination: it can be linked to, returned to, and left with Back. Places are pages. A place gets a route, a page host, and a `PageRestoreState`.
- A **task** is a bounded flow the user starts and then finishes or abandons. It has no address and must not destroy the page underneath. Tasks stay overlays.
- Overlays such as the notifications panel, the library source menu, and the launch menu are tasks: they float above whichever page is active, never tear the shell down, and Escape closes them from anywhere.
- When adding a surface: if it deserves a URL and a Back button, build it as a page. If it is something the user *does* and then dismisses, build it as an overlay task. Do not build a place as an overlay to save routing work.

#### Route grammar

Routes live in the hash. The parser is total: every input resolves to an `AppRoute`, never to a thrown error.

- `#/library` — the default. `#`, `#/` and an empty hash all resolve here.
- `#/store` — optional `?store=<all|playstation|xbox|nintendo|steam|epic|plugin:<plugin id>[:<key>]>` and `?q=<text>`. An unknown store falls back to `all` ("Tout"); the filters of the old Store (`category`, `platform`) are dropped. Serialising omits defaults, so the canonical Store URL is bare `#/store`.
- `#/games/<gameId>?from=library|store` — `from` accepts only those two values, anything else becomes `null`. `gameId` is percent-encoded in the hash.
- `#/settings/<section>` — sections are `general`, `libraries`, `plugins`, `data`, `about`. `#/settings` alone means `general`; `#/settings/appearance`, folded into General, opens General and is rewritten to its address. `?attachGame=<gameId>` targets the plugins section. An unknown section is **not** silently corrected to `general`: it is a not-found.
- Anything else — not-found, carrying the path it could not resolve. The page names that path and offers one way back to the Library.

Ids and trust across the boundary:

- Game ids crossing IPC are **opaque**: `steam:<appid>`, `local:<sha256>`. They are references the host already owns, never paths, URLs or commands. Never parse them for display; never construct one in the UI.
- A route segment that fails to decode, or that contains NUL, `/` or `\`, is rejected as not-found rather than repaired.
- No URL, filesystem path, executable or command line is ever accepted from the WebView. The route carries the opaque id and nothing else; the native host resolves everything else itself.

#### Page lifecycle

Each page implements `mount` / `activate` / `deactivate` and is driven by a lifecycle host wrapping its own `div.app-page`.

- `mount(container)` runs once, lazily, on first activation.
- `activate({ route, signal, restoreState, isCurrent })` runs on every entry. The host first aborts the previous activation's `AbortSignal` and bumps a generation counter.
- `deactivate()` returns a `PageRestoreState` (or `null`) and runs only when the route's page actually changes — a change of section, category or query inside the same page is a re-activation, not a remount.
- The inactive host is `hidden` **and** `inert`. Both are required: `hidden` removes it visually, `inert` takes it out of the tab order, the accessibility tree and hit-testing. A page that is only `hidden` is still reachable by keyboard.
- **Late async responses are discarded, not applied.** Work started by an activation checks `isCurrent()` (or its `AbortSignal`) before touching the DOM and returns silently otherwise. An abort is a normal outcome and never surfaces as an error toast.
- `PageRestoreState` is stored per page and replayed only when *returning* to that page — Back, or a repeat visit — never on a fresh navigation. It carries `scrollTop`, `focusKey`, and optionally `selectedGameId`, `query` and `filters`. There is a single scroll field: the Library rail is horizontal and stores its `scrollLeft` in it.
- Focus restoration happens after layout (`requestAnimationFrame`) and re-checks `isCurrent()` before focusing, so a fast Back-then-forward never steals focus into a page that is no longer visible.

#### CSS ownership

- `styles.css` owns the global layer: tokens, topbar, shell, the `.app-page` hosts, the Library scene and Settings.
- Every page added on top of the shell owns exactly one stylesheet with a class prefix reserved to it: `store-` in `store-page.css`, `gd-` in `game-detail-page.css`. A page never styles another page's classes and never restyles a shell class.
- **A page stylesheet must not fight the shell's top padding.** The shell gives scrolling pages their clearance with `.app-page--scroll { padding-top: var(--topbar-height) }`. No negative top margin, no `padding-top: 0` on the host, no repositioning of the host, no re-declaring `position` or `inset` on `.app-page`. A page that needs full-bleed artwork under the topbar draws it inside its own root element instead of cancelling the shell's padding.

### 4.2a Store — une marque à la fois

Maquettes : `docs/design/store/`. On doit comprendre au premier coup d'œil que c'est un store.

- **Une marque à l'écran.** Sa couleur d'ambiance lave toute la page (un seul token, `--store-accent`, enregistré comme couleur pour que le changement de store soit un fondu) ; son logo officiel et ses machines officielles tiennent le haut de page, posées sur une ligne de lumière avec leur reflet. Sources et conditions d'usage : `docs/frontend/store-brand-assets.md`.
- **Deux chevrons, pas de barre.** Un à gauche, un à droite, qui parcourent en boucle Tout, PlayStation, Xbox, Nintendo, Steam, Epic puis les stores ajoutés par les plugins. Aucun nom de store imprimé : le masthead dit où l'on est.
- **Des rangées de trois grandes cartes paysage** (deux sous 900 px, une sous 600 px) : « Recommandé pour toi », « Les mieux notés » numérotés 1-2-3 sur la note de la presse publiée et sur rien d'autre, puis le reste. Les cartes grandissent avec la fenêtre : une télé a des cartes plus grandes, pas plus de colonnes.
- **Seulement les exclusivités.** Une marque n'affiche que ses exclusivités (`exclusiveTo`, une donnée curée et sourcée) ; tant qu'aucun jeu n'en porte, « Tout » garde toute l'étagère et une marque montre un état vide.
- **La carte ouvre la page du jeu (§4.2b).** Pas de panneau à part : la bande part du rectangle de la carte et se pose en place, sans mouvement sous mouvement réduit. Un bouton d'achat par boutique qui vend le jeu : un bouton de la bande, à la taille des autres (58 px, 44 px sur téléphone, comme Favourite et « … »), à la couleur de la marque (Steam `#1b2838`, PlayStation `#003791`, Xbox `#107c10`, Switch `#e60012`, Epic `#2f2d2e`, Humble `#cb272c`, GOG `#86328a`, Instant Gaming `#ff5400`), son symbole officiel seul, sans nom, et son prix sur une seule ligne ; deux par rangée au plus. Le nom reste dans l'intitulé d'accessibilité. Une boutique sans symbole garde son nom plutôt qu'un bouton vide. Le compact tient au nombre d'éléments, jamais à la taille des boutons. Une boutique qui ne vend plus est grisée, « Indisponible » à la place du prix ; un prix non vérifié s'affiche « — », un prix ancien s'affiche en italique, et l'infobulle dit d'où il vient. Un jeu Windows seul porte une pastille, sans bloquer l'achat. Pas de succès ni de fil d'activité sur un jeu du store : il n'y a pas de compte derrière. L'installation Quicky est dans la bande, en violet : un titre que Quicky connaît s'installe, sinon le bouton cherche le jeu et laisse choisir parmi les résultats proches, sans rien installer seul. Un jeu de plugin a la même page : l'hôte la fournit, et son bouton ouvre la page que le plugin donne, avec le prix que le plugin annonce, sans le vérifier.

### 4.2b Page d'un jeu — un cadre, pas un document

- **Tout tient dans l'écran. La page ne défile pas.** Elle est une grille à deux rangées: la bande hero en haut, et une grille de panneaux qui se partage exactement ce qui reste. Une section n'est jamais cachée sous une ligne de flottaison.
- Un panneau qui contient plus que sa case **défile chez lui**, dans sa propre carte. C'est le seul défilement de la page.
- **La bande prend deux tiers de l'écran, le bandeau d'information le tiers restant.** L'artwork et la galerie sont ce pour quoi on ouvre la page d'un jeu; les panneaux sont compacts par conception, d'une graisse en dessous du reste de l'app. La bande a un plafond (`clamp`), pas une hauteur libre: ce qu'elle n'utilise pas appartient aux panneaux.
- Un panneau qui a plus à dire que sa case se termine par un **fondu** de quelques pixels. Une ligne tranchée net se lit comme un bug, un fondu comme une invitation. Elle réserve deux rangées en haut — celle du topbar et celle de la pastille retour — parce que sa colonne de texte est alignée en bas et remonterait dedans.
- Sur une fenêtre courte, la bande cède la première: elle rétrécit, et elle cesse de répéter le temps joué et les succès, que les panneaux disent déjà.
- **Game info ne disparaît jamais.** Un jeu chargé a toujours quelque chose à y dire: au minimum d'où il vient. Le panneau s'évanouissait pour tout titre dont le store ne publie ni studio, ni date, ni genre, ni plateforme — la majorité d'une bibliothèque Microsoft Store ou locale — et laissait un trou dans la grille.
- **Les succès sont nommés, pas illustrés.** Aucun store auquel Orivo parle ne publie d'art de badge; un trophée et le nom du succès disent quelque chose, cinq jaquettes empruntées à la bibliothèque ne disent rien.
- **Le fil d'activité est une liste**, une entrée par ligne. Trois cartes côte à côte dans un tiers de page se coupaient à un mot par ligne.
- **La galerie de droite est bornée par la bande et défile.** Ses tuiles gardent leur cadre 16:9: se partager la hauteur donnait 2px par tuile sur une galerie de quatorze images, et les laisser à leur taille naturelle en tranchait une sur le bord de la bande.
- Les états de chargement, d'erreur et de page introuvable ne prennent pas ce cadre: ce sont des états courts et centrés, qui paraîtraient perdus étirés sur un viewport. Ils gardent le geste d'ouverture : la notice se déplie depuis le rectangle de la carte, comme le hero.

### 4.4 Réglages et panneaux de plugin — limpide, visuel, compact, épuré

**La règle à lire avant de dessiner un panneau de Settings ou de plugin.** Chaque panneau construit sans elle est sorti trop bavard, et il a fallu le reprendre à la main. Les reprises du 25 octobre et du 15 novembre 2026 en sont l'origine : Libraries en cartes, Plugins en cartes avec un panneau de détail, Wallpaper Searcher par source, mise à jour en puces.

**Principe :** un panneau se comprend d'un coup d'œil. Ce sont la forme et la couleur qui donnent l'information : logo, pastille, bouton. Le texte nomme les choses, il ne les explique pas. Si un panneau a besoin d'une phrase pour être compris, c'est sa structure qu'il faut revoir, pas sa phrase.

#### Le texte

| Élément | Budget | Oui | Non |
| --- | --- | --- | --- |
| Libellé | 1 à 3 mots | `Outils de build` | `xcodegen, zstd et glslang` |
| État | 1 à 2 mots, dans une pastille | `Manquant` · `Prêt` · `Xcode 26.4` | `Manquant : lz4,capstone,fontTools,nsz,zbic` |
| Bouton | un verbe, avec son objet s'il le faut | `Installer` · `Construire` | `Construire une IPA iPhone…` sous une phrase d'aide |
| Ligne secondaire | un fait, 6 mots au plus | une version, `2 sur 9` | une phrase avec un sujet et un verbe |
| Vide | rien : la section n'est pas dessinée | — | `Les jeux que vous construisez apparaissent ici, avec leurs réglages.` |

- **Aucun paragraphe dans un panneau.** Pas d'intro sous l'en-tête : l'icône, le nom et la pastille de catégorie disent déjà de quoi il s'agit. Pas de note sous un bouton. Une précision utile va dans le `title` de l'élément (son infobulle) ou derrière un (i).
- **Ce qu'Orivo fait en coulisses ne s'affiche pas.** Une phrase comme « Orivo transmet votre prod.keys et ne l'ouvre jamais » ou « Choisissez le dossier qui contient… » est une garantie ou un mode d'emploi. Sa place est dans `docs/`, ou dans le sélecteur natif qui s'ouvre au clic.
- Les détails longs restent dans l'infobulle, comme une liste de modules ou un chemin de logs. Une pastille ne grandit jamais avec la donnée qu'elle porte.

#### La forme

- **Une ligne par chose.** Le libellé à gauche, la pastille d'état, puis une seule action à droite (`plugin-field`). Les lignes sont séparées d'un filet : jamais de carte dans une carte, ni de bloc de code.
- **Un état est une pastille.** On utilise `ws-pill` (neutre) et `ws-pill--on` (prêt ou connecté). La couleur porte l'état, le mot le confirme.
- **Ce qui est réglé se replie.** Une liste de prérequis ne montre que ce qui manque. Quand tout est prêt, elle tient en une ligne avec une pastille `Prêt`. Un compteur (`6/9`) est une pastille, pas un titre.
- **Le bouton fait la chose, dans Orivo.** On ne montre pas de commande à copier, et on n'ouvre pas de Terminal. Le bouton lance la commande sans poser de question (`-y`, `NONINTERACTIVE`), et l'hôte choisit la commande à partir de l'id que la page lui envoie. Pendant que ça tourne, la ligne montre une barre et la dernière ligne de sortie ; un chevron déplie le log complet, qui s'ouvre de lui-même en cas d'échec. Une commande administrateur passe par la fenêtre de mot de passe de macOS. Quand plusieurs étapes s'enchaînent, l'en-tête propose « Tout installer ».
- **Une action principale par panneau.** Elle va dans l'en-tête (`plugin-detail__actions`, `plugin-install-button`). Les actions de ligne restent discrètes (`settings-button--quiet`). Une action rare devient une icône avec son `aria-label`, comme Vérifier à nouveau avec `refresh`.
- **Une collection est une grille.** Stores, plugins et sources s'affichent en petites cartes sur 2 ou 3 colonnes : logo, nom, bouton. Jamais en longues lignes empilées.
- **L'avancé est fermé par défaut.** Les termes de recherche, la version, les journaux et les profils techniques vont dans un `<details class="plugin-more">` fermé, ou derrière Beta features.
- **Une progression, c'est une barre et une ligne.** La ligne a la forme `Étape 2/7 · Shaders · ~12 min`, avec un seul bouton Arrêter. À la fin, une ligne : le résultat, ou l'erreur telle que l'outil l'a dite.
- **Les titres de section** (petites capitales `plugin-detail__section`) n'apparaissent que si le panneau a au moins deux sections visibles.
- **Un parcours qu'on suit une seule fois** (l'appairage de Game streaming) pose **une question à la fois** dans le panneau de droite (`gs-flow`) : en grand, un seul bouton principal (`gs-cta`), les choix en tuiles (`gs-tile`, sélection = `plugin-card.is-selected`). Une fois prêt, il ne reste qu'un bouton et un menu ⋯ (`pluginMoreMenu`) pour le reste. Pas pour une liste de prérequis.

#### Les composants à reprendre

Il ne faut pas créer de composant tant qu'un de ceux-ci convient :

| Composant | Classes |
| --- | --- |
| En-tête de détail | `plugin-detail__header` · `plugin-icon` · `plugin-pill` · `plugin-detail__actions` |
| Bouton | `plugin-install-button` (principal) · `settings-button settings-button--quiet` |
| Ligne | `plugin-fields` / `plugin-field` · `plugin-field__label` · `plugin-field__inputs` |
| Fiche | `plugin-facts` / `plugin-fact` (libellé · valeur) |
| État | `ws-pill` · `ws-pill--on` |
| Avancé | `details.plugin-more` · menu ⋯ `pluginMoreMenu` (`plugin-dots`, `plugin-menu`) |
| Grille | `plugin-card` · `.source-grid .source-account-row` |

#### Avant / après — Switch (nxnative), 21 novembre 2026

| Avant | Après |
| --- | --- |
| Une intro de deux lignes sous l'en-tête | rien |
| `6 SUR 9 PRÊTS` comme titre de section, et `Vérifier à nouveau` en toutes lettres | `Prérequis`, la pastille `6/9`, une icône ↻ |
| `xcodegen, zstd et glslang` / `Manquant : glslang` | `Outils de build` · pastille `Manquant` (glslang dans l'infobulle) · `Installer` |
| Une phrase d'aide sur deux lignes au-dessus des boutons de build | `Construire pour ce Mac` · `IPA` ; l'aide passe dans l'infobulle |
| `Installez d'abord ce qui manque ci-dessus.` | les boutons sont désactivés, et la pastille `6/9` dit pourquoi |
| `Les jeux que vous construisez apparaissent ici…` | la section n'existe pas tant qu'il n'y a pas de jeu |

## 5. Hero Cinématique partagé

- Le hero est une image plein fond de jeu, non une carte.
- Image visible sur toute la zone haute, avec overlay noir vertical et horizontal:
  - haut: `rgba(20,18,20,0.35)`
  - gauche: `rgba(12,13,15,0.42)`
  - bas: `rgba(11,11,13,0.88)`
- **La scène du Selector fait exception et n'assombrit que deux bords.** L'artwork y est rendu à pleine intensité, sans voile global et sans dégradé haut: le sol sous le rail et la barre de navigation, transparent à mi-hauteur, et une ombre légère à gauche sous le bloc texte, éteinte à mi-largeur. Les deux restent très en-dessous du lavis d'origine (`.92` au bord, encore `.6` au quart) — le sujet de l'image n'est jamais dans l'ombre. Le reste du contraste vient de l'ombre portée du texte, pas d'un assombrissement de l'image.
- Le sujet principal de l'image doit rester visible vers centre-droit.
- Texte hero positionne gauche, jamais centre:
  - eyebrow 16px "Jump back in"
  - titre Home / Game Hub 44-52px environ, poids 650
  - metadonnees en ligne avec petites icones circulaires
- Actions sous metadata:
  - bouton Play primaire 112 x 44px, rayon 999px, fond Violet Frost, texte sombre `#14131A`
  - boutons icon-only secondaires 44px, cercle, fond Smoked Glass
  - gap 10-12px entre actions
- La zone hero laisse voir les cartes d'achievement et de stats en surimpression basse, mais celles-ci restent dans leur propre zone sans recouvrir le titre.

Dans le Selector, les cartes d'achievement et de stats sont absentes du premier niveau. Le titre passe à 64-76px, le bouton Play à 132 x 48px et le rail `Recently Played` devient la seule couche de contenu persistante au-dessus du bas du hero.

## 6. Composants

### Boutons

- **Primaire**: pill 44px haut, padding horizontal 24px, fond `linear-gradient(135deg, #F0EEFF, #BDB4FF)`, texte `#15131F`.
- **Icon-only**: 44px carre/cercle, fond `rgba(255,255,255,0.12)`, bordure `rgba(255,255,255,0.14)`.
- **Hover**: augmenter luminosite de 6%, bordure `rgba(255,255,255,0.22)`.
- **Active**: `transform: translateY(1px) scale(0.98)`.
- Pas d'outer glow neon. Les ombres restent sombres et diffuses.

### Cartes verre

- Fond: `rgba(32,31,34,0.58)` avec `backdrop-filter: blur(22px) saturate(130%)`.
- Bordure: `1px solid rgba(255,255,255,0.12)`.
- Rayon: 12px pour cartes standard, 14-16px pour widgets droite.
- Ombre: `0 18px 48px rgba(0,0,0,0.35)`.
- Padding:
  - petites cartes: 14-16px
  - widgets droite: 16-18px
  - cartes systeme: 14px vertical, 16px horizontal
- Les cartes sont translucides; leur couleur doit laisser deviner le hero ou les jaquettes derriere.

### Jaquettes de jeu

- Ratio principal: 16:9.
- Rayon: 8px.
- Bordure: `1px rgba(255,255,255,0.12)`.
- Overlay image: gradient bas `rgba(0,0,0,0.72)` vers transparent.
- Texte toujours en bas gauche, padding 12px.
- Etat selectionne: bordure Orivo Violet 1.5-2px, shadow interne/externes violettes tres discretes `rgba(125,84,244,0.35)`.
- Pas de cartes blanches, pas d'icones generiques a la place des images.

### Avatars & statuts

- Avatars ronds 28-36px avec image reelle ou illustration de personnage.
- Stack amis: avatars chevauches de 8-10px maximum, bordure sombre 2px.
- Statut online: point 7-8px vert, position bas droite, bordure sombre 2px.
- Statut away: point gold identique.
- Badge `+7`: cercle translucide 32px, texte 12px.

### Widgets droite

- Largeur 266-300px.
- Empilement vertical, gap 12-16px.
- Premier widget accueil: fond violet sombre translucide `rgba(72,43,130,0.38)`, icone/logo en bloc flou a droite.
- Liste amis: lignes 46-52px, avatar 32px, nom 13px, statut 12px.
- Activite recente: lignes 42-48px, icone/mini avatar, timestamp a droite en Ash Metadata.
- Systeme: labels 12px, barre 4px haut, track `rgba(255,255,255,0.10)`, valeur alignee droite.

### Barres de progression

- Hauteur: 3-5px selon contexte.
- Track sombre translucide.
- Remplissage violet par defaut, avec segments bleus/golds seulement pour stats systeme.
- Extremites arrondies.
- Pas de jauges circulaires.

## 7. Layout des Sections

- Les sections horizontales utilisent des rails de cartes, pas une grille uniforme à 3 cartes.
- **Selector**: le premier rail est `Recently Played`; il reste visible dans la scène et accompagne la sélection du hero.
- **Selector**: cartes de 220-240px de large, avec une carte active et des voisins immédiatement navigables.
- **Home / Game Hub**: `Continue playing` utilise des cartes plus grandes, 172-180px x 145-150px environ.
- **Home / Game Hub**: `Collections` utilise des cartes plus petites, 166-180px x 114px environ.
- **Home / Game Hub**: `Recently added` est un rail bas partiellement visible si l'écran manque de hauteur.
- Titres de section alignes a gauche, margin-bottom 10-12px.
- Bouton fleche de rail: icon-only discret a droite, jamais gros CTA textuel.
- Les cartes doivent garder une taille stable; le texte ne doit pas agrandir la carte.

## 8. Iconographie

- Style line icon, stroke 1.75-2px, coins arrondis.
- Taille nav: 17-18px.
- Taille metadata: 14-16px.
- Taille action: 16-18px.
- Couleur inactive `#C8C5CF`, active Moon White.
- Utiliser des icones simples: home, grid, archive, shopping bag, trophy, activity, users, download, settings, search, play, bookmark, more-horizontal, arrow-right.

## 9. Images & Direction Artistique

- Les images sont indispensables. Une interface Orivo sans jaquettes ni scene hero est invalide.
- Priorite aux visuels de jeux cinematiques: paysages, personnages, scenes contrastees.
- Chaque image recoit un overlay sombre pour garantir la lisibilite.
- Les couleurs des images peuvent apporter chaleur et variete, mais l'UI garde sa palette sombre + violet.
- **Pas de teinte d'ambiance.** Le verre reste noir/gris, quelle que soit l'image derrière lui. Une teinte empruntée à l'artwork a été essayée dans les deux sens — colorée, puis quasi neutre avec un niveau suivant la clarté de l'image — et les deux se lisent comme une interface qui change d'avis. La lisibilité sur l'artwork est l'affaire de l'ombre portée et des deux scrims de scène.
- Eviter les images stock abstraites, floues ou purement decoratives.

## 10. Responsive

- **Selector desktop large**: rester fullscreen, sans sidebar; conserver la lisibilité du bloc hero et laisser le rail déborder légèrement à droite.
- **Selector 16:10 / MacBook**: réduire les marges verticales du hero avant de réduire le titre; le rail reste ancré en bas.
- **Selector écran externe 16:9**: préserver le bloc texte à gauche et le sujet de l'artwork à droite; ne pas étirer l'image sans crop contrôlé.
- **Home / Game Hub desktop large**: conserver sidebar 240px + contenu + widgets droite.
- **Home / Game Hub desktop étroit**: réduire colonne droite à 260px, compacter gaps à 20px.
- **Tablet (< 1024px)**: transformer la colonne droite du Home en rail horizontal sous le hero.
- **Téléphone en paysage** (hauteur ≤ 560px et un doigt pour seul pointeur — `html[data-device="phone"]`): immersif, la scène est l'écran en **split horizontal**. Sur Android, la barre d'état et les boutons de navigation sont masqués (`MainActivity.kt`); un glissement depuis le bord les montre un instant, par-dessus la scène, sans rien déplacer. La topbar place la capsule de navigation (`Library`, `Store`, `Settings`) **en haut à gauche** avec indicateur glissant — navigable aussi au swipe horizontal (`src/phone-page-swipe.ts`) — et regroupe **en haut à droite** la pièce profil à l'extrémité droite avec les boutons notifications et feedback juste à sa gauche. Côté pile (à gauche par défaut, inversable intégralement à droite via *Paramètres › Général › Côté de la pile* / `data-deck-side="right"`), les jeux forment une **pile verticale de cartes paysage** (`src/phone-deck.ts`, 2 cartes visibles au-dessus et 2 en dessous, suivi tactile 1:1, ressort amorti et rubber-band aux bornes avec retour au début/à la fin en tirant franchement) au-dessus d'un scrim léger (laissant le wallpaper du jeu lumineux et dégagé) et du bouton de tri rapide aligné en bas du même côté dans le style verre/typo de la navbar, tandis que la sélection par source reste centrée sur la grille de la barre basse. À l'opposé, centré verticalement, le bloc hero (wordmark et bouton Play de 44px, sans nom de studio) fait face à la carte active. Sur la page **Game Info**, la topbar est masquée pour remonter *Back to Library* en haut à gauche ; la première vue (`100svh`) laisse toute la place au fond (wallpaper ou trailer) avec titre et Play en bas à gauche, et les cartes d'infos apparaissent en glissant vers le haut. Une fenêtre desktop aussi courte garde le rail horizontal compact.
- Mobile (< 768px):
  - sidebar devient bottom nav ou drawer.
  - search bar prend toute la largeur disponible.
  - hero garde image, titre 34-38px, actions sous le titre.
  - toutes les sections passent en rails horizontaux scrollables avec snap.
  - aucun overflow horizontal de page; seuls les rails internes peuvent scroller.
- Touch targets minimum 44px.

## 11. Motion & Interaction

- Transitions standard: 160-220ms, `cubic-bezier(0.2, 0.8, 0.2, 1)`.
- Hover carte: `translateY(-2px)`, bordure plus claire, image legerement scale `1.02`.
- Selection carte: apparition de bordure violette + shadow douce, 180ms.
- Ouverture panneau/widget: fade + translateY(6px) vers 0.
- Progress bars: remplissage anime uniquement au montage, 500-700ms.
- Animer seulement `transform` et `opacity`; ne pas animer width/height sauf progression initiale controlee.
- Pas de rebond excessif, pas de curseur custom, pas de particules.

### Motion spécifique au Selector

- Changement de jeu: crossfade du hero sur 180-220ms, avec parallax très léger uniquement si la performance reste stable.
- Carte sélectionnée: scale maximum `1.02`, bordure violette et luminosité légèrement renforcée; aucun glow néon.
- Vidéo: démarrage après l'affichage de l'image ou du placeholder, sans retarder la sélection ni le bouton Play.
- Navigation rapide: si l'utilisateur parcourt plusieurs jeux, réduire les transitions intermédiaires et afficher directement le dernier état stable.
- Le mode réduction des animations désactive parallax, scale et particules, et conserve uniquement les fondus.

## 12. Regles d'Implementation CSS

```css
:root {
  --void-window: #0B0B0D;
  --abyss-sidebar: #151618;
  --obsidian-surface: #1D1C1D;
  --moon-white: #F4F2F7;
  --mist-text: #C8C5CF;
  --ash-metadata: #9B97A3;
  --dim-hint: #6F6A76;
  --orivo-violet: #7D54F4;
  --violet-frost: #DAD8FF;
  --online-green: #43D66B;
  --away-gold: #F2C94C;
  --glass-fill: rgba(255,255,255,0.08);
  --glass-strong: rgba(255,255,255,0.13);
  --glass-border: rgba(255,255,255,0.14);
  --soft-divider: rgba(255,255,255,0.08);
}

.glass-panel {
  background: rgba(32,31,34,0.58);
  border: 1px solid var(--glass-border);
  -webkit-backdrop-filter: blur(22px) saturate(130%);
  backdrop-filter: blur(22px) saturate(130%);
  box-shadow: 0 18px 48px rgba(0,0,0,0.35);
}

@supports not (backdrop-filter: blur(1px)) {
  .glass-panel {
    background: rgba(29,28,32,0.88);
  }
}
```

## 13. Anti-Patterns Interdits

- Pas de fond clair dominant.
- Pas de noir pur `#000000`.
- Pas d'Inter.
- Pas de violet neon, glow externe ou gradient flashy.
- Pas de cartes opaques qui cassent l'effet verre depoli.
- Pas de hero centre ou de landing page marketing.
- Pas de grille generique de trois cartes egales.
- Pas de boutons rectangulaires massifs quand un pill ou icon-only suffit.
- Pas d'emojis.
- Pas de texte filler du type "Scroll to explore", "Next-gen", "Elevate", "Seamless", "Unleash".
- Pas de spinners circulaires; utiliser skeletons ou barres de chargement.
- Pas d'images manquantes ou placeholders abstraits.
- Pas d'elements qui se chevauchent de maniere incoherente; chaque bloc garde sa zone.
- Pas de paragraphe d'explication dans un panneau de réglages, pas de commande à copier, pas de phrase pour un état vide (§4.4).

## 14. Content Honesty Rules

Orivo shows what it actually knows. These are product rules, not copy suggestions: they decide whether a component may render at all.

- **Never show a fabricated price.** An offer without a price or without a currency renders `Price unavailable` next to its provider — never a guessed figure, a rounded number, a `0`, `Free`, or a struck-through "was" price that was never verified. When a game has no offer at all, say so (`No offer` / `No verified offer`).
- **Flag stale or missing data explicitly.** An offer is stale when the provider marks it stale, when it has no verification timestamp, or when it was verified more than 24 hours ago. Stale offers are labelled inline (`may be outdated`, `not recently verified`) and carry a visible stale state. A stale price is never presented as a verified one.
- **Report provider health as it is.** `available`, `degraded`, `unavailable` and `not-configured` are distinct states with the provider's own message. A degraded or unconfigured provider is never rendered as healthy, and its absence is never hidden behind an empty result.
- **Render a section only when real data backs it.** Friends and Activity are the live examples: they exist in the layout only when the payload actually contains entries. No placeholder rows, no invented avatars, no "no friends yet" filler that implies a feature already ships. An absent section is more honest than an empty one.
- **Recommendation reasons must be factual.** They are derived from data on hand — tags, genres, platform support, session length, ownership — and are phrased as such (`Available on macOS`, `Works in short sessions`, `Story-rich campaign`). Three at most. Never any AI or cognitive claim: no "our AI picked this", no "learned from your habits", no "because you seem to…". If no factual reason exists, show none.
- Missing media is a stated fallback state, not an invented image: keep the final geometry, show the fallback surface, and never substitute unrelated artwork.

## 15. Accessibility Baseline

- **Visible focus, always.** `:focus-visible` draws a 2px `#c3b5ff` outline with offset. Focus styling is never removed; a component that needs a different indicator must provide one of at least equal visibility.
- **Everything is reachable by keyboard.** Interactive elements are real `button` / `input` elements, icon-only controls carry an `aria-label`, and decorative layers are `aria-hidden`. No click handler on a non-focusable element.
- **Only the active page is focusable.** Inactive page hosts are `hidden` and `inert`, so Tab never lands in a page the user cannot see.
- **`prefers-reduced-motion` is honoured, twice.** The system query collapses transitions and animations and forces `scroll-behavior: auto`. The Animations preference (Settings › General, `All` by default) mirrors it with `data-motion="reduced"` and wins over the system setting, so the app can be calmed down without changing macOS.
- **No autoplaying video, anywhere.** Trailers use `controls` and `preload="metadata"` with autoplay off, and start only on explicit user intent. Motion-only embellishments are attached only when motion is allowed.
- **Keyboard shortcuts are page-scoped.** The only shortcut shared by every page focuses the contextual search (`⌘K` / `Ctrl+K`, or `/` when not typing). Library shortcuts (arrows, Enter, `i`, `Shift+I`) return early unless Library is the active route, so they can never fire from the Store, a game detail or Settings. Escape belongs to whatever task is open — the launch splash, notifications panel, library menu, or launch menu — and otherwise blurs the search field.
- **Announce what changes on its own.** Regions that update without a direct user action use `role="status"` / `aria-live="polite"`; nothing announces assertively.

## 16. Checklist de Conformite

- La premiere impression est une scene de jeu sombre et immersive.
- **Selector**: aucun panneau lateral permanent; la navigation est horizontale et le hero reste dominant.
- **Home / Game Hub** (surface non livrée, cf. §4.2): la sidebar est fixe, translucide, macOS-like, avec un etat actif visible. Ne s'applique pas au shell actuel, dont la navigation est la topbar globale.
- L'accent violet apparait sur le logo, l'action primaire, la selection et les progressions.
- Les cartes laissent percevoir l'arriere-plan par blur et transparence.
- Les jaquettes portent l'identite visuelle; aucun rail ne semble vide.
- **Home / Game Hub**: les widgets droite restent compacts, lisibles et alignes.
- **Selector**: le titre, les actions et le rail restent lisibles sans widgets secondaires concurrents.
- Les textes secondaires sont doux, jamais blanc pur massif.
- Les interactions sont tactiles mais discretes.
- L'interface reste utilisable en fullscreen desktop et sans overflow global.
- **Application pages**: the topbar is the same on every page and exactly one navigation link is `aria-current="page"`.
- **Application pages**: the only sidebar is inside Settings, and Settings has no backdrop, no close button, no focus trap and no Escape-to-close.
- **Application pages**: every hash resolves to a page, an unknown one included; ids in the URL stay opaque.
- **Application pages**: the inactive page is `hidden` and `inert`, and Back restores scroll, focus and filters.
- **Application pages**: nothing on screen is a price, a section or a reason that the data does not actually support.
- **Réglages et plugins (§4.4)** : aucun paragraphe, les états en pastilles, une ligne par chose, ce qui est prêt replié, l'avancé fermé, les textes dans leur budget de mots.
