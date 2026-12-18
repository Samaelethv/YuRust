# YuRust — architecture

Réécriture native (egui, sans WebView ni Chromium), pour tenir sous ~200 Mo de RAM.

## Build et lancement

```

cargo build --release
cargo test
target\release\yurust.exe
```

Windows (MSVC) uniquement. Journal : `%LOCALAPPDATA%\YuRust\log.txt`.

Le dépôt est un **workspace cargo** ; `cargo build` / `cargo test` à la racine couvrent
ses trois crates :

| Crate | Dossier | Rôle |
|---|---|---|
| `ytmusic-native` | `.` (`src/`) | Application de bureau (egui, audio, tray, connexion, DPAPI). |
| `ytm-core` | `core/` | Cœur partagé, sans interface ni dépendance système : `api/`, `model.rs`, `session.rs` (`Session` + en-têtes), `genius_links.rs`. Le bureau l'importe à la racine (`use ytm_core::{api, model, genius_links}`) : les chemins `crate::api::…` restent valables. Fixtures : `core/tests/fixtures/`. |
| `ytm-mobile` | `mobile/` | Bibliothèque Android (uniffi) au-dessus de `ytm-core` : voir `mobile/README.md`. |

`boa_engine` (moteur JavaScript pur Rust, dépendance de `ytm-core`) est optimisé aussi en
profil debug pour les tests (profils dans le `Cargo.toml` racine).

## Architecture

```
main.rs ──► instance unique ──► auth::load ──► Session (ou anonyme)
        ──► api::Client::new(session)
        ──► player::Player::new(resolver = client.stream_info)
        ──► controls::Controls::new() ──► Receiver<ControlEvent> (tray, touches, SMTC)
        ──► eframe::run_native( ui::App::new(cc, AppContext{api, player, events_from_controls}) )
```

