package fr.ytmusicnative.app.ui.library

import fr.ytmusicnative.app.ui.theme.AmbientPage
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.RemoveCircleOutline
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.common.TrackListRow
import fr.ytmusicnative.app.ui.common.TrackMenuEntry
import fr.ytmusicnative.app.ui.common.toast
import fr.ytmusicnative.app.ui.components.EmptyBox
import fr.ytmusicnative.app.ui.components.ErrorBox
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.components.LoadingBox
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.util.userMessage
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Playlist
import uniffi.ytm_mobile.Track

/** Playlist chargée : en-tête de la première page et titres accumulés. */
data class PlaylistPage(
    val header: Playlist,
    val tracks: List<Track>,
    /** Identifiants de retrait, alignés sur [tracks] (`null` : non retirable). */
    val removeIds: List<String?>,
    val continuation: String?,
    val loadingMore: Boolean = false,
    val moreError: String? = null,
)

/** État de la fenêtre « Modifier la playlist ». */
data class EditState(val open: Boolean = false, val busy: Boolean = false, val error: String? = null)

/** Playlist : première page (`YtmCore.playlist`), puis suite (`playlistContinuation`). */
class PlaylistViewModel(private val graph: AppGraph, private val playlistId: String) : ViewModel() {
    private val _state = MutableStateFlow<LoadState<PlaylistPage>>(LoadState.Loading)
    val state: StateFlow<LoadState<PlaylistPage>> = _state.asStateFlow()
    private var job: Job? = null
    private val _edit = MutableStateFlow(EditState())
    val edit: StateFlow<EditState> = _edit.asStateFlow()

    fun openEditor() {
        _edit.value = EditState(open = true)
    }

    fun closeEditor() {
        if (!_edit.value.busy) _edit.value = EditState()
    }

