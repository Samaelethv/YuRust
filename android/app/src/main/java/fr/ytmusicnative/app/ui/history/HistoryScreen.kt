package fr.ytmusicnative.app.ui.history

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.DeleteSweep
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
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
import fr.ytmusicnative.app.offline.OfflineModule
import fr.ytmusicnative.app.ui.components.LoadState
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
import uniffi.ytm_mobile.HistorySection

/** Historique du compte (`YtmCore.accountHistory`), rechargé à la connexion / déconnexion. */
class AccountHistoryViewModel(private val graph: AppGraph) : ViewModel() {
    private val _state = MutableStateFlow<LoadState<List<HistorySection>>>(LoadState.Idle)
    val state: StateFlow<LoadState<List<HistorySection>>> = _state.asStateFlow()
    private var job: Job? = null

    init {
        viewModelScope.launch { graph.core.collect { load() } }
    }

    fun load() {
        job?.cancel()
        if (graph.session.value == null) {
            _state.value = LoadState.Idle
            return
        }
        val core = graph.core.value
        _state.value = LoadState.Loading
        job = viewModelScope.launch {
            _state.value = try {
                LoadState.Ready(withContext(Dispatchers.IO) { core.accountHistory() })
            } catch (e: Exception) {
                LoadState.Error("Historique du compte indisponible : ${e.userMessage()}")
            }
        }
    }
}

private enum class HistoryTab(val label: String) { ACCOUNT("Compte"), LOCAL("Sur cet appareil") }

/** Route `history` : historique du compte YouTube Music et historique local de l'application. */
@Composable
fun HistoryScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val session by graph.session.collectAsStateWithLifecycle()
    val vm: AccountHistoryViewModel = viewModel { AccountHistoryViewModel(graph) }
    val account by vm.state.collectAsStateWithLifecycle()
    val local by OfflineModule.history.entries.collectAsStateWithLifecycle()
    val playerState by graph.player.state.collectAsStateWithLifecycle()
    var tab by rememberSaveable { mutableStateOf(HistoryTab.ACCOUNT) }
    var confirmClear by remember { mutableStateOf(false) }
    val loggedIn = session != null
    val shownTab = if (loggedIn) tab else HistoryTab.LOCAL
    val currentId = playerState.current?.videoId
    val localTracks = remember(local) { local.map { it.track.toTrack() } }

    LaunchedEffect(loggedIn) { if (!loggedIn) tab = HistoryTab.LOCAL }

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = nav::back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Retour") }
            Text("Historique", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold, modifier = Modifier.weight(1f))
            if (shownTab == HistoryTab.ACCOUNT) {
                IconButton(onClick = vm::load) { Icon(Icons.Filled.Refresh, "Actualiser") }
            } else if (local.isNotEmpty()) {
                IconButton(onClick = { confirmClear = true }) { Icon(Icons.Filled.DeleteSweep, "Effacer l'historique local") }
            }
        }
        if (loggedIn) {
            PrimaryTabRow(selectedTabIndex = shownTab.ordinal, containerColor = androidx.compose.ui.graphics.Color.Transparent, contentColor = MaterialTheme.colorScheme.onSurface) {
                for (t in HistoryTab.entries) {
                    Tab(selected = t == shownTab, onClick = { tab = t }, text = { Text(t.label) })
                }
            }
        }
        when (shownTab) {
            HistoryTab.ACCOUNT -> when (val s = account) {
                LoadState.Idle, LoadState.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                is LoadState.Error -> Column(Modifier.fillMaxWidth().padding(16.dp)) {
                    Text(s.message, color = MaterialTheme.colorScheme.error)
                    Row {
                        TextButton(onClick = vm::load) { Text("Réessayer") }
                        TextButton(onClick = { tab = HistoryTab.LOCAL }) { Text("Voir l'historique local") }
                    }
                }
                is LoadState.Ready -> LazyColumn(Modifier.fillMaxSize()) {
                    if (s.value.all { it.tracks.isEmpty() }) {
                        item { Message("Aucune écoute dans l'historique du compte.") }
                    }
                    for ((si, section) in s.value.withIndex()) {
                        if (section.tracks.isEmpty()) continue
                        item(key = "s$si") { SectionTitle(section.title) }
                        items(section.tracks.size, key = { "s$si:$it" }) { i ->
                            val t = section.tracks[i]
                            TrackRow(t, nav, onClick = { graph.player.playList(section.tracks, i) }, playing = t.videoId == currentId)
                        }
                    }
                }
            }
            HistoryTab.LOCAL -> LazyColumn(Modifier.fillMaxSize()) {
                if (!loggedIn) {
                    item { Message("Non connecté : seul l'historique de cette application est affiché.") }
                }
                if (localTracks.isEmpty()) {
                    item { Message("Aucun titre dans l'historique local (un titre y entre après 10 s d'écoute).") }
                }
                items(localTracks.size, key = { "l$it" }) { i ->
                    val t = localTracks[i]
                    TrackRow(t, nav, onClick = { graph.player.playList(localTracks, i) }, playing = t.videoId == currentId)
                }
            }
        }
    }

    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text("Effacer l'historique local ?") },
            text = { Text("L'historique du compte YouTube Music n'est pas modifié.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmClear = false
                    OfflineModule.history.clear()
                }) { Text("Effacer") }
            },
            dismissButton = { TextButton(onClick = { confirmClear = false }) { Text("Annuler") } },
        )
    }
}

@Composable
private fun Message(text: String) {
    Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(16.dp))
}
