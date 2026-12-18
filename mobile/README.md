# ytm-mobile : bibliothèque native Android (uniffi)

Expose le cœur partagé `ytm-core` (API YouTube Music InnerTube, déchiffrement des flux,
paroles, historique) à Kotlin via [uniffi](https://mozilla.github.io/uniffi-rs/) 0.33
(macros procédurales, sans fichier UDL).

* `libytm_mobile.so` : bibliothèque chargée par les bindings Kotlin (via JNA).
* `uniffi/ytm_mobile/ytm_mobile.kt` : bindings générés (package Kotlin `uniffi.ytm_mobile`).

Toutes les méthodes de `YtmCore` sont **bloquantes** : les appeler depuis un thread d'E/S
(`withContext(Dispatchers.IO) { … }`). L'objet est partageable entre threads ; en créer
un nouveau après connexion ou déconnexion.

## Prérequis (déjà installés sur le poste de développement)

* Cibles Rust : `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`
* `cargo install cargo-ndk`
* NDK : `%LOCALAPPDATA%\Android\Sdk\ndk\28.2.13676358`, exporté dans `ANDROID_NDK_HOME`

```sh
# Git Bash
export ANDROID_NDK_HOME="$LOCALAPPDATA/Android/Sdk/ndk/28.2.13676358"
# PowerShell
$env:ANDROID_NDK_HOME = "$env:LOCALAPPDATA\Android\Sdk\ndk\28.2.13676358"
```

## Compiler la bibliothèque

Depuis `native/` (racine du workspace cargo), `<jniLibs>` étant le dossier `jniLibs` du
module Android (ex. `android/app/src/main/jniLibs`) :

```sh
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o <jniLibs> build -p ytm-mobile --release
```

cargo-ndk copie `libytm_mobile.so` dans `<jniLibs>/arm64-v8a/`, `armeabi-v7a/` et
`x86_64/`. Elle est autonome (dépendances : `libc`, `libm`, `libdl` du système).
cargo-ndk y copie aussi un `libboa_engine-<hash>.so` (boa_engine se déclare également
`cdylib`) : il n'est pas utilisé, le supprimer :

```sh
find <jniLibs> -name 'libboa_engine-*.so' -delete
```

Une seule ABI pour aller vite : `cargo ndk -t arm64-v8a build -p ytm-mobile --release`
(sortie : `target/aarch64-linux-android/release/libytm_mobile.so`).

## Générer les bindings Kotlin

Le générateur est un binaire du workspace (`mobile/uniffi-bindgen`, même version
d'uniffi que la bibliothèque). Il lit les métadonnées dans la `.so` compilée :

```sh
cargo run -p uniffi-bindgen -- generate \
    --library target/aarch64-linux-android/release/libytm_mobile.so \
    --language kotlin --out-dir <kotlin-src>
```

Les métadonnées uniffi sont des symboles de la bibliothèque : le profil release du
workspace ne la strippe donc pas (`[profile.release.package.ytm-mobile] strip = false`) ;
le packaging Android (AGP) retire ensuite les symboles de débogage de l'APK.

`<kotlin-src>` : ex. `android/app/src/main/java` ; le fichier produit est
`<kotlin-src>/uniffi/ytm_mobile/ytm_mobile.kt`. (`--library` est facultatif depuis
uniffi 0.30 : le type de source est détecté.)

Côté Gradle, les bindings demandent JNA :
`implementation("net.java.dev.jna:jna:5.17.0@aar")`.

## Tests (hôte)

```sh
cargo test -p ytm-mobile                                  # analyse sur fixtures, erreurs
cargo test -p ytm-mobile network -- --ignored --nocapture # réseau : recherche + flux
```

## Choix techniques

* **TLS** : sur Android, reqwest/rustls n'utilise pas `rustls-platform-verifier` (qui
  exige une initialisation JNI) mais les racines Mozilla embarquées (`webpki-roots`),
  ALPN `h2` + `http/1.1` (voir `ytm-core`, `api::http_client_builder`).
* **Moteur JavaScript** (déchiffrement `s` / `n` du flux) : sur un thread dédié du
  processus (pile de 64 Mo), jamais en sous-processus (`jsengine::Mode::InProcess`).
* **Données** : tout ce que le cœur écrit va dans le `dataDir` passé au constructeur
  (`player/` : player YouTube préparé ; `genius_links.json` : liens Genius manuels).
  Les cookies ne sont jamais écrits ni journalisés par la bibliothèque : leur stockage
  (chiffré) revient à l'application.
* **Types** : miroir de `ytm_core::model` ; identifiants en `String`, entiers signés
  (`Int` / `Long` en Kotlin). Les variantes de `ShelfItem` portent le suffixe `Item`
  (`TrackItem`, `AlbumItem`, `PlaylistItem`, `ArtistItem`).
* **Erreurs** : `YtmException` (sous-classes `LoginRequired`, `Network`, `NotFound`,
  `InvalidInput`, `Api`), message lisible dans `reason` ; les messages réseau ne
  contiennent pas d'URL.

## API Kotlin

```kotlin
// Fonctions libres
fun normalizeGeniusUrl(url: String): String                    // throws YtmException
fun geniusManualSource(): String
fun lyricsCurrentIndex(lyrics: Lyrics, positionMs: Long): Int?
fun bestThumbnail(thumbnails: List<Thumbnail>, minWidth: Int): Thumbnail?
fun coreVersion(): String

class YtmCore(dataDir: String, cookies: List<Cookie>?, visitorData: String?, datasyncId: String?) {
    fun loggedIn(): Boolean
    // navigation
    fun home(): List<Shelf>
    fun search(query: String): SearchResults
    fun searchSongs(query: String): SearchResults
    fun searchFiltered(query: String, filter: SearchFilter): SearchResults
    fun playlist(playlistId: String): Playlist
    fun playlistContinuation(token: String): Playlist
    fun album(browseId: String): Album
    fun artist(browseId: String): ArtistPage
    fun radio(videoId: String): List<Track>
    fun trackMetadata(videoId: String): Track?
    // lecture
    fun streamInfo(videoId: String): StreamInfo
    // paroles
    fun lyrics(track: Track): Lyrics?
    fun setGeniusLink(videoId: String, url: String): Lyrics
    fun forgetGeniusLink(videoId: String)
    // compte
    fun accountInfo(): AccountInfo
    fun accountHistory(): List<HistorySection>
    fun reportListenStart(videoId: String, lengthSecs: Double?): ListenReport
    fun reportWatchtime(report: ListenReport, fromSecs: Double, toSecs: Double, isFinal: Boolean)
    // bibliothèque
    fun libraryPlaylists(): List<PlaylistSummary>
    fun likedSongs(): Playlist
    fun rate(videoId: String, status: LikeStatus)
    fun playlistsForAdd(videoId: String): List<PlaylistSummary>
    fun addToPlaylist(playlistId: String, videoId: String): AddOutcome
    fun createPlaylist(title: String, privacy: Privacy, videoIds: List<String>): String
    fun notInterested(token: String)
    fun feedback(tokens: List<String>)
}
```

Toutes les méthodes sauf `loggedIn` et `forgetGeniusLink` peuvent lever `YtmException`.

Signalement d'écoute (historique YouTube, compte connecté) : `reportListenStart` au
démarrage du titre, puis `reportWatchtime(report, dernierEt, position, false)` vers 30 s
et toutes les ~30 s d'écoute, et `reportWatchtime(…, true)` à la fin ou à l'arrêt.
