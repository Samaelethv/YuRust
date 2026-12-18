package fr.ytmusicnative.app.player

import android.content.ComponentName
import android.content.Context
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.util.userMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Track

/** État du lecteur vu par l'interface. */
data class PlayerState(
    /** Connecté au service de lecture. */
    val connected: Boolean = false,
    /** File d'attente complète (titres passés, courant, à venir). */
    val queue: List<Track> = emptyList(),
    /** Index du titre courant dans [queue], -1 si aucun. */
    val currentIndex: Int = -1,
    val current: Track? = null,
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val hasNext: Boolean = false,
    /** `Player.REPEAT_MODE_OFF`, `_ALL` ou `_ONE`. */
    val repeatMode: Int = Player.REPEAT_MODE_OFF,
    val shuffle: Boolean = false,
    /** Dernier message d'erreur de lecture (null : pas d'erreur). */
    val error: String? = null,
)

/** Mode de répétition suivant au clic : désactivé → toute la file → ce titre. */
fun nextRepeatMode(mode: Int): Int = when (mode) {
    Player.REPEAT_MODE_OFF -> Player.REPEAT_MODE_ALL
    Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ONE
    else -> Player.REPEAT_MODE_OFF
}

/** Position de lecture (mise à jour ~4 fois/s pendant la lecture). */
data class PlaybackProgress(val positionMs: Long = 0, val durationMs: Long = 0, val bufferedMs: Long = 0)

/**
 * Point d'entrée unique des écrans vers la lecture : un `MediaController` relié à
 * [PlaybackService]. Tous les appels se font sur le thread principal ; ils sont mis en attente
 * tant que la connexion au service n'est pas établie.
 *
 * Accès : `LocalAppGraph.current.player` (Compose) ou `graph.player`.
 */