    /** Envoie le nouveau nom et/ou la nouvelle photo, puis recharge la playlist. */
    fun saveEdit(name: String?, photo: ByteArray?, reset: Boolean) {
        val page = (_state.value as? LoadState.Ready)?.value ?: return
        if (_edit.value.busy) return
        _edit.value = EditState(open = true, busy = true)
        viewModelScope.launch {
            val core = graph.core.value
            try {
                withContext(Dispatchers.IO) {
                    if (name != null) core.renamePlaylist(page.header.id, name)
                    if (photo != null) core.setPlaylistCover(page.header.id, photo)
                    else if (reset) core.resetPlaylistCover(page.header.id)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                _edit.value = EditState(open = true, error = "Modification impossible : ${e.userMessage()}")
                return@launch
            }
            _edit.value = EditState()
            graph.toast("Playlist modifiée")
            load()
        }
    }

    init {
        viewModelScope.launch { graph.core.collect { load() } }
    }

    fun load() {
        job?.cancel()
        job = viewModelScope.launch {
            _state.value = LoadState.Loading
            val core = graph.core.value
            _state.value = try {
                val p = withContext(Dispatchers.IO) { core.playlist(playlistId) }
                LoadState.Ready(PlaylistPage(p, p.tracks, aligned(p), LibraryLogic.nextContinuation("", p.continuation, false)))
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                LoadState.Error("Playlist indisponible : ${e.userMessage()}")
            }
        }
    }

    /**
     * Retire le titre d'index `index` de la playlist (playlist de la personne). Retiré de
     * l'affichage dès que YouTube confirme.
     */
    fun remove(index: Int) {
        val page = (_state.value as? LoadState.Ready)?.value ?: return
        val track = page.tracks.getOrNull(index) ?: return
        val removeId = page.removeIds.getOrNull(index) ?: return
        viewModelScope.launch {
            val core = graph.core.value
            try {
                withContext(Dispatchers.IO) { core.removeFromPlaylist(page.header.id, track.videoId, removeId) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                graph.toast("Retrait impossible : ${e.userMessage()}")
                return@launch
            }
            val cur = (_state.value as? LoadState.Ready)?.value ?: return@launch
            val at = cur.removeIds.indexOf(removeId)
            if (at >= 0) {
                _state.value = LoadState.Ready(
                    cur.copy(
                        tracks = cur.tracks.filterIndexed { i, _ -> i != at },
                        removeIds = cur.removeIds.filterIndexed { i, _ -> i != at },
                    ),
                )
            }
            graph.toast("Retiré de la playlist : ${track.title}")
        }
    }

    /** Charge la page suivante si elle existe et qu'aucun chargement n'est en cours. */
    fun loadMore() {
        val page = (_state.value as? LoadState.Ready)?.value ?: return
        val token = page.continuation ?: return
        if (page.loadingMore) return
        _state.value = LoadState.Ready(page.copy(loadingMore = true, moreError = null))
        job = viewModelScope.launch {
            val core = graph.core.value
            val next = try {
                withContext(Dispatchers.IO) { core.playlistContinuation(token) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                val cur = (_state.value as? LoadState.Ready)?.value ?: return@launch
                _state.value = LoadState.Ready(cur.copy(loadingMore = false, moreError = "Suite indisponible : ${e.userMessage()}"))
                return@launch
            }
            val cur = (_state.value as? LoadState.Ready)?.value ?: return@launch
            _state.value = LoadState.Ready(
                cur.copy(
                    tracks = cur.tracks + next.tracks,
                    removeIds = cur.removeIds + aligned(next),
                    continuation = LibraryLogic.nextContinuation(token, next.continuation, next.tracks.isEmpty()),
                    loadingMore = false,
                ),
            )
        }
    }
}

/** `removeIds` d'une page, de la même longueur que ses titres. */
private fun aligned(p: Playlist): List<String?> = List(p.tracks.size) { p.removeIds.getOrNull(it) }

/** Route `playlist/{id}` ; `playlistId` sans préfixe `VL`. */
@Composable
fun PlaylistScreen(playlistId: String, nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: PlaylistViewModel = viewModel(key = "playlist:$playlistId") { PlaylistViewModel(graph, playlistId) }
    val state by vm.state.collectAsStateWithLifecycle()
    val edit by vm.edit.collectAsStateWithLifecycle()
    val playerState by graph.player.state.collectAsStateWithLifecycle()
    val title = (state as? LoadState.Ready)?.value?.header?.title

    Column(Modifier.fillMaxSize()) {
        PageTopBar(nav, title)
        Box(Modifier.weight(1f)) {
            when (val s = state) {
                LoadState.Idle, LoadState.Loading -> LoadingBox()
                is LoadState.Error -> ErrorBox(s.message, onRetry = vm::load)
                is LoadState.Ready -> {
                    AmbientPage(s.value.header.thumbnails.ifEmpty { s.value.tracks.firstOrNull()?.thumbnails.orEmpty() })
                    PlaylistContent(s.value, playerState.current?.videoId, nav, vm::loadMore, vm::remove, vm::openEditor, graph)
                    if (edit.open) {
                        EditPlaylistDialog(
                            title = s.value.header.title,
                            thumbnails = s.value.header.thumbnails,
                            busy = edit.busy,
                            error = edit.error,
                            onSave = vm::saveEdit,
                            onDismiss = vm::closeEditor,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PlaylistContent(
    page: PlaylistPage,
    currentId: String?,
    nav: AppNavigator,
    loadMore: () -> Unit,
    remove: (Int) -> Unit,
    openEditor: () -> Unit,
    graph: AppGraph,
) {
    val listState = rememberLazyListState()
    val tracks = page.tracks
    // Première ligne de titre = élément 1 (l'en-tête est l'élément 0).
    LaunchedEffect(listState, page.continuation, page.loadingMore, tracks.size) {
        snapshotFlow { listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }
            .distinctUntilChanged()
            .collect { last ->
                if (LibraryLogic.shouldLoadMore(last - 1, tracks.size, page.continuation != null, page.loadingMore || page.moreError != null)) {
                    loadMore()
                }
            }
    }
    val header = page.header
    LazyColumn(Modifier.fillMaxSize(), state = listState, contentPadding = PaddingValues(bottom = 16.dp)) {
        item(key = "header") {
            PageHeader(
                thumbnails = header.thumbnails,
                title = header.title,
                subtitle = header.author?.let { AnnotatedString(it) },
                info = LibraryLogic.tracksSummary(tracks.size, tracks.map { it.durationSecs }, more = page.continuation != null),
                canPlay = tracks.isNotEmpty(),
                onPlayAll = { graph.player.playList(tracks) },
                onShuffle = { graph.player.playList(tracks.shuffled()) },
            )
            if (header.editable) {
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    OutlinedButton(onClick = openEditor) {
                        Icon(Icons.Filled.Edit, null, Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Modifier le nom ou la photo")
                    }
                }
            }
            DownloadAllButton(tracks)
        }
        if (tracks.isEmpty()) {
            item { EmptyBox("Aucun titre.") }
        }
        itemsIndexed(tracks) { i, t ->
            TrackListRow(
                track = t,
                nav = nav,
                onClick = { graph.player.playList(tracks, i) },
                playing = t.videoId == currentId,
                menuExtra = if (page.removeIds.getOrNull(i) != null) {
                    { close ->
                        TrackMenuEntry("Retirer de la playlist", Icons.Filled.RemoveCircleOutline) {
                            close()
                            remove(i)
                        }
                    }
                } else {
                    null
                },
            )
        }
        if (page.loadingMore) {
            item(key = "more") {
                Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
            }
        }
        page.moreError?.let { err ->
            item(key = "moreError") {
                Column(Modifier.fillMaxWidth().padding(16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(err, color = MaterialTheme.colorScheme.error)
                    TextButton(onClick = loadMore) { Text("Réessayer") }
                }
            }
        }
    }
}
