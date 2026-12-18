package fr.ytmusicnative.app.ui.downloads

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.offline.ActiveDownload
import fr.ytmusicnative.app.offline.DownloadedTrack
import fr.ytmusicnative.app.offline.JobState
import fr.ytmusicnative.app.offline.OfflineModule
import fr.ytmusicnative.app.offline.TrackFilter
import fr.ytmusicnative.app.offline.formatBytes
import fr.ytmusicnative.app.player.TrackMedia
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.components.formatDuration
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.ui.theme.YtColors

/**
 * Onglet `downloads` : téléchargements en cours (progression, annuler, réessayer) et titres
 * téléchargés (filtre, Tout lire, Aléatoire, supprimer, taille totale). Lisible sans réseau.
 */
@Composable
fun DownloadsScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val downloads = OfflineModule.downloads
    val items by downloads.store.items.collectAsStateWithLifecycle()
    val active by downloads.active.collectAsStateWithLifecycle()
    val online by OfflineModule.network.online.collectAsStateWithLifecycle()
    val playerState by graph.player.state.collectAsStateWithLifecycle()
    var query by rememberSaveable { mutableStateOf("") }
    var confirmDelete by remember { mutableStateOf<DownloadedTrack?>(null) }

    val filtered = remember(items, query) { items.filter { TrackFilter.matches(it.track, query) } }
    val totalSize = remember(items) { items.sumOf { it.sizeBytes } }
    val currentId = playerState.current?.videoId

    LazyColumn(Modifier.fillMaxSize().statusBarsPadding()) {
        item {
            Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = nav::back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Retour") }
                Text("Téléchargements", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
            }
            Text(
                "${countLabel(items.size)} · ${formatBytes(totalSize)}",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            )
        }
        if (!online) {
            item {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Filled.CloudOff, null, tint = YtColors.TextDim)
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "Hors ligne : seuls les titres téléchargés sont lisibles.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }

        if (active.isNotEmpty()) {
            item {
                Row(
                    Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("En cours", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold, modifier = Modifier.weight(1f))
                    if (active.any { it.state is JobState.Failed }) {
                        TextButton(onClick = downloads::retryFailed) { Text("Réessayer les échecs") }
                    }
                    TextButton(onClick = { active.forEach { downloads.cancel(it.track.videoId) } }) { Text("Tout annuler") }
                }
            }
            items(active, key = { "a:" + it.track.videoId }) { job ->
                ActiveRow(
                    job,
                    onCancel = { downloads.cancel(job.track.videoId) },
                    onRetry = { downloads.enqueue(listOf(job.track)) },
                )
            }
        }

        if (items.isNotEmpty()) {
            item {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    singleLine = true,
                    placeholder = { Text("Filtrer les titres téléchargés") },
                    leadingIcon = { Icon(Icons.Filled.Search, null) },
                    trailingIcon = {
                        if (query.isNotEmpty()) {
                            IconButton(onClick = { query = "" }) { Icon(Icons.Filled.Clear, "Effacer") }
                        }
                    },
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                )
                Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = { graph.player.playList(filtered.map { it.track }) },
                        enabled = filtered.isNotEmpty(),
                    ) {
                        Icon(Icons.Filled.PlayArrow, null)
                        Spacer(Modifier.width(6.dp))
                        Text("Tout lire")
                    }
                    FilledTonalButton(
                        onClick = { graph.player.playList(filtered.map { it.track }.shuffled()) },
                        enabled = filtered.isNotEmpty(),
                    ) {
                        Icon(Icons.Filled.Shuffle, null)
                        Spacer(Modifier.width(6.dp))
                        Text("Aléatoire")
                    }
                }
                Spacer(Modifier.size(8.dp))
            }
            if (filtered.isEmpty()) {
                item {
                    Text(
                        "Aucun titre téléchargé ne correspond au filtre.",
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            }
            items(filtered.size, key = { "d:" + filtered[it].track.videoId }) { i ->
                val d = filtered[i]
                DownloadedRow(
                    d,
                    playing = d.track.videoId == currentId,
                    onClick = { graph.player.playList(filtered.map { it.track }, i) },
                    onDelete = { confirmDelete = d },
                )
            }
        } else if (active.isEmpty()) {
            item {
                Text(
                    "Aucun titre téléchargé. Dans le menu « ⋮ » d'un titre, choisissez « Télécharger » " +
                        "pour l'écouter sans réseau.",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(16.dp),
                )
            }
        }
    }

    confirmDelete?.let { d ->
        AlertDialog(
            onDismissRequest = { confirmDelete = null },
            title = { Text("Supprimer le téléchargement ?") },
            text = { Text("« ${d.track.title} » ne sera plus disponible hors ligne (${formatBytes(d.sizeBytes)} libérés).") },
            confirmButton = {
                TextButton(onClick = {
                    downloads.delete(d.track.videoId)
                    confirmDelete = null
                }) { Text("Supprimer") }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = null }) { Text("Annuler") } },
        )
    }
}

private fun countLabel(n: Int) = if (n <= 1) "$n titre" else "$n titres"

@Composable
private fun DownloadedRow(d: DownloadedTrack, playing: Boolean, onClick: () -> Unit, onDelete: () -> Unit) {
    val t = d.track
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Artwork(t.thumbnails, 48.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                t.title,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyLarge,
                color = if (playing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
            val parts = listOfNotNull(
                TrackMedia.artistLine(t).takeIf { it.isNotBlank() },
                t.durationSecs?.let { formatDuration(it * 1000L) },
                formatBytes(d.sizeBytes),
            )
            Text(
                parts.joinToString(" • "),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        IconButton(onClick = onDelete) { Icon(Icons.Filled.Delete, contentDescription = "Supprimer le téléchargement") }
    }
}

@Composable
private fun ActiveRow(job: ActiveDownload, onCancel: () -> Unit, onRetry: () -> Unit) {
    val t = job.track
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Artwork(t.thumbnails, 48.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(t.title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            when (val s = job.state) {
                JobState.Queued -> {
                    Text("En attente", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                is JobState.Running -> {
                    if (s.total > 0) {
                        LinearProgressIndicator(
                            progress = { (s.bytes.toFloat() / s.total).coerceIn(0f, 1f) },
                            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                        )
                        Text(
                            "${formatBytes(s.bytes)} / ${formatBytes(s.total)}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    } else {
                        LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 4.dp))
                    }
                }
                is JobState.Failed -> {
                    Text(
                        "Échec : ${s.message}",
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        }
        if (job.state is JobState.Failed) {
            IconButton(onClick = onRetry) { Icon(Icons.Filled.Refresh, contentDescription = "Réessayer") }
        }
        IconButton(onClick = onCancel) { Icon(Icons.Filled.Close, contentDescription = "Annuler") }
    }
}

/**
 * Bande « Hors ligne » (visible seulement sans réseau), affichée par `AppScaffold` au-dessus
 * du mini-lecteur.
 */
@Composable
fun OfflineBanner(modifier: Modifier = Modifier) {
    val online by OfflineModule.network.online.collectAsStateWithLifecycle()
    if (online) return
    Row(
        modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Filled.CloudOff, null, modifier = Modifier.size(18.dp), tint = YtColors.TextDim)
        Spacer(Modifier.width(8.dp))
        Text(
            "Hors ligne · titres téléchargés disponibles",
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