@OptIn(UnstableApi::class)
class PlayerController(private val context: Context, private val graph: AppGraph) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var future: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null
    private val pending = ArrayDeque<(MediaController) -> Unit>()
    private var ticker: Job? = null

    /** L'interface est visible (entre `connect` et `disconnect`). */
    private var wanted = false

    private val _state = MutableStateFlow(PlayerState())
    val state: StateFlow<PlayerState> = _state.asStateFlow()

    private val _progress = MutableStateFlow(PlaybackProgress())
    val progress: StateFlow<PlaybackProgress> = _progress.asStateFlow()

    private val _messages = MutableSharedFlow<String>(extraBufferCapacity = 8)

    /** Messages ponctuels à afficher (erreurs de lecture, radio indisponible…). */
    val messages: SharedFlow<String> = _messages.asSharedFlow()

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            refresh(rebuildQueue = events.contains(Player.EVENT_TIMELINE_CHANGED))
        }

        override fun onPlayerError(error: PlaybackException) {
            val msg = error.cause?.userMessage() ?: error.errorCodeName
            _messages.tryEmit("Lecture impossible : $msg")
        }
    }

    // ------------------------------------------------------------------ connexion

    /** Relie le contrôleur au service (appelé par l'activité dans `onStart`). */
    fun connect() {
        wanted = true
        if (future != null) return
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val f = MediaController.Builder(context, token).buildAsync()
        future = f
        f.addListener({
            if (future !== f) return@addListener
            val c = try {
                f.get()
            } catch (_: Exception) {
                future = null
                return@addListener
            }
            controller = c
            c.addListener(listener)
            refresh(rebuildQueue = true)
            while (pending.isNotEmpty()) pending.removeFirst().invoke(c)
        }, ContextCompat.getMainExecutor(context))
    }

    /** Libère le contrôleur (activité dans `onStop`) ; la lecture continue dans le service. */
    fun disconnect() {
        wanted = false
        ticker?.cancel()
        controller?.removeListener(listener)
        controller = null
        future?.let { MediaController.releaseFuture(it) }
        future = null
        _state.value = _state.value.copy(connected = false)
    }

    private fun withController(action: (MediaController) -> Unit) {
        val c = controller
        if (c != null) {
            action(c)
        } else {
            // Exécutée à la prochaine connexion (l'interface revient au premier plan).
            pending.addLast(action)
            if (wanted) connect()
        }
    }

    // ------------------------------------------------------------------ file d'attente

    /** Remplace la file par `tracks` et joue à partir de `startIndex`. */
    fun playList(tracks: List<Track>, startIndex: Int = 0, startPositionMs: Long = 0) {
        val start = QueueRules.clampStart(startIndex, tracks.size) ?: return
        graph.tracks.remember(tracks)
        val items = tracks.map(TrackMedia::toMediaItem)
        withController { c ->
            c.setMediaItems(items, start, startPositionMs)
            c.prepare()
            c.play()
        }
    }

    /** Joue un seul titre (la radio automatique prendra le relais à la fin). */
    fun playTrack(track: Track) = playList(listOf(track))

    /** « Lire ensuite » : juste après le titre courant (file vide : lecture immédiate). */
    fun playNext(tracks: List<Track>) {
        if (tracks.isEmpty()) return
        graph.tracks.remember(tracks)
        withController { c ->
            if (c.mediaItemCount == 0) {
                playList(tracks)
            } else {
                val at = QueueRules.playNextIndex(c.currentMediaItemIndex, c.mediaItemCount)
                c.addMediaItems(at, tracks.map(TrackMedia::toMediaItem))
            }
        }
    }

    fun playNext(track: Track) = playNext(listOf(track))

    /** « Ajouter à la file » : à la fin (file vide : lecture immédiate). */
    fun enqueue(tracks: List<Track>) {
        if (tracks.isEmpty()) return
        graph.tracks.remember(tracks)
        withController { c ->
            if (c.mediaItemCount == 0) playList(tracks) else c.addMediaItems(tracks.map(TrackMedia::toMediaItem))
        }
    }

    fun enqueue(track: Track) = enqueue(listOf(track))

    /** Lance la radio d'un titre : la file devient ce titre suivi de sa radio. */
    fun startRadio(seed: Track) {
        scope.launch {
            val core = graph.core.value
            val radio = try {
                withContext(Dispatchers.IO) { core.radio(seed.videoId) }
            } catch (e: Exception) {
                _messages.tryEmit("Radio indisponible : ${e.userMessage()}")
                return@launch
            }
            val fresh = QueueRules.freshRadioTracks(listOf(seed.videoId), radio) { it.videoId }
            if (fresh.isEmpty()) _messages.tryEmit("La radio n'a renvoyé aucun titre.")
            playList(listOf(seed) + fresh)
        }
    }

    /** Joue le titre d'index `index` de la file. */
    fun skipTo(index: Int) = withController { c ->
        if (index !in 0 until c.mediaItemCount) return@withController
        c.seekToDefaultPosition(index)
        if (c.playbackState == Player.STATE_IDLE) c.prepare()
        c.play()
    }

    /** Retire le titre d'index `index` (le titre courant : passe au suivant). */
    fun removeAt(index: Int) = withController { c ->
        if (index in 0 until c.mediaItemCount) c.removeMediaItem(index)
    }

    /** Déplace un titre de la file ; le titre courant est suivi. */
    fun move(from: Int, to: Int) = withController { c ->
        val n = c.mediaItemCount
        if (from !in 0 until n) return@withController
        c.moveMediaItem(from, to.coerceIn(0, n - 1))
    }

    /** Supprime tous les titres après le courant. */
    fun clearUpcoming() = withController { c ->
        val n = c.mediaItemCount
        val cur = c.currentMediaItemIndex
        if (n > 0 && cur + 1 < n) c.removeMediaItems(cur + 1, n)
    }

    // ------------------------------------------------------------------ transport

    fun togglePlayPause() = withController { Util.handlePlayPauseButtonAction(it) }

    fun play() = withController { c ->
        if (c.playbackState == Player.STATE_IDLE) c.prepare()
        c.play()
    }

    fun pause() = withController { it.pause() }

    fun next() = withController { it.seekToNext() }

    /** Règle des 3 s ([QueueRules.previousAction]), appliquée dans le service. */
    fun previous() = withController { it.seekToPrevious() }

    /** Répétition : désactivée → toute la file → ce titre → désactivée. */
    fun cycleRepeat() = withController { c -> c.repeatMode = nextRepeatMode(c.repeatMode) }

    fun toggleShuffle() = withController { c -> c.shuffleModeEnabled = !c.shuffleModeEnabled }

    fun seekTo(positionMs: Long) = withController { c ->
        c.seekTo(positionMs.coerceAtLeast(0))
        _progress.value = _progress.value.copy(positionMs = positionMs.coerceAtLeast(0))
    }

    // ------------------------------------------------------------------ état

    private fun refresh(rebuildQueue: Boolean) {
        val c = controller ?: return
        val old = _state.value
        val queue = if (rebuildQueue || !old.connected) {
            (0 until c.mediaItemCount).map { TrackMedia.toTrack(c.getMediaItemAt(it), graph.tracks) }
        } else {
            old.queue
        }
        val index = if (queue.isEmpty()) -1 else c.currentMediaItemIndex
        _state.value = PlayerState(
            connected = true,
            queue = queue,
            currentIndex = index,
            current = queue.getOrNull(index),
            isPlaying = c.isPlaying,
            isBuffering = c.playbackState == Player.STATE_BUFFERING,
            hasNext = c.hasNextMediaItem(),
            repeatMode = c.repeatMode,
            shuffle = c.shuffleModeEnabled,
            error = c.playerError?.let { e -> e.cause?.userMessage() ?: e.errorCodeName },
        )
        updateProgress(c)
        if (c.isPlaying) startTicker() else ticker?.cancel()
    }

    private fun updateProgress(c: MediaController) {
        _progress.value = PlaybackProgress(
            positionMs = c.currentPosition.coerceAtLeast(0),
            durationMs = c.duration.takeIf { it > 0 }
                ?: (_state.value.current?.durationSecs?.let { it * 1000L } ?: 0L),
            bufferedMs = c.bufferedPosition.coerceAtLeast(0),
        )
    }

    private fun startTicker() {
        if (ticker?.isActive == true) return
        ticker = scope.launch {
            while (isActive) {
                controller?.let { updateProgress(it) } ?: break
                delay(250)
            }
        }
    }
}
