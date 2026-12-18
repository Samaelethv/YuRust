package fr.ytmusicnative.app.ui.common

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.Track

/**
 * Ligne d'un titre des pages (playlist, album, artiste) : pochette ou numéro, titre, artistes
 * et album cliquables, durée, menu « ⋮ » ; appui : [onClick], appui long : menu du titre.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun TrackListRow(
    track: Track,
    nav: AppNavigator,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    playing: Boolean = false,
    number: Int? = null,
    showAlbum: Boolean = true,
    menuExtra: (@Composable ColumnScope.(close: () -> Unit) -> Unit)? = null,
) {
    var menu by remember { mutableStateOf(false) }
    Row(
        modifier
            .fillMaxWidth()
            .combinedClickable(onClick = onClick, onLongClick = { menu = true })
            .padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (number != null) {
            Text(
                number.toString(),
                modifier = Modifier.width(32.dp),
                textAlign = TextAlign.Center,
                style = MaterialTheme.typography.bodyLarge,
                color = if (playing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        } else {
            Artwork(track.thumbnails, 48.dp)
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                track.title,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyLarge,
                color = if (playing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
            LinkedText(trackSubtitle(track, nav, showAlbum))
        }
        LikeButton(track)
        Box {
            IconButton(onClick = { menu = true }) {
                Icon(Icons.Filled.MoreVert, contentDescription = "Plus d'options")
            }
            TrackMenu(track = track, expanded = menu, onDismiss = { menu = false }, nav = nav, extraItems = menuExtra)
        }
    }
}

/** Cœur « J'aime » d'un titre (affiché seulement si connecté), à gauche du menu « ⋮ ». */
@Composable
fun LikeButton(track: Track) {
    val graph = LocalAppGraph.current
    val session by graph.session.collectAsStateWithLifecycle()
    if (session == null) return
    val likes by graph.likes.state.collectAsStateWithLifecycle()
    val liked = likes.isLiked(track.videoId, track.likeStatus)
    IconButton(onClick = { graph.likes.toggle(track) }) {
        Icon(
            if (liked) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
            if (liked) "Retirer des titres aimés" else "Ajouter aux titres aimés",
            tint = if (liked) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
