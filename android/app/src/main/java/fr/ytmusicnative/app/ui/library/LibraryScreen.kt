package fr.ytmusicnative.app.ui.library

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.BarChart
import androidx.compose.material.icons.filled.History
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.components.ErrorBox
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.components.LoadingBox
import fr.ytmusicnative.app.ui.components.MediaCard
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.PlaylistSummary

/**
 * Onglet « Ma musique » : raccourcis (Titres aimés, Historique, Téléchargements) puis la
 * bibliothèque, c'est-à-dire les playlists du compte (`YtmCore.libraryPlaylists`).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibraryScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val session by graph.session.collectAsStateWithLifecycle()

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Text(
            "Ma musique",
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(start = 16.dp, top = 16.dp, bottom = 8.dp),
        )
        if (session == null) {
            // Les téléchargements et l'historique local restent accessibles sans compte.
            Shortcuts(nav, liked = false, modifier = Modifier.padding(horizontal = 12.dp))
            LoginInvite(nav)
            return@Column
        }
        val vm: CoreLoadViewModel<List<PlaylistSummary>> = viewModel(key = "library") {
            CoreLoadViewModel(graph, "Bibliothèque indisponible") { core ->
                // « Titres aimés » a son raccourci : on le retire de la grille.
                core.libraryPlaylists().filter { it.id != LibraryLogic.LIKED_ID }
            }
        }
        val state by vm.state.collectAsStateWithLifecycle()
        val refreshing by vm.refreshing.collectAsStateWithLifecycle()
        Box(Modifier.weight(1f)) {
            when (val s = state) {
                LoadState.Idle, LoadState.Loading -> LoadingBox()
                is LoadState.Error -> Column {
                    Shortcuts(nav, liked = true, modifier = Modifier.padding(horizontal = 12.dp))
                    ErrorBox(s.message, onRetry = { vm.reload(spinner = true) })
                }
                is LoadState.Ready -> PullToRefreshBox(isRefreshing = refreshing, onRefresh = { vm.reload() }) {
                    LazyVerticalGrid(
                        columns = GridCells.Adaptive(152.dp),
                        contentPadding = PaddingValues(12.dp),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier.fillMaxSize(),
                    ) {
                        item(span = { GridItemSpan(maxLineSpan) }) { Shortcuts(nav, liked = true) }
                        item(span = { GridItemSpan(maxLineSpan) }) {
                            Text(
                                "Bibliothèque",
                                style = MaterialTheme.typography.titleLarge,
                                fontWeight = FontWeight.Bold,
                                modifier = Modifier.padding(start = 4.dp, top = 12.dp, bottom = 4.dp),
                            )
                        }
                        items(s.value, key = { it.id }) { p ->
                            MediaCard(
                                title = p.title,
                                subtitle = listOfNotNull(p.author, p.trackCount).joinToString(" • ").ifBlank { null },
                                thumbnails = p.thumbnails,
                                onClick = { nav.openPlaylist(p.id) },
                            )
                        }
                        if (s.value.isEmpty()) {
                            item(span = { GridItemSpan(maxLineSpan) }) {
                                Text(
                                    "Aucune playlist dans votre bibliothèque.",
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(8.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Raccourcis de « Ma musique », en pastilles comme la barre latérale du PC. */
@Composable
private fun Shortcuts(nav: AppNavigator, liked: Boolean, modifier: Modifier = Modifier) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (liked) {
            ShortcutRow("Titres aimés", Icons.Filled.Favorite, MaterialTheme.colorScheme.primary) {
                nav.openPlaylist(LibraryLogic.LIKED_ID)
            }
        }
        ShortcutRow("Historique", Icons.Filled.History, MaterialTheme.colorScheme.onSurface, nav::openHistory)
        ShortcutRow("Statistiques", Icons.Filled.BarChart, MaterialTheme.colorScheme.onSurface, nav::openStats)
        ShortcutRow("Téléchargements", Icons.Filled.Download, MaterialTheme.colorScheme.onSurface, nav::openDownloads)
    }
}

@Composable
private fun ShortcutRow(label: String, icon: ImageVector, tint: Color, onClick: () -> Unit) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, null, tint = tint)
            Spacer(Modifier.width(16.dp))
            Text(label, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun LoginInvite(nav: AppNavigator) {
    Column(
        Modifier.fillMaxSize().padding(32.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            "Connectez-vous pour retrouver vos playlists et vos titres aimés.",
            textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(16.dp))
        Button(onClick = nav::openLogin) { Text("Se connecter") }
    }
}
