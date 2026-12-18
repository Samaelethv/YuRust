package fr.ytmusicnative.app.ui.nav

import androidx.navigation.NavController
import androidx.navigation.NavGraph.Companion.findStartDestination

/**
 * Navigation vue par les écrans (passée à chaque écran ; aucun écran ne manipule le
 * `NavController` directement).
 */
interface AppNavigator {
    fun back()
    fun openTab(route: String)
    fun openPlaylist(playlistId: String)
    fun openAlbum(browseId: String)
    fun openArtist(browseId: String)
    fun openNowPlaying()
    fun openQueue()
    fun openLyrics()
    fun openLogin()
    fun openHistory()
    fun openDownloads()
    fun openStats()
    fun openSettings()
}

class NavControllerNavigator(private val nav: NavController) : AppNavigator {
    override fun back() {
        nav.popBackStack()
    }

    override fun openTab(route: String) {
        nav.navigate(route) {
            popUpTo(nav.graph.findStartDestination().id) { saveState = true }
            launchSingleTop = true
            restoreState = true
        }
    }

    override fun openPlaylist(playlistId: String) = go(Routes.playlist(playlistId))
    override fun openAlbum(browseId: String) = go(Routes.album(browseId))
    override fun openArtist(browseId: String) = go(Routes.artist(browseId))
    override fun openNowPlaying() = go(Routes.NOW_PLAYING)
    override fun openQueue() = go(Routes.QUEUE)
    override fun openLyrics() = go(Routes.LYRICS)
    override fun openLogin() = go(Routes.LOGIN)
    override fun openHistory() = go(Routes.HISTORY)
    override fun openDownloads() = go(Routes.DOWNLOADS)
    override fun openStats() = go(Routes.STATS)
    override fun openSettings() = go(Routes.SETTINGS)

    private fun go(route: String) {
        nav.navigate(route) { launchSingleTop = true }
    }
}
