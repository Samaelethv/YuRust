# YuRust pour Android

Application Android du client YouTube Music natif, sans publicité : même cœur Rust que le
bureau (`native/core`, exposé par `native/mobile` via uniffi), interface Kotlin + Jetpack
Compose Material 3 (thème sombre du bureau), lecture Media3 en arrière-plan.

* Package : `fr.yurust.app` — nom affiché « YuRust » ; minSdk 26, targetSdk 36.
* Version : **un seul endroit**, `version.properties` (`versionCode`, `versionName`).

## Compiler

Prérequis (poste de développement) : SDK Android (`platforms;android-36`,
`build-tools;36.0.0`, NDK `28.2.13676358`), JDK 17 (détecté par la toolchain Gradle ; le
`JAVA_HOME` peut être un simple JRE), Rust avec les cibles
`aarch64-linux-android armv7-linux-androideabi x86_64-linux-android` et `cargo-ndk`.

```sh
cd native/android
gradlew assembleRelease          # APK : app/build/outputs/apk/release/app-release.apk
gradlew testReleaseUnitTest      # tests unitaires Kotlin (logique pure)
gradlew assembleDebug -Pytm.abis=arm64-v8a   # plus rapide : une seule ABI
```

`preBuild` dépend de deux tâches Gradle (groupe `rust`) :

1. `cargoNdkBuild` : `cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o app/build/rustJniLibs
   build -p ytm-mobile --release` depuis `native/` (ABI : propriété `ytm.abis` de
   `gradle.properties`), puis suppression du `libboa_engine-*.so` inutile.
2. `uniffiBindgen` : `cargo run -p uniffi-bindgen -- generate --library
   target/<abi>/release/libytm_mobile.so --language kotlin` vers
   `app/build/generated/uniffi/kotlin` (package `uniffi.ytm_mobile`, ajouté aux sources).

Rien de généré n'est versionné (tout est sous `build/`). JNA (`net.java.dev.jna:jna@aar`)
charge `libytm_mobile.so` ; les `.so` sont extraites à l'installation
(`useLegacyPackaging = true`) et AGP en retire les symboles. R8 est désactivé (JNA et les
bindings passent par la réflexion).

### Signature release

`app/build.gradle.kts` lit `%USERPROFILE%\.android-keys\ytmusic-release.properties`
(`storeFile`, `storePassword`, `keyAlias`, `keyPassword`) hors du dépôt. Sans ce fichier,
`assembleRelease` produit un APK non signé. Aucune clé ni mot de passe dans le dépôt
(`.gitignore` exclut `*.jks`, `*.keystore`).

## Structure (`app/src/main/java/fr/ytmusicnative/app/`)

| Chemin | Rôle | Tâche |
|---|---|---|
| `YtmApp.kt` | `Application` : crée `AppGraph`, appelle `OfflineModule.install` et `LastfmModule.install` | base |
| `AppGraph.kt` | objets partagés : `core` (YtmCore), `session`, `player`, `playbackEvents`, `localMediaResolver`, `tracks`… ; `LocalAppGraph` pour Compose | base |
| `MainActivity.kt` | Compose, demande `POST_NOTIFICATIONS` au démarrage, connecte le lecteur (`onStart` / `onStop`) | base |
| `auth/` | `LoginParsing` (cookies, `ytcfg` : pur), `AuthSession`, `SessionStore` (AES-GCM, clé Android Keystore) | base |
| `player/` | `PlaybackService` (MediaSessionService), `PlaybackCoordinator` (radio auto, saut sur erreur, historique), `PlayerController`, `YtmDataSource`, `QueueRules`, `ListenTracker`, `StreamUrlCache`, `TrackMedia`, `LocalMediaResolver`, `PlaybackEvent` | base |
| `ui/nav/` | `Routes`, `AppNavigator`, `AppScaffold` (barre du bas, mini-lecteur, `NavHost`) | base |
| `ui/home/`, `ui/search/`, `ui/player/`, `ui/more/`, `ui/login/`, `ui/components/`, `ui/theme/` | Accueil, Recherche (tout / titres), Lecture en cours, Plus (compte), Connexion, composants communs | base |
| `ui/library/` (`PlaylistScreen`, `AlbumScreen`, `ArtistScreen`, `LibraryScreen`), `ui/queue/QueueScreen`, `ui/lyrics/LyricsScreen`, `ui/common/TrackMenu` | **squelettes** | bibliothèque |
| `offline/OfflineModule`, `ui/downloads/DownloadsScreen`, `lastfm/LastfmModule`, `ui/lastfm/LastfmScreen`, `ui/history/HistoryScreen`, `ui/settings/SettingsScreen` | **squelettes** | hors ligne & intégrations |

