package fr.ytmusicnative.app.ui.queue

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DragHandle
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.RemoveCircleOutline
import androidx.compose.material.icons.filled.VerticalAlignTop
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.common.LinkedText
import fr.ytmusicnative.app.ui.common.TrackMenu
import fr.ytmusicnative.app.ui.common.TrackMenuEntry
import fr.ytmusicnative.app.ui.common.artistLinks
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.components.EmptyBox
import fr.ytmusicnative.app.ui.library.PageTopBar
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.Track

private val ROW_HEIGHT = 64.dp

/** Glissement en cours : ligne saisie et déplacement vertical cumulé (px). */
private data class Drag(val from: Int, val offset: Float)

/** Route `queue` (ouverte depuis « Lecture en cours »). */
@Composable
fun QueueScreen(nav: AppNavigator) {
    val player = LocalAppGraph.current.player
    val state by player.state.collectAsStateWithLifecycle()
    // Aperçu local d'un déplacement, en attendant que le service renvoie la nouvelle file.
    var optimistic by remember { mutableStateOf<Pair<List<Track>, Int>?>(null) }
    LaunchedEffect(state.queue, state.currentIndex) { optimistic = null }
    val queue = optimistic?.first ?: state.queue
    val current = optimistic?.second ?: state.currentIndex
    val upcoming = QueueLogic.upcomingCount(queue.size, current)

    fun move(from: Int, to: Int) {
        if (from == to || from !in queue.indices || to !in queue.indices) return
        optimistic = QueueLogic.applyMove(queue, from, to) to QueueLogic.indexAfterMove(current, from, to)
        player.move(from, to)
    }
    // Le geste de glisser survit aux recompositions : il lit ces valeurs à jour.
    val latestMove by rememberUpdatedState<(Int, Int) -> Unit>({ f, t -> move(f, t) })
    val latestSize by rememberUpdatedState(queue.size)

    Column(Modifier.fillMaxSize()) {
        PageTopBar(nav, "File d'attente") {
            TextButton(onClick = player::clearUpcoming, enabled = upcoming > 0) { Text("Vider la suite") }
        }
        if (queue.isEmpty()) {
            EmptyBox("La file est vide.")
            return@Column
        }

        val listState = rememberLazyListState()
        val rowPx = with(LocalDensity.current) { ROW_HEIGHT.toPx() }
        var drag by remember { mutableStateOf<Drag?>(null) }
        var scrolledOnce by remember { mutableStateOf(false) }

        // Défile jusqu'au titre en cours à l'ouverture puis quand il change.
        LaunchedEffect(state.currentIndex) {
            val cur = state.currentIndex
            if (cur < 0 || drag != null) return@LaunchedEffect
            val anchor = QueueLogic.scrollAnchor(cur)
            if (scrolledOnce) listState.animateScrollToItem(anchor) else listState.scrollToItem(anchor)
            scrolledOnce = true
        }

        val target = drag?.let { QueueLogic.dropIndex(it.from, it.offset, rowPx, queue.size) }
        LazyColumn(Modifier.fillMaxSize(), state = listState, contentPadding = PaddingValues(bottom = 16.dp)) {
            itemsIndexed(queue) { i, t ->
                val d = drag
                val dragged = d?.from == i
                val shift by animateFloatAsState(
                    if (d == null || target == null) 0f else QueueLogic.previewShift(i, d.from, target) * rowPx,
                    label = "queueShift",
                )
                QueueRow(
                    track = t,
                    index = i,
                    size = queue.size,
                    current = current,
                    nav = nav,
                    modifier = Modifier
                        .zIndex(if (dragged) 1f else 0f)
                        .graphicsLayer { translationY = if (dragged) d!!.offset else shift }
                        .then(if (dragged) Modifier.shadow(8.dp).background(MaterialTheme.colorScheme.surfaceContainerHigh) else Modifier),
                    handle = Modifier.pointerInput(i) {
                        detectDragGestures(
                            onDragStart = { drag = Drag(i, 0f) },
                            onDrag = { change, amount ->
                                change.consume()
                                drag = drag?.let { it.copy(offset = it.offset + amount.y) }
                            },
                            onDragEnd = {
                                val end = drag
                                drag = null
                                if (end != null) latestMove(end.from, QueueLogic.dropIndex(end.from, end.offset, rowPx, latestSize))
                            },
                            onDragCancel = { drag = null },
                        )
                    },
                    onPlay = { player.skipTo(i) },
                    onRemove = { player.removeAt(i) },
                    onMove = ::move,
                )
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun QueueRow(
    track: Track,
    index: Int,
    size: Int,
    current: Int,
    nav: AppNavigator,
    modifier: Modifier,
    handle: Modifier,
    onPlay: () -> Unit,
    onRemove: () -> Unit,
    onMove: (Int, Int) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val playing = index == current
    Row(
        modifier
            .fillMaxWidth()
            .height(ROW_HEIGHT)
            .combinedClickable(onClick = onPlay, onLongClick = { menu = true })
            .padding(end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(handle.size(48.dp), contentAlignment = Alignment.Center) {
            Icon(Icons.Filled.DragHandle, contentDescription = "Déplacer", tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Artwork(track.thumbnails, 44.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (playing) {
                    Icon(
                        Icons.AutoMirrored.Filled.VolumeUp,
                        contentDescription = "En cours",
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(16.dp).padding(end = 4.dp),
                    )
                }
                Text(
                    track.title,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodyLarge,
                    color = if (playing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                )
            }
            LinkedText(artistLinks(track.artists, nav))
        }
        // Pas de « × » sur le titre en cours, pour ne pas couper le son par erreur (comme le bureau).
        if (!playing) {
            IconButton(onClick = onRemove) { Icon(Icons.Filled.Close, contentDescription = "Retirer de la file") }
        }
        Box {
            IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, contentDescription = "Plus d'options") }
            TrackMenu(
                track = track,
                expanded = menu,
                onDismiss = { menu = false },
                nav = nav,
                extraItems = { close ->
                    if (current >= 0 && !playing) {
                        val to = QueueLogic.playNextTarget(index, current)
                        if (to != index) {
                            TrackMenuEntry("Placer après le titre en cours", Icons.Filled.VerticalAlignTop) {
                                close()
                                onMove(index, to)
                            }
                        }
                    }
                    if (index > 0) {
                        TrackMenuEntry("Monter", Icons.Filled.ArrowUpward) {
                            close()
                            onMove(index, index - 1)
                        }
                    }
                    if (index + 1 < size) {
                        TrackMenuEntry("Descendre", Icons.Filled.ArrowDownward) {
                            close()
                            onMove(index, index + 1)
                        }
                    }
                    if (!playing) {
                        TrackMenuEntry("Retirer de la file", Icons.Filled.RemoveCircleOutline) {
                            close()
                            onRemove()
                        }
                    }
                },
            )
        }
    }
}