| Module | Rôle | Interface figée |
|---|---|---|
| `model.rs` (`ytm-core`) | Types de domaine partagés (`Track`, `Album`, `Playlist`, `Shelf`, `StreamInfo`, …), tous `Serialize/Deserialize/Clone/Debug`. | tout le fichier |
| `auth/` | Connexion Google (fenêtre tao+wry ouverte une seule fois), session chiffrée DPAPI ; `Session` et ses en-têtes `Cookie` / `Authorization` (SAPISIDHASH) viennent de `ytm_core::session`. | `Session`, `load`, `save`, `login_interactive`, `logout`, `Session::cookie_header`, `Session::authorization` |
| `api/` (`ytm-core`) | Client InnerTube bloquant : accueil, recherche, bibliothèque, playlist/album/artiste, radio, like, résolution du flux audio (`stream.rs` : ordre des clients et vérification ; `jsplayer.rs` / `jsengine.rs` : déchiffrement `s`/`n` par le player JS). | `Client::new`, `home`, `search`, `library_playlists`, `liked_songs`, `playlist`, `playlist_continuation`, `album`, `artist`, `radio`, `rate`, `stream_info` |
| `player/` | Thread audio dédié piloté par commandes : file d'attente, streaming AAC par plages HTTP, décodage symphonia, sortie rodio. | `Player::new(resolver)`, `play_queue`, `enqueue`, `play_pause`, `next`, `previous`, `seek`, `set_volume`, `state() -> PlayerState`, `events() -> Receiver<PlayerEvent>` |
| `ui/` | Interface egui sombre. Aucun appel réseau dans `ui()`. | `App`, `App::new(cc, AppContext)`, `AppContext` |
| `controls/` | Tray, touches média globales → `ControlEvent` sur un channel ; SMTC (à l'intégration). | `Controls::new() -> (Controls, Receiver<ControlEvent>)`, `ControlEvent`, `update_now_playing(&Track, bool)` |

Choix techniques : eframe/egui 0.37 avec le backend **glow** (plus léger que wgpu) ;
reqwest en mode `blocking` (rustls) ; canaux `crossbeam-channel` ; `Player` est
`Send + Sync` et se partage en `Arc<Player>`. Dans eframe 0.37 le dessin se fait dans
`App::ui(&mut self, ui, frame)` (et non plus `update`).

### Contrats entre modules

- Les méthodes de `api::Client` sont bloquantes : l'UI les lance sur des threads et
  récupère le résultat par channel + `ctx.request_repaint()`.
- Le lecteur ne connaît pas l'API : il reçoit un `StreamResolver`
  (`Arc<dyn Fn(&VideoId) -> Result<StreamInfo> + Send + Sync>`), qui est
  `client.stream_info`. Il le rappelle si l'URL expire.
- `PlayerEvent::Ended` signifie « fin de file » : l'UI décide (radio via `api.radio`).
- Les parseurs de l'API ne paniquent jamais sur un JSON inattendu.
- wry/tao ne servent **que** à la fenêtre de connexion (`auth::login_interactive`), exécutée
  dans le processus enfant `--login` (une seule boucle d'événements par process).
- Le moteur JavaScript (boa) ne tourne **que** dans le processus enfant `--js-solver`
  (`api/jsengine.rs`), lancé à la demande et arrêté après 2 min d'inactivité : il ne pèse
  pas sur la mémoire de l'interface.

### État actuel (intégration)

Tous les modules sont implémentés et câblés dans `main.rs`.

- **Lancement** : `main` charge la session DPAPI (`auth::load`) ; sans session l'app démarre
  en **mode anonyme** (recherche et lecture fonctionnent sans compte).
- **Connexion / déconnexion** : bouton en bas de la barre latérale. « Se connecter » lance
  `yurust.exe --login` (processus enfant : fenêtre tao+wry, écrit la session
  chiffrée, quitte), puis relance l'app avec `--restart`. Le processus principal n'a donc
  **jamais** de WebView2 ni de seconde boucle d'événements. « Se déconnecter » efface la
  session et relance de la même façon.
- **Instance unique** : mutex nommé `YuRust.SingleInstance` (`instance.rs`). Un
  2e lancement remet la fenêtre « YouTube Music » au premier plan puis quitte.
- **SMTC** (`controls/smtc.rs`) : un `MediaPlayer` WinRT (sans lecture) expose titre,
  artiste, album, pochette et état dans le volet média Windows ; ses boutons
  lecture/pause/suivant/précédent deviennent des `ControlEvent`. Mise à jour sur
  `PlayerEvent::TrackChanged` / `StateChanged`.
- **Journal** : `%LOCALAPPDATA%\YuRust\log.txt` (recréé à chaque lancement).
- **Test de bout en bout sans fenêtre** : `yurust.exe --smoke "daft punk"` fait une
  vraie recherche, lit (sortie audio réelle) 30 s, passe au suivant, `seek(40)`, pause, puis
  reprend à 85 s et exige une lecture au-delà de 90 s sur le même titre ; chaque étape est
  journalisée (code de sortie 0 = OK).
- **Tests réseau** (`#[ignore]`) : `cargo test network -- --ignored --nocapture`. Le test
  `api::stream::tests::network_logged_in_cookie_clients` lit la session DPAPI existante
  (`auth::load`) et teste le client à cookies ; sans session il le signale et s'arrête.

### Mesures (Windows 11, build release)

| Situation | Working Set |
|---|---|
| Fenêtre ouverte, accueil chargé, au repos | ~155 Mo (0 processus enfant, CPU ≈ 0 au repos) |
| `--smoke` (lecteur + API, sans UI), lecture | ~27 Mo (CPU total ≈ 1,1 s pour ~50 s de lecture) |
| Fenêtre ouverte, accueil chargé (9/11/2026, après l'ajout de boa) | 161 Mo (pic 167 Mo) |
| Processus enfant `--js-solver` (si utilisé) | ~95 Mo (pic ~314 Mo au chargement du player) |

Aucun `msedgewebview2` n'est lancé par l'exe (le login s'exécute dans un processus enfant
éphémère). Objectif < 200 Mo atteint.

### Limites connues

- **Flux audio complets (corrigé le 9/11/2026)** : les URLs `IOS` / `ANDROID` sont bridées à
  1 Mio (jeton PO exigé). `api/stream.rs` essaie désormais, avec un `visitorData` valide
  (endpoint `visitor_id`, ou celui de la session) : `VISIONOS` (URLs directes, sans JS),
  puis `TV_SAMSUNG` (`TVHTML5` 5.x, **avec les cookies** de la session, formats
  `signatureCipher` + `n` déchiffrés en exécutant le player `base.js`, mis en cache par
  version dans `%LOCALAPPDATA%\YuRust\player\`), puis les anciens clients
  mobiles. Chaque flux est vérifié par une plage au-delà de 2 Mio (206 attendu). Les URLs
  TV ne sont actives que 3 à 5 s après la réponse `player` : ce client ajoute ~4 s au
  démarrage d'un titre (et à chaque re-résolution, ex. un seek). Le premier titre servi par
  TV attend aussi le chargement du player JS (~5 s). Diagnostic :
  `YTMUSIC_STREAM_CLIENTS=TV_SAMSUNG` force un client.
- Mémoire du moteur JS (processus enfant `--js-solver`, seulement si `VISIONOS` échoue) :
  ~95 Mo, pic ~310 Mo pendant le chargement du player.
- Les touches média globales et les boutons SMTC sont testés unitairement (correspondance
  bouton → événement) ; leur effet sur une lecture réelle n'a pas été vérifié à la main.
- Windows (MSVC) uniquement.

## Travail en parallèle

Quatre workers modifient ensuite `auth/`, `api/`, `player/` et `ui/` **en même temps**
dans la même crate. Règles :

- Chacun garde son module **compilable à chaque sauvegarde** : avancer par petites
  étapes qui compilent.
- Ne modifier que son propre dossier (et ses fichiers de tests/fixtures). Pas de
  `Cargo.toml`, ni `model.rs`, ni `main.rs` : signaler un besoin en commentaire de tâche.
- Si `cargo build` échoue à cause d'un **autre** module, ne pas y toucher : attendre
  une minute et relancer.
- Pour s'isoler : `cargo check` (rapide) et `cargo test <module>::` (ex.
  `cargo test auth::`).
- Le dossier de build est le défaut `native/target` (pas de `CARGO_TARGET_DIR`
  particulier). Cargo verrouille le dossier de build : deux commandes simultanées
  s'attendent, c'est normal.