Tests : `app/src/test/java/fr/ytmusicnative/app/{player,auth}/` (les dossiers `offline/`,
`lastfm/`, `library/` sont réservés aux autres tâches).

## Routes (`ui/nav/Routes.kt`, déclarées dans `AppScaffold.AppNavHost`)

| Route | Composable | Ouverture |
|---|---|---|
| `home`, `search`, `library`, `downloads`, `more` | `HomeScreen(nav)`, `SearchScreen(nav)`, `LibraryScreen(nav)`, `DownloadsScreen(nav)`, `MoreScreen(nav)` | barre du bas, `nav.openTab(route)` |
| `now_playing` | `NowPlayingScreen(nav)` | mini-lecteur, `nav.openNowPlaying()` |
| `queue` | `QueueScreen(nav)` | `nav.openQueue()` |
| `lyrics` | `LyricsScreen(nav)` | `nav.openLyrics()` |
| `playlist/{id}` | `PlaylistScreen(playlistId, nav)` | `nav.openPlaylist(id)` (id sans `VL`) |
| `album/{id}` | `AlbumScreen(browseId, nav)` | `nav.openAlbum(browseId)` |
| `artist/{id}` | `ArtistScreen(browseId, nav)` | `nav.openArtist(browseId)` |
| `login` | `LoginScreen(nav)` | `nav.openLogin()` |
| `history`, `settings`, `lastfm` | `HistoryScreen(nav)`, `SettingsScreen(nav)`, `LastfmScreen(nav)` | onglet Plus |

`now_playing`, `login` et `lyrics` sont plein écran (`Routes.fullScreen` : ni barre du bas ni
mini-lecteur ; l'écran gère lui-même `statusBarsPadding()` / `navigationBarsPadding()`). Les
autres écrans reçoivent des marges déjà consommées. Les écrans ne touchent jamais au
`NavController` : ils utilisent `AppNavigator`.

`TrackMenu(track, expanded, onDismiss, nav)` est appelé par `TrackRow`, les cartes de titres
de l'accueil et « Lecture en cours » : la tâche bibliothèque le remplit (par ex. un
`DropdownMenu`) et peut ajouter des paramètres avec valeur par défaut.

## Cœur Rust partagé

`val graph = LocalAppGraph.current` (Compose) ou `(application as YtmApp).graph`.

* `graph.core.value` : `YtmCore` (API dans `native/mobile/README.md`), **bloquant** : appeler
  dans `withContext(Dispatchers.IO)`. Il est remplacé à la connexion / déconnexion : relire
  `core.value` à chaque appel, ou collecter `graph.core` pour recharger un écran (voir
  `HomeViewModel`).
* `graph.session` : `StateFlow<AuthSession?>` (null : non connecté). `graph.login(session)`,
  `graph.logout()`.
* Erreurs : `Throwable.userMessage()` (`util/Errors.kt`) donne le message lisible de
  `YtmException`.

## Lecture : `PlayerController` (`graph.player`)

Un `MediaController` relié à `PlaybackService` ; appels sur le thread principal, mis en
attente tant que la connexion n'est pas établie.

```kotlin
val state: StateFlow<PlayerState>        // queue, currentIndex, current, isPlaying, isBuffering, hasNext, error
val progress: StateFlow<PlaybackProgress> // positionMs, durationMs, bufferedMs (~4×/s pendant la lecture)
val messages: SharedFlow<String>          // erreurs ponctuelles (affichées en snackbar par AppScaffold)

fun playList(tracks: List<Track>, startIndex: Int = 0, startPositionMs: Long = 0)
fun playTrack(track: Track)
fun playNext(track: Track) / playNext(tracks: List<Track>)   // juste après le courant
fun enqueue(track: Track) / enqueue(tracks: List<Track>)     // à la fin
fun startRadio(seed: Track)                                  // file = titre + sa radio
fun skipTo(index: Int)
fun removeAt(index: Int)
fun move(from: Int, to: Int)
fun clearUpcoming()
fun togglePlayPause(); fun play(); fun pause()
fun next()
fun previous()          // règle des 3 s (QueueRules.previousAction), appliquée dans le service
fun seekTo(positionMs: Long)
```

