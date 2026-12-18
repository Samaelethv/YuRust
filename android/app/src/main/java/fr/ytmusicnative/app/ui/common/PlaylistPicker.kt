package fr.ytmusicnative.app.ui.common

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.util.userMessage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.AddOutcome
import uniffi.ytm_mobile.PlaylistSummary
import uniffi.ytm_mobile.Privacy
import uniffi.ytm_mobile.Track

/**
 * « Enregistrer dans une playlist » (menu d'un titre › Ajouter à une playlist) : playlists
 * modifiables du compte (`YtmCore.playlistsForAdd`), ajout d'un appui, ou nouvelle playlist
 * créée avec ce titre. Comme sur le bureau, une coche marque les playlists où le titre a été
 * ajouté (ou se trouvait déjà) depuis l'ouverture.
 */
@Composable
fun PlaylistPickerDialog(track: Track, onDismiss: () -> Unit) {
    val graph = LocalAppGraph.current
    var list by remember { mutableStateOf<LoadState<List<PlaylistSummary>>>(LoadState.Loading) }
    var attempt by remember { mutableIntStateOf(0) }
    val present = remember { mutableStateListOf<String>() }
    var busy by remember { mutableStateOf<String?>(null) }
    var formOpen by remember { mutableStateOf(false) }
    var newTitle by remember { mutableStateOf("") }
    var privacy by remember { mutableStateOf(Privacy.PRIVATE) }
    var creating by remember { mutableStateOf(false) }

    LaunchedEffect(track.videoId, attempt) {
        list = LoadState.Loading
        val core = graph.core.value
        list = try {
            LoadState.Ready(withContext(Dispatchers.IO) { core.playlistsForAdd(track.videoId) })
        } catch (e: Exception) {
            LoadState.Error("Playlists indisponibles : ${e.userMessage()}")
        }
    }

    // Les appels réseau vivent dans la portée de l'application : fermer la fenêtre ne les
    // interrompt pas, et le message arrive quand même.
    fun add(p: PlaylistSummary) {
        if (busy != null) return
        busy = p.id
        graph.appScope.launch {
            val core = graph.core.value
            try {
                val outcome = withContext(Dispatchers.IO) { core.addToPlaylist(p.id, track.videoId) }
                if (p.id !in present) present += p.id
                graph.toast(
                    when (outcome) {
                        AddOutcome.ADDED -> "Ajouté à « ${p.title} »"
                        AddOutcome.DUPLICATE -> "Déjà dans « ${p.title} »"
                    },
                )
            } catch (e: Exception) {
                graph.toast("Ajout impossible : ${e.userMessage()}")
            }
            busy = null
        }
    }

    fun create() {
        val title = newTitle.trim()
        if (title.isEmpty() || creating) return
        creating = true
        graph.appScope.launch {
            val core = graph.core.value
            try {
                withContext(Dispatchers.IO) { core.createPlaylist(title, privacy, listOf(track.videoId)) }
                graph.toast("Playlist « $title » créée avec ce titre")
                onDismiss()
            } catch (e: Exception) {
                graph.toast("Création impossible : ${e.userMessage()}")
            }
            creating = false
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Column {
                Text("Enregistrer dans une playlist")
                Text(
                    track.title,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        },
        text = {
            Column {
                Box(Modifier.fillMaxWidth().heightIn(min = 80.dp, max = 320.dp)) {
                    when (val s = list) {
                        LoadState.Idle, LoadState.Loading -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                        is LoadState.Error -> Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(s.message, color = MaterialTheme.colorScheme.error)
                            TextButton(onClick = { attempt++ }) { Text("Réessayer") }
                        }
                        is LoadState.Ready -> if (s.value.isEmpty()) {
                            Text(
                                "Aucune playlist pour l'instant.",
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.align(Alignment.Center),
                            )
                        } else {
                            LazyColumn {
                                items(s.value, key = { it.id }) { p ->
                                    PickerRow(p, checked = p.id in present, busy = busy == p.id, onClick = { add(p) })
                                }
                            }
                        }
                    }
                }
                HorizontalDivider(Modifier.padding(vertical = 8.dp))
                if (!formOpen) {
                    Row(
                        Modifier.fillMaxWidth().clickable { formOpen = true }.padding(vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Filled.Add, contentDescription = null)
                        Spacer(Modifier.width(12.dp))
                        Text("Nouvelle playlist")
                    }
                } else {
                    OutlinedTextField(
                        value = newTitle,
                        onValueChange = { newTitle = it.take(150) },
                        enabled = !creating,
                        singleLine = true,
                        label = { Text("Nom de la playlist") },
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                        keyboardActions = KeyboardActions(onDone = { create() }),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(top = 6.dp)) {
                        for ((value, label) in listOf(
                            Privacy.PRIVATE to "Privée",
                            Privacy.UNLISTED to "Non répertoriée",
                            Privacy.PUBLIC to "Publique",
                        )) {
                            FilterChip(selected = privacy == value, onClick = { privacy = value }, label = { Text(label) })
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(top = 6.dp)) {
                        Button(onClick = ::create, enabled = !creating && newTitle.isNotBlank()) { Text("Créer et ajouter") }
                        if (creating) {
                            Spacer(Modifier.width(12.dp))
                            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Fermer") } },
    )
}

@Composable
private fun PickerRow(p: PlaylistSummary, checked: Boolean, busy: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(enabled = !busy, onClick = onClick).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Artwork(p.thumbnails, 40.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(p.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
            p.trackCount?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        when {
            busy -> CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            checked -> Icon(Icons.Filled.Check, contentDescription = "Ajouté", tint = MaterialTheme.colorScheme.primary)
        }
    }
}
