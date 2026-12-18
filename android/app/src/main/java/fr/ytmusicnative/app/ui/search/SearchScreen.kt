package fr.ytmusicnative.app.ui.search

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.components.EmptyBox
import fr.ytmusicnative.app.ui.components.ErrorBox
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.components.LoadingBox
import fr.ytmusicnative.app.ui.components.MediaCard
import fr.ytmusicnative.app.ui.components.SectionTitle
import fr.ytmusicnative.app.ui.components.TrackRow
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.util.userMessage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.SearchResults
import uniffi.ytm_mobile.Track

/** Onglets de la recherche : tout (`YtmCore.search`) ou titres seuls (`searchSongs`). */
enum class SearchTab(val label: String) { ALL("Tout"), SONGS("Titres") }

class SearchViewModel(private val graph: AppGraph) : ViewModel() {
    private val _query = MutableStateFlow("")
    val query: StateFlow<String> = _query.asStateFlow()
    private val _tab = MutableStateFlow(SearchTab.ALL)
    val tab: StateFlow<SearchTab> = _tab.asStateFlow()
    private val _results = MutableStateFlow<Map<SearchTab, LoadState<SearchResults>>>(emptyMap())
    val results: StateFlow<Map<SearchTab, LoadState<SearchResults>>> = _results.asStateFlow()

    /** Requête dont les résultats sont affichés. */
    private var submitted = ""
    private val jobs = mutableMapOf<SearchTab, Job>()

    fun setQuery(q: String) {
        _query.value = q
    }

    fun setTab(t: SearchTab) {
        _tab.value = t
        if (submitted.isNotEmpty() && _results.value[t] == null) load(t)
    }

    fun submit() {
        val q = _query.value.trim()
        if (q.isEmpty()) return
        submitted = q
        jobs.values.forEach { it.cancel() }
        _results.value = emptyMap()
        load(_tab.value)
    }

    fun retry() = load(_tab.value)

    private fun load(t: SearchTab) {
        val q = submitted
        jobs[t]?.cancel()
        _results.value = _results.value + (t to LoadState.Loading)
        jobs[t] = viewModelScope.launch {
            val core = graph.core.value
            val r: LoadState<SearchResults> = try {
                LoadState.Ready(
                    withContext(Dispatchers.IO) {
                        when (t) {
                            SearchTab.ALL -> core.search(q)
                            SearchTab.SONGS -> core.searchSongs(q)
                        }
                    },
                )
            } catch (e: Exception) {
                LoadState.Error("Recherche impossible : ${e.userMessage()}")
            }
            if (q == submitted) _results.value = _results.value + (t to r)
        }
    }
}

@Composable
fun SearchScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: SearchViewModel = viewModel { SearchViewModel(graph) }
    val query by vm.query.collectAsStateWithLifecycle()
    val tab by vm.tab.collectAsStateWithLifecycle()
    val results by vm.results.collectAsStateWithLifecycle()
    val focus = LocalFocusManager.current

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        OutlinedTextField(
            value = query,
            onValueChange = vm::setQuery,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            placeholder = { Text("Titres, artistes, albums…") },
            leadingIcon = { Icon(Icons.Filled.Search, null) },
            trailingIcon = {
                if (query.isNotEmpty()) {
                    IconButton(onClick = { vm.setQuery("") }) { Icon(Icons.Filled.Clear, "Effacer") }
                }
            },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = {
                focus.clearFocus()
                vm.submit()
            }),
        )
        PrimaryTabRow(selectedTabIndex = tab.ordinal) {
            SearchTab.entries.forEach { t ->
                Tab(selected = t == tab, onClick = { vm.setTab(t) }, text = { Text(t.label) })
            }
        }
        when (val r = results[tab]) {
            null -> EmptyBox("Cherchez un titre, un artiste ou un album.")
            LoadState.Idle, LoadState.Loading -> LoadingBox()
            is LoadState.Error -> ErrorBox(r.message, onRetry = vm::retry)
            is LoadState.Ready -> when (tab) {
                SearchTab.ALL -> AllResults(r.value, nav)
                SearchTab.SONGS -> SongResults(r.value.tracks, nav)
            }
        }
    }
}

@Composable
private fun SongResults(tracks: List<Track>, nav: AppNavigator) {
    val player = LocalAppGraph.current.player
    val current by player.state.collectAsStateWithLifecycle()
    if (tracks.isEmpty()) {
        EmptyBox("Aucun titre trouvé.")
        return
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(vertical = 8.dp)) {
        itemsIndexed(tracks) { i, t ->
            TrackRow(t, nav, onClick = { player.playList(tracks, i) }, playing = current.current?.videoId == t.videoId)
        }
    }
}

@Composable
private fun AllResults(r: SearchResults, nav: AppNavigator) {
    val player = LocalAppGraph.current.player
    val current by player.state.collectAsStateWithLifecycle()
    if (r.tracks.isEmpty() && r.albums.isEmpty() && r.artists.isEmpty() && r.playlists.isEmpty()) {
        EmptyBox("Aucun résultat.")
        return
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(vertical = 8.dp)) {
        if (r.tracks.isNotEmpty()) {
            item { SectionTitle("Titres") }
            itemsIndexed(r.tracks) { _, t ->
                // Un titre trouvé se lit seul ; la radio automatique enchaîne ensuite.
                TrackRow(t, nav, onClick = { player.playTrack(t) }, playing = current.current?.videoId == t.videoId)
            }
        }
        if (r.artists.isNotEmpty()) {
            item { SectionTitle("Artistes") }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    items(r.artists) { a ->
                        MediaCard(a.name, a.subscribers, a.thumbnails, onClick = { nav.openArtist(a.id) }, circle = true)
                    }
                }
            }
        }
        if (r.albums.isNotEmpty()) {
            item { SectionTitle("Albums") }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    items(r.albums) { a ->
                        val sub = listOfNotNull(a.artists.joinToString(", ") { it.name }.ifBlank { null }, a.year).joinToString(" • ")
                        MediaCard(a.title, sub, a.thumbnails, onClick = { nav.openAlbum(a.id) })
                    }
                }
            }
        }
        if (r.playlists.isNotEmpty()) {
            item { SectionTitle("Playlists") }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    items(r.playlists) { p ->
                        MediaCard(p.title, p.author ?: p.trackCount, p.thumbnails, onClick = { nav.openPlaylist(p.id) })
                    }
                }
            }
        }
    }
}
