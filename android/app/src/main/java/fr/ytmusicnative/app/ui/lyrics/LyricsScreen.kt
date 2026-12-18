package fr.ytmusicnative.app.ui.lyrics

import fr.ytmusicnative.app.ui.theme.AmbientIntense
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Fullscreen
import androidx.compose.material.icons.filled.FullscreenExit
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.common.LinkedText
import fr.ytmusicnative.app.ui.common.artistLinks
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.nav.AppNavigator
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.ytm_mobile.Lyrics
import uniffi.ytm_mobile.geniusManualSource

/** Route `lyrics` (ouverte depuis « Lecture en cours ») ; écran plein écran. */
@Composable
fun LyricsScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: LyricsViewModel = viewModel { LyricsViewModel(graph) }
    val playerState by graph.player.state.collectAsStateWithLifecycle()
    val lyricsState by vm.lyrics.collectAsStateWithLifecycle()
    val link by vm.link.collectAsStateWithLifecycle()
    var full by rememberSaveable { mutableStateOf(false) }

    BackHandler(enabled = full) { full = false }
    ImmersiveMode(full)
    AmbientIntense()

    val track = playerState.current
    Column(
        Modifier
            .fillMaxSize()
            .then(if (full) Modifier else Modifier.statusBarsPadding().navigationBarsPadding()),
    ) {
        if (!full) {
            Row(Modifier.fillMaxWidth().padding(end = 4.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = nav::back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Retour") }
                if (track != null) {
                    Artwork(track.thumbnails, 44.dp)
                    Spacer(Modifier.width(12.dp))
                }
                Column(Modifier.weight(1f)) {
                    Text(
                        track?.title ?: "Paroles",
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (track != null && track.artists.isNotEmpty()) LinkedText(artistLinks(track.artists, nav))
                }
                IconButton(onClick = { full = true }) { Icon(Icons.Filled.Fullscreen, contentDescription = "Plein écran") }
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                track == null -> Message("Rien en lecture.")
                else -> when (val s = lyricsState) {
                    LoadState.Idle, LoadState.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator()
                    }
                    is LoadState.Error -> Unavailable(s.message, vm, link)
                    is LoadState.Ready -> {
                        val l = s.value
                        if (l == null || l.lines.isEmpty()) {
                            Unavailable(null, vm, link)
                        } else {
                            Column(Modifier.fillMaxSize()) {
                                if (link.open && !full) LinkFormView(vm, link)
                                Box(Modifier.weight(1f)) { LyricsLines(l, full) }
                                if (!full) Footer(l, vm)
                            }
                        }
                    }
                }
            }
            if (full) {
                IconButton(onClick = { full = false }, modifier = Modifier.align(Alignment.TopEnd).padding(8.dp)) {
                    Icon(Icons.Filled.FullscreenExit, contentDescription = "Quitter le plein écran")
                }
            }
        }
    }
}

/** Plein écran : barres système masquées (balayage pour les revoir), écran maintenu allumé. */
@Composable
private fun ImmersiveMode(enabled: Boolean) {
    val view = LocalView.current
    DisposableEffect(enabled) {
        val window = view.context.findActivity()?.window
        val controller = window?.let { WindowCompat.getInsetsController(it, view) }
        if (enabled && controller != null) {
            controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.systemBars())
        }
        view.keepScreenOn = enabled
        onDispose {
            controller?.show(WindowInsetsCompat.Type.systemBars())
            view.keepScreenOn = false
        }
    }
}

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

@Composable
private fun Message(text: String) {
    Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
}

/** Paroles indisponibles (ou erreur) : « Réessayer » et saisie d'un lien Genius. */
@Composable
private fun Unavailable(error: String?, vm: LyricsViewModel, link: LinkForm) {
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("Paroles indisponibles", style = MaterialTheme.typography.titleMedium)
        if (error != null) {
            Spacer(Modifier.height(4.dp))
            Text(error, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        }
        TextButton(onClick = vm::retry) { Text("Réessayer") }
        Spacer(Modifier.height(12.dp))
        LinkFormView(vm, link.copy(open = true))
    }
}

