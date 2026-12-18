package fr.ytmusicnative.app.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.player.TrackMedia
import fr.ytmusicnative.app.ui.common.TrackMenu
import fr.ytmusicnative.app.ui.components.EmptyBox
import fr.ytmusicnative.app.ui.components.ErrorBox
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.components.LoadingBox
import fr.ytmusicnative.app.ui.components.MediaCard
import fr.ytmusicnative.app.ui.components.SectionTitle
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.util.userMessage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Shelf
import uniffi.ytm_mobile.ShelfItem
import uniffi.ytm_mobile.Track

/** Accueil : étagères de `YtmCore.home()`, rechargées à la connexion / déconnexion. */
class HomeViewModel(private val graph: AppGraph) : ViewModel() {
    private val _state = MutableStateFlow<LoadState<List<Shelf>>>(LoadState.Loading)
    val state: StateFlow<LoadState<List<Shelf>>> = _state.asStateFlow()
    private val _refreshing = MutableStateFlow(false)
    val refreshing: StateFlow<Boolean> = _refreshing.asStateFlow()
    private var job: Job? = null

    init {
        viewModelScope.launch {
            graph.core.collect { load(showSpinner = true) }
        }
    }

    fun refresh() = load(showSpinner = false)

    private fun load(showSpinner: Boolean) {
        job?.cancel()
        job = viewModelScope.launch {
            if (showSpinner || _state.value !is LoadState.Ready) _state.value = LoadState.Loading
            _refreshing.value = !showSpinner
            val core = graph.core.value
            _state.value = try {
                LoadState.Ready(withContext(Dispatchers.IO) { core.home() })
            } catch (e: Exception) {
                LoadState.Error("Accueil indisponible : ${e.userMessage()}")
            }
            _refreshing.value = false
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: HomeViewModel = viewModel { HomeViewModel(graph) }
    val state by vm.state.collectAsStateWithLifecycle()
    val refreshing by vm.refreshing.collectAsStateWithLifecycle()

    Box(Modifier.fillMaxSize().statusBarsPadding()) {
        when (val s = state) {
            LoadState.Idle, LoadState.Loading -> LoadingBox()
            is LoadState.Error -> ErrorBox(s.message, onRetry = vm::refresh)
            is LoadState.Ready -> PullToRefreshBox(isRefreshing = refreshing, onRefresh = vm::refresh) {
                if (s.value.isEmpty()) {
                    EmptyBox("Rien à afficher pour l'instant.")
                } else {
                    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
                        item {
                            Text(
                                "Accueil",
                                style = MaterialTheme.typography.headlineMedium,
                                fontWeight = FontWeight.Bold,
                                modifier = Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp),
                            )
                        }
                        items(s.value) { shelf -> ShelfRow(shelf, nav) }
                    }
                }
            }
        }
    }
}

@Composable
private fun ShelfRow(shelf: Shelf, nav: AppNavigator) {
    val player = LocalAppGraph.current.player
    val tracks = remember(shelf) { shelf.items.filterIsInstance<ShelfItem.TrackItem>().map { it.track } }
    SectionTitle(shelf.title, Modifier.padding(top = 8.dp))
    LazyRow(
        contentPadding = PaddingValues(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        itemsIndexed(shelf.items) { _, item ->
            when (item) {
                is ShelfItem.TrackItem -> TrackCard(item.track, nav) {
                    // Les titres de l'étagère deviennent la file, à partir de celui-ci.
                    player.playList(tracks, tracks.indexOfFirst { it.videoId == item.track.videoId }.coerceAtLeast(0))
                }
                is ShelfItem.AlbumItem -> MediaCard(
                    title = item.album.title,
                    subtitle = listOfNotNull(item.album.artists.joinToString(", ") { it.name }.ifBlank { null }, item.album.year)
                        .joinToString(" • "),
                    thumbnails = item.album.thumbnails,
                    onClick = { nav.openAlbum(item.album.id) },
                )
                is ShelfItem.PlaylistItem -> MediaCard(
                    title = item.playlist.title,
                    subtitle = item.playlist.author ?: item.playlist.trackCount,
                    thumbnails = item.playlist.thumbnails,
                    onClick = { nav.openPlaylist(item.playlist.id) },
                )
                is ShelfItem.ArtistItem -> MediaCard(
                    title = item.artist.name,
                    subtitle = item.artist.subscribers,
                    thumbnails = item.artist.thumbnails,
                    onClick = { nav.openArtist(item.artist.id) },
                    circle = true,
                )
            }
        }
    }
}

@Composable
private fun TrackCard(track: Track, nav: AppNavigator, onPlay: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        MediaCard(
            title = track.title,
            subtitle = TrackMedia.artistLine(track),
            thumbnails = track.thumbnails,
            onClick = onPlay,
            onLongClick = { menu = true },
        )
        Row(Modifier.align(Alignment.TopEnd)) {
            TrackMenu(track = track, expanded = menu, onDismiss = { menu = false }, nav = nav)
        }
    }
}
