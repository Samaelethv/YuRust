package fr.ytmusicnative.app.ui.library

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Download
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import fr.ytmusicnative.app.offline.OfflineModule
import uniffi.ytm_mobile.Track

/** État du bouton « Tout télécharger » d'une liste. */
sealed interface DownloadAllState {
    data object Start : DownloadAllState
    data class InProgress(val done: Int, val total: Int) : DownloadAllState
    data object Done : DownloadAllState
}

object DownloadAllLogic {
    /** `downloaded` : titres déjà sur le disque ; `active` : titres en file ou en cours. */
    fun state(ids: List<String>, downloaded: Set<String>, active: Set<String>): DownloadAllState {
        val unique = ids.filter { it.isNotEmpty() }.distinct()
        if (unique.isEmpty()) return DownloadAllState.Start
        val done = unique.count { it in downloaded }
        return when {
            done == unique.size -> DownloadAllState.Done
            unique.any { it in active } -> DownloadAllState.InProgress(done, unique.size)
            else -> DownloadAllState.Start
        }
    }
}

/** Bouton « Tout télécharger » (x / n pendant le téléchargement, « Téléchargé » à la fin). */
@Composable
fun DownloadAllButton(tracks: List<Track>) {
    val manager = remember { runCatching { OfflineModule.downloads }.getOrNull() } ?: return
    val items by manager.store.items.collectAsStateWithLifecycle()
    val active by manager.active.collectAsStateWithLifecycle()
    val ids = remember(tracks) { tracks.map { it.videoId } }
    val state = DownloadAllLogic.state(
        ids,
        items.map { it.track.videoId }.toSet(),
        active.map { it.track.videoId }.toSet(),
    )
    Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), horizontalArrangement = Arrangement.Center) {
        OutlinedButton(
            onClick = { OfflineModule.downloadAll(tracks) },
            enabled = state is DownloadAllState.Start && tracks.isNotEmpty(),
            contentPadding = ButtonDefaults.ButtonWithIconContentPadding,
        ) {
            val icon = if (state is DownloadAllState.Done) Icons.Filled.CheckCircle else Icons.Filled.Download
            Icon(icon, contentDescription = null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(6.dp))
            Text(
                when (state) {
                    DownloadAllState.Start -> "Tout télécharger"
                    is DownloadAllState.InProgress -> "Téléchargement ${state.done} / ${state.total}"
                    DownloadAllState.Done -> "Téléchargé"
                }
            )
        }
    }
}