/** Champ du lien Genius : « Coller », « Valider » ; erreur ou attente dessous. */
@Composable
private fun LinkFormView(vm: LyricsViewModel, link: LinkForm) {
    var input by rememberSaveable { mutableStateOf("") }
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(
            "Lien de la page Genius de ce titre :",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = input,
                onValueChange = { input = it },
                enabled = !link.busy,
                singleLine = true,
                placeholder = { Text("https://genius.com/…-lyrics") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { vm.setGeniusLink(input) }),
                trailingIcon = {
                    IconButton(
                        enabled = !link.busy,
                        onClick = {
                            scope.launch {
                                val text = clipboard.getClipEntry()?.clipData?.takeIf { it.itemCount > 0 }
                                    ?.getItemAt(0)?.text?.toString()
                                if (!text.isNullOrBlank()) input = LyricsLogic.pastedLink(text)
                            }
                        },
                    ) { Icon(Icons.Filled.ContentPaste, contentDescription = "Coller") }
                },
                modifier = Modifier.weight(1f),
            )
            Spacer(Modifier.width(8.dp))
            Button(onClick = { vm.setGeniusLink(input) }, enabled = !link.busy && input.isNotBlank()) { Text("Valider") }
        }
        when {
            link.busy -> Text("Téléchargement des paroles…", style = MaterialTheme.typography.bodySmall)
            link.error != null -> Text(link.error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
        }
    }
}

/** Source, « Lien Genius… », « Oublier le lien » (lien manuel). */
@Composable
private fun Footer(l: Lyrics, vm: LyricsViewModel) {
    val manualSource = remember { runCatching { geniusManualSource() }.getOrDefault("Genius (lien manuel)") }
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            "Source : ${l.source}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        TextButton(onClick = vm::toggleLinkForm) { Text("Lien Genius…") }
        if (l.source == manualSource) TextButton(onClick = vm::forgetGeniusLink) { Text("Oublier le lien") }
    }
}

/**
 * Lignes des paroles. Synchronisées : ligne en cours mise en avant et gardée vers le centre,
 * appui sur une ligne = aller à son début ; après un défilement à la main, le suivi reprend
 * au bout de [LyricsLogic.MANUAL_SCROLL_PAUSE_MS].
 */
@Composable
private fun LyricsLines(l: Lyrics, full: Boolean) {
    val player = LocalAppGraph.current.player
    val progress by player.progress.collectAsStateWithLifecycle()
    val starts = remember(l) { l.lines.map { it.startMs } }
    val current = LyricsLogic.currentIndex(starts, l.synced, progress.positionMs)
    val listState = rememberLazyListState()
    var manualUntil by remember { mutableLongStateOf(0L) }

    // Suivi automatique : à chaque changement de ligne et à la fin d'une pause manuelle.
    LaunchedEffect(current, manualUntil, l) {
        if (!l.synced) return@LaunchedEffect
        val wait = LyricsLogic.manualPauseLeft(SystemClock.elapsedRealtime(), manualUntil)
        if (wait > 0) delay(wait)
        listState.animateScrollToItem(current ?: 0)
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val h = maxHeight
        val scale = if (full) 1.5f else 1f
        LazyColumn(
            state = listState,
            // La ligne visée se place au tiers haut : le début de la liste est décalé d'autant.
            contentPadding = PaddingValues(top = if (l.synced) h * 0.35f else 16.dp, bottom = h * 0.5f),
            modifier = Modifier
                .fillMaxSize()
                .pointerInput(Unit) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                        manualUntil = SystemClock.elapsedRealtime() + LyricsLogic.MANUAL_SCROLL_PAUSE_MS
                    }
                },
        ) {
            if (!l.synced) {
                item {
                    Text(
                        "Paroles non synchronisées",
                        style = MaterialTheme.typography.bodySmall,
                        fontStyle = FontStyle.Italic,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
                    )
                }
            }
            itemsIndexed(l.lines) { i, line ->
                val place = LyricsLogic.place(i, current, l.synced)
                val start = line.startMs
                val onSurface = MaterialTheme.colorScheme.onSurface
                val color = when (place) {
                    LinePlace.Current -> onSurface
                    LinePlace.Past -> onSurface.copy(alpha = 0.38f)
                    LinePlace.Upcoming -> onSurface.copy(alpha = 0.55f)
                    LinePlace.Unsynced -> onSurface.copy(alpha = 0.85f)
                }
                val size = (if (place == LinePlace.Current) 26f else 21f) * scale
                Text(
                    line.text.ifEmpty { if (l.synced) "♪" else "" },
                    color = color,
                    fontSize = size.sp,
                    lineHeight = (size * 1.25f).sp,
                    fontWeight = if (place == LinePlace.Current) FontWeight.Bold else FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .fillMaxWidth()
                        .then(
                            if (l.synced && start != null) {
                                Modifier.clickable {
                                    manualUntil = 0L
                                    player.seekTo(start)
                                }
                            } else {
                                Modifier
                            },
                        )
                        .padding(horizontal = 24.dp, vertical = 8.dp),
                )
            }
        }
    }
}
