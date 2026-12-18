package fr.ytmusicnative.app.ui.player

import fr.ytmusicnative.app.ui.theme.AmbientIntense
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Lyrics
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Repeat
import androidx.compose.material.icons.filled.RepeatOne
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.Player
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.common.LikeButton
import fr.ytmusicnative.app.ui.common.TrackMenu
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.components.EmptyBox
import fr.ytmusicnative.app.ui.components.formatDuration
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.ui.theme.YtColors

/**
 * « Lecture en cours » : pochette, titre, artistes (cliquables), progression, contrôles,
 * accès à la file d'attente et aux paroles.
 */
@Composable
fun NowPlayingScreen(nav: AppNavigator) {
    val player = LocalAppGraph.current.player
    val state by player.state.collectAsStateWithLifecycle()
    val progress by player.progress.collectAsStateWithLifecycle()
    var menu by remember { mutableStateOf(false) }
    /** Position en cours de glissement (null : suit la lecture). */
    var dragging by remember { mutableStateOf<Float?>(null) }
    AmbientIntense()

    Column(
        Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 24.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = nav::back) { Icon(Icons.Filled.KeyboardArrowDown, "Fermer") }
            Text(
                "Lecture en cours",
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.weight(1f),
            )
            val track = state.current
            if (track != null) {
                LikeButton(track)
                Box {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "Plus d'options") }
                    TrackMenu(track = track, expanded = menu, onDismiss = { menu = false }, nav = nav)
                }
            }
        }
        val track = state.current
        if (track == null) {
            EmptyBox("Rien en cours de lecture.")
            return@Column
        }

        BoxWithConstraints(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
            val side = minOf(maxWidth, maxHeight)
            val sidePx = with(LocalDensity.current) { side.roundToPx() }
            Artwork(track.thumbnails, side, shape = RoundedCornerShape(12.dp), minWidthPx = sidePx)
        }
        Spacer(Modifier.height(24.dp))
        Text(
            track.title,
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            track.artists.forEachIndexed { i, a ->
                val id = a.browseId
                Text(
                    a.name + if (i < track.artists.lastIndex) "," else "",
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = if (id != null) Modifier.clickable { nav.openArtist(id) } else Modifier,
                )
            }
        }
        Spacer(Modifier.height(16.dp))

        val duration = progress.durationMs.coerceAtLeast(1)
        val shown = dragging ?: (progress.positionMs.toFloat() / duration).coerceIn(0f, 1f)
        Slider(
            value = shown,
            onValueChange = { dragging = it },
            onValueChangeFinished = {
                dragging?.let { player.seekTo((it * duration).toLong()) }
                dragging = null
            },
            enabled = progress.durationMs > 0,
        )
        Row(Modifier.fillMaxWidth()) {
            Text(
                formatDuration((shown * duration).toLong()),
                style = MaterialTheme.typography.bodySmall,
                color = YtColors.TextDim,
            )
            Spacer(Modifier.weight(1f))
            Text(formatDuration(progress.durationMs), style = MaterialTheme.typography.bodySmall, color = YtColors.TextDim)
        }
        Spacer(Modifier.height(8.dp))

        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceEvenly,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = player::toggleShuffle) {
                Icon(
                    Icons.Filled.Shuffle,
                    if (state.shuffle) "Lecture aléatoire : activée" else "Lecture aléatoire : désactivée",
                    tint = if (state.shuffle) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            IconButton(onClick = player::previous, modifier = Modifier.size(56.dp)) {
                Icon(Icons.Filled.SkipPrevious, "Précédent", Modifier.size(36.dp))
            }
            FilledIconButton(onClick = player::togglePlayPause, modifier = Modifier.size(72.dp)) {
                if (state.isBuffering && !state.isPlaying) {
                    CircularProgressIndicator(Modifier.size(32.dp), color = MaterialTheme.colorScheme.onPrimary, strokeWidth = 3.dp)
                } else {
                    Icon(
                        if (state.isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                        if (state.isPlaying) "Pause" else "Lecture",
                        Modifier.size(40.dp),
                    )
                }
            }
            IconButton(onClick = player::next, enabled = state.hasNext || state.repeatMode != Player.REPEAT_MODE_OFF, modifier = Modifier.size(56.dp)) {
                Icon(Icons.Filled.SkipNext, "Suivant", Modifier.size(36.dp))
            }
            IconButton(onClick = player::cycleRepeat) {
                val (icon, label) = when (state.repeatMode) {
                    Player.REPEAT_MODE_ONE -> Icons.Filled.RepeatOne to "Répéter : ce titre"
                    Player.REPEAT_MODE_ALL -> Icons.Filled.Repeat to "Répéter : toute la file"
                    else -> Icons.Filled.Repeat to "Répéter : désactivé"
                }
                Icon(
                    icon,
                    label,
                    tint = if (state.repeatMode != Player.REPEAT_MODE_OFF) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        Spacer(Modifier.height(16.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            IconButton(onClick = nav::openQueue) { Icon(Icons.AutoMirrored.Filled.QueueMusic, "File d'attente") }
            IconButton(onClick = nav::openLyrics) { Icon(Icons.Filled.Lyrics, "Paroles") }
        }
        state.error?.let {
            Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
        }
        Spacer(Modifier.height(16.dp))
    }
}
