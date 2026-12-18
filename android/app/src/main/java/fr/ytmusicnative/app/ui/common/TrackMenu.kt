package fr.ytmusicnative.app.ui.common

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.automirrored.filled.PlaylistPlay
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.filled.Album
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.Radio
import androidx.compose.material.icons.filled.ThumbDown
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.util.userMessage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Track

/**
 * Menu d'un titre (appui long ou « ⋮ »), affiché quand `expanded` ; `onDismiss` le ferme.
 * Appelé par toutes les listes de titres (TrackRow, cartes de l'accueil, « Lecture en
 * cours », file d'attente, pages).
 *
 * * `onNotInterested` : l'appelant masque l'élément (accueil) ; « Pas intéressé » prévient
 *   aussi YouTube quand le titre porte un jeton (`Track.notInterested`). Sans jeton ni
 *   rappel, l'entrée est inactive.
 * * `extraItems` : entrées propres à l'appelant, en tête du menu (file d'attente…) ; la
 *   fonction reçue ferme le menu.
 */
@Composable
fun TrackMenu(
    track: Track,
    expanded: Boolean,
    onDismiss: () -> Unit,
    nav: AppNavigator,
    onNotInterested: (() -> Unit)? = null,
    extraItems: (@Composable ColumnScope.(close: () -> Unit) -> Unit)? = null,
) {
    val graph = LocalAppGraph.current
    val session by graph.session.collectAsStateWithLifecycle()
    var picker by rememberSaveable { mutableStateOf(false) }
    val likes by graph.likes.state.collectAsStateWithLifecycle()

    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        Text(
            track.title,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            style = MaterialTheme.typography.titleSmall,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp).widthIn(max = 280.dp),
        )
        if (extraItems != null) {
            extraItems(onDismiss)
            HorizontalDivider()
        }
        val liked = likes.isLiked(track.videoId, track.likeStatus)
        Entry(
            when {
                session == null -> "Ajouter aux titres aimés (connexion requise)"
                liked -> "Retirer des titres aimés"
                else -> "Ajouter aux titres aimés"
            },
            if (liked) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
            enabled = session != null,
        ) {
            onDismiss()
            graph.likes.toggle(track)
        }
        Entry("Lire ensuite", Icons.AutoMirrored.Filled.PlaylistPlay) {
            onDismiss()
            graph.player.playNext(track)
            graph.toast("Lecture ensuite : ${track.title}")
        }
        Entry("Ajouter à la file", Icons.AutoMirrored.Filled.QueueMusic) {
            onDismiss()
            graph.player.enqueue(track)
            graph.toast("Ajouté à la file : ${track.title}")
        }
        Entry(
            if (session != null) "Ajouter à une playlist" else "Ajouter à une playlist (connexion requise)",
            Icons.AutoMirrored.Filled.PlaylistAdd,
            enabled = session != null,
        ) {
            onDismiss()
            picker = true
        }
        Entry("Radio du titre", Icons.Filled.Radio) {
            onDismiss()
            graph.player.startRadio(track)
        }
        for (artist in track.artists) {
            val id = artist.browseId ?: continue
            Entry("Artiste : ${artist.name}", Icons.Filled.Person) {
                onDismiss()
                nav.openArtist(id)
            }
        }
        track.album?.let { album ->
            val id = album.browseId ?: return@let
            Entry("Album : ${album.name}", Icons.Filled.Album) {
                onDismiss()
                nav.openAlbum(id)
            }
        }
        val token = track.notInterested
        Entry("Pas intéressé", Icons.Filled.ThumbDown, enabled = token != null || onNotInterested != null) {
            onDismiss()
            onNotInterested?.invoke()
            if (token != null) {
                graph.appScope.launch {
                    val core = graph.core.value
                    try {
                        withContext(Dispatchers.IO) { core.notInterested(token) }
                        graph.toast("C'est noté : ce titre vous sera moins proposé.")
                    } catch (e: Exception) {
                        graph.toast("« Pas intéressé » non transmis : ${e.userMessage()}")
                    }
                }
            }
        }
        if (expanded) {
            val downloads = DownloadActions.current
            downloads.menuEntry(track)?.let { entry ->
                HorizontalDivider()
                Entry(entry.label, Icons.Filled.Download, enabled = entry.enabled) {
                    onDismiss()
                    downloads.onMenuAction(track)
                }
            }
        }
    }

    if (picker) {
        PlaylistPickerDialog(track = track, onDismiss = { picker = false })
    }
}

@Composable
private fun Entry(label: String, icon: ImageVector, enabled: Boolean = true, onClick: () -> Unit) {
    DropdownMenuItem(
        text = { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        leadingIcon = { Icon(icon, contentDescription = null) },
        enabled = enabled,
        onClick = onClick,
    )
}

/** Entrée simple pour les `extraItems` d'un [TrackMenu]. */
@Composable
fun TrackMenuEntry(label: String, icon: ImageVector, enabled: Boolean = true, onClick: () -> Unit) =
    Entry(label, icon, enabled, onClick)
