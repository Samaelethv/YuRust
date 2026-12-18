package fr.ytmusicnative.app.ui.nav

import androidx.compose.ui.unit.dp
import androidx.compose.ui.graphics.Color
import androidx.compose.runtime.CompositionLocalProvider
import fr.ytmusicnative.app.ui.theme.AmbientBackground
import fr.ytmusicnative.app.ui.theme.LocalAmbient
import fr.ytmusicnative.app.ui.theme.AmbientState
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.LibraryMusic
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavDestination.Companion.hierarchy
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.offline.OfflineModule
import fr.ytmusicnative.app.ui.downloads.OfflineBanner
import fr.ytmusicnative.app.ui.components.MiniPlayer
import fr.ytmusicnative.app.ui.downloads.DownloadsScreen
import fr.ytmusicnative.app.ui.history.HistoryScreen
import fr.ytmusicnative.app.ui.home.HomeScreen
import fr.ytmusicnative.app.ui.library.AlbumScreen
import fr.ytmusicnative.app.ui.library.ArtistScreen
import fr.ytmusicnative.app.ui.library.LibraryScreen
import fr.ytmusicnative.app.ui.library.PlaylistScreen
import fr.ytmusicnative.app.ui.login.LoginScreen
import fr.ytmusicnative.app.ui.lyrics.LyricsScreen
import fr.ytmusicnative.app.ui.more.MoreScreen
import fr.ytmusicnative.app.ui.player.NowPlayingScreen
import fr.ytmusicnative.app.ui.queue.QueueScreen
import fr.ytmusicnative.app.ui.search.SearchScreen
import fr.ytmusicnative.app.ui.settings.SettingsScreen

private data class Tab(val route: String, val label: String, val icon: ImageVector)

private val tabs = listOf(
    Tab(Routes.HOME, "Accueil", Icons.Filled.Home),
    Tab(Routes.SEARCH, "Recherche", Icons.Filled.Search),
    Tab(Routes.LIBRARY, "Ma musique", Icons.Filled.LibraryMusic),
    Tab(Routes.MORE, "Plus", Icons.Filled.MoreHoriz),
)

/** Cadre de l'application : navigation, barre du bas, mini-lecteur, messages. */
@Composable
fun AppScaffold() {
    val navController = rememberNavController()
    val navigator = remember(navController) { NavControllerNavigator(navController) }
    val backStack by navController.currentBackStackEntryAsState()
    val route = backStack?.destination?.route
    val graph = LocalAppGraph.current
    val snackbar = remember { SnackbarHostState() }
    val playerState by graph.player.state.collectAsStateWithLifecycle()

    LaunchedEffect(Unit) {
        graph.player.messages.collect { snackbar.showSnackbar(it) }
    }
    LaunchedEffect(Unit) {
        if (OfflineModule.consumeStartOffline()) {
            navigator.openTab(Routes.LIBRARY)
            navigator.openDownloads()
        }
    }

    val fullScreen = route in Routes.fullScreen
    val ambient = remember { AmbientState() }
    CompositionLocalProvider(LocalAmbient provides ambient) {
    AmbientBackground(playerState.current?.thumbnails) {
    Scaffold(
        containerColor = Color.Transparent,
        // Fond transparent : sans couleur de contenu explicite, Compose retombe sur du noir.
        contentColor = MaterialTheme.colorScheme.onBackground,
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = { if (!fullScreen) fr.ytmusicnative.app.update.UpdateBanner() },
        contentWindowInsets = if (fullScreen) WindowInsets(0) else androidx.compose.material3.ScaffoldDefaults.contentWindowInsets,
        bottomBar = {
            if (!fullScreen) {
                Column {
                    OfflineBanner()
                    if (playerState.current != null) MiniPlayer(onOpen = navigator::openNowPlaying)
                    BottomBar(backStack, navigator)
                }
            }
        },
    ) { padding ->
        // Marges consommées : les écrans peuvent appeler statusBarsPadding() sans doublon.
        AppNavHost(navController, navigator, Modifier.padding(padding).consumeWindowInsets(padding))
    }
    }
    }
}

@Composable
private fun BottomBar(backStack: NavBackStackEntry?, navigator: AppNavigator) {
    // Transparente : le fond d'ambiance continue jusqu'en bas, sans bloc de couleur.
    NavigationBar(containerColor = Color.Transparent, contentColor = MaterialTheme.colorScheme.onSurface, tonalElevation = 0.dp) {
        for (tab in tabs) {
            val selected = backStack?.destination?.hierarchy?.any { it.route == tab.route } == true
            NavigationBarItem(
                selected = selected,
                onClick = { navigator.openTab(tab.route) },
                icon = { Icon(tab.icon, contentDescription = tab.label) },
                label = { Text(tab.label, maxLines = 1, style = MaterialTheme.typography.labelSmall) },
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = MaterialTheme.colorScheme.onPrimary,
                    indicatorColor = MaterialTheme.colorScheme.primary,
                ),
            )
        }
    }
}

/** Toutes les routes de l'application. */
@Composable
fun AppNavHost(navController: NavHostController, nav: AppNavigator, modifier: Modifier = Modifier) {
    val idArg = listOf(navArgument(Routes.ARG_ID) { type = NavType.StringType })
    NavHost(navController, startDestination = Routes.HOME, modifier = modifier) {
        composable(Routes.HOME) { HomeScreen(nav) }
        composable(Routes.SEARCH) { SearchScreen(nav) }
        composable(Routes.LIBRARY) { LibraryScreen(nav) }
        composable(Routes.DOWNLOADS) { DownloadsScreen(nav) }
        composable(Routes.STATS) { fr.ytmusicnative.app.ui.stats.StatsScreen(nav) }
        composable(Routes.MORE) { MoreScreen(nav) }

        composable(Routes.NOW_PLAYING) { NowPlayingScreen(nav) }
        composable(Routes.QUEUE) { QueueScreen(nav) }
        composable(Routes.LYRICS) { LyricsScreen(nav) }

        composable(Routes.PLAYLIST, arguments = idArg) { PlaylistScreen(it.idArg(), nav) }
        composable(Routes.ALBUM, arguments = idArg) { AlbumScreen(it.idArg(), nav) }
        composable(Routes.ARTIST, arguments = idArg) { ArtistScreen(it.idArg(), nav) }

        composable(Routes.LOGIN) { LoginScreen(nav) }
        composable(Routes.HISTORY) { HistoryScreen(nav) }
        composable(Routes.SETTINGS) { SettingsScreen(nav) }
    }
}

private fun NavBackStackEntry.idArg(): String = arguments?.getString(Routes.ARG_ID).orEmpty()