Comportements (service, donc aussi écran éteint) :

* **Arrière-plan** : `MediaSessionService` au premier plan (`foregroundServiceType=
  "mediaPlayback"`, permission `FOREGROUND_SERVICE_MEDIA_PLAYBACK`), notification média
  avec pochette (`MediaMetadata.artworkUri`), contrôles écran verrouillé, `setWakeMode
  (C.WAKE_MODE_NETWORK)`, focus audio, pause au débranchement du casque, boutons casque /
  Bluetooth (`MediaButtonReceiver`). Appli balayée : la lecture continue si elle jouait.
* **Règle des 3 s** : « précédent » au-delà de 3 s ou sur le premier titre → début du titre,
  sinon titre précédent (`QueueRulesPlayer`, pour toutes les sources de commande).
* **Radio automatique** : quand le dernier titre de la file commence, `YtmCore.radio` de ce
  titre est ajoutée (titres déjà présents exclus) ; si la file était finie, la lecture reprend.
* **Titre illisible** : passage au suivant (3 fois de suite au plus).
* **Historique YouTube** (compte connecté, `graph.reportListensToYoutube`) : après 10 s
  réellement écoutées, `reportListenStart` puis `reportWatchtime` (10 s, puis toutes les
  30 s, et final à la fin du titre).

### Flux et source locale

Les éléments de la file ont l'adresse `ytm://video/<videoId>` (`MediaUris`). À l'ouverture,
`YtmDataSourceFactory` :

1. `ResolvingDataSource` demande à **`graph.localMediaResolver`** (`LocalMediaResolver`,
   `player/LocalMediaResolver.kt`) une adresse locale (`file://`, `content://`) : si elle
   existe, le fichier est lu (`DefaultDataSource`) ;
2. sinon `YtmStreamDataSource` résout le flux (`YtmCore.streamInfo`, cache jusqu'à 60 s de
   l'expiration) et le lit par plages de 512 Kio ; HTTP 403/410 → nouvelle résolution ;
   `Range` ignoré → paramètre `&range=`.

## Points d'extension

* **Hors ligne** : implémenter `LocalMediaResolver` et l'installer dans
  `OfflineModule.install(graph)` : `graph.localMediaResolver = …`. Appelé sur un thread de
  chargement, doit rester rapide.
* **Last.fm, historique local** : collecter `graph.playbackEvents` (`PlaybackEvent` :
  `TrackStarted`, `Listened` à 10 s, `TrackEnded`, `PlayingChanged`) dans
  `graph.appScope`, depuis `LastfmModule.install(graph)` / `OfflineModule.install(graph)`.
  Émis par le service, même sans interface.
* **Paramètres** : `graph.reportListensToYoutube` (vrai par défaut).
* **Nouveaux écrans** : remplir les squelettes ; leurs routes et leur place dans la
  navigation existent déjà.

## Connexion Google

`LoginScreen` ouvre la page de connexion Google (`service=youtube`, retour vers
music.youtube.com) dans un WebView qui se présente comme Firefox Android et retire
`X-Requested-With` quand le WebView le permet (Google refuse les WebView détectés). Une fois
sur music.youtube.com avec `SAPISID` / `__Secure-3PAPISID`, il lit `VISITOR_DATA` /
`DATASYNC_ID` (`ytcfg`, 10 essais) puis les cookies de music.youtube.com et
www.youtube.com (donnés au cœur) et de google.com (gardés, jamais envoyés à YouTube). La
session est chiffrée (AES-256-GCM, clé Android Keystore non exportable) dans
`files/session.enc`, exclue des sauvegardes. Déconnexion (onglet Plus) : fichier, clé,
cookies et stockage du WebView effacés. Sans compte, l'accueil et la recherche fonctionnent
en mode anonyme. Aucun cookie n'est journalisé.
