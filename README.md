# YuRust

Client YouTube Music **natif**, écrit en Rust, pour Windows et Android. Sans publicité,
léger (une fraction de la mémoire d'un navigateur), avec ton compte Google.

## Télécharger

Dans les [Releases](../../releases) :

* **Windows** : `YuRust-Setup-x.y.z.exe`. Lance-le ; aucun droit administrateur n'est
  demandé. YuRust s'installe dans `%LOCALAPPDATA%\Programs\YuRust` et se met dans le menu
  Démarrer.
* **Android** : `yurust.apk`. Ouvre-le sur le téléphone en autorisant l'installation
  d'applications de source inconnue (Android 8 ou plus).

Ensuite, YuRust se met à jour tout seul : au lancement, une bannière annonce la nouvelle
version, et un clic la télécharge puis l'installe. La connexion est gardée.

## Fonctions

* Accueil, recherche, bibliothèque, titres aimés, playlists (création, renommage, photo),
  historique, téléchargements hors ligne (Android).
* Paroles synchronisées, couleurs de la pochette dans toute l'interface.
* Statistiques d'écoute : temps d'écoute, top artistes, titres et albums. Elles sont
  complétées par l'historique de ton compte Google.
* Windows : icône dans la zone de notification, touches multimédia, Discord Rich Presence.
* Last.fm (scrobbling), facultatif.

## Compiler

Windows (MSVC) :

```
cargo build --release
target\release\yurust.exe
```

Installateur (avec [Inno Setup 6](https://jrsoftware.org/isinfo.php)) :

```
ISCC.exe /DAppVersion=0.9.2 installer\yurust.iss
```

Android : voir [`android/README.md`](android/README.md). Architecture détaillée :
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## Données

Tout reste sur ton appareil : connexion (chiffrée avec DPAPI sur Windows), réglages,
statistiques. Sur Windows, elles sont dans `%LOCALAPPDATA%\YuRust`. L'app ne parle qu'aux
serveurs de YouTube Music et, si tu les actives, à Last.fm, Discord, Genius et LRCLIB
(paroles).

Projet indépendant, sans lien avec Google ni YouTube.
