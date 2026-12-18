package fr.ytmusicnative.app.ui.nav

import android.net.Uri

/**
 * Routes de navigation (Navigation Compose, routes texte). Les écrans des autres tâches ont
 * déjà leur route ici et dans [AppNavHost] : ils n'ont qu'à remplir leur composable.
 */
object Routes {
    // Onglets de la barre du bas (LIBRARY = « Ma musique »)
    const val HOME = "home"
    const val SEARCH = "search"
    const val LIBRARY = "library"
    const val MORE = "more"

    // Pages de « Ma musique »
    const val DOWNLOADS = "downloads"
    const val STATS = "stats"

    // Lecture
    const val NOW_PLAYING = "now_playing"
    const val QUEUE = "queue"
    const val LYRICS = "lyrics"

    // Pages de contenu (argument : identifiant)
    const val ARG_ID = "id"
    const val PLAYLIST = "playlist/{$ARG_ID}"
    const val ALBUM = "album/{$ARG_ID}"
    const val ARTIST = "artist/{$ARG_ID}"

    // Compte, intégrations
    const val LOGIN = "login"
    const val HISTORY = "history"
    const val SETTINGS = "settings"

    fun playlist(id: String) = "playlist/${Uri.encode(id)}"
    fun album(browseId: String) = "album/${Uri.encode(browseId)}"
    fun artist(browseId: String) = "artist/${Uri.encode(browseId)}"

    /** Écrans plein écran : ni barre du bas ni mini-lecteur. */
    val fullScreen = setOf(NOW_PLAYING, LOGIN, LYRICS)
}
