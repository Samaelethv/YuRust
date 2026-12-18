package fr.ytmusicnative.app.player

import android.os.SystemClock
import android.util.Log
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import fr.ytmusicnative.app.AppGraph
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.ListenReport
import uniffi.ytm_mobile.Track
import uniffi.ytm_mobile.YtmCore

/**
 * Logique du service qui ne dépend pas de l'interface (tourne écran éteint) :
 * * radio automatique quand le dernier titre de la file commence (comme le bureau, mais
 *   préparée à l'avance pour enchaîner sans blanc) ;
 * * titre illisible : on passe au suivant (au plus 3 fois de suite) ;
 * * suivi d'écoute ([ListenTracker]) : événements [PlaybackEvent] et historique YouTube
 *   (`reportListenStart` / `reportWatchtime` du cœur) après 10 s d'écoute.
 */
class PlaybackCoordinator(
    private val player: Player,
    private val graph: AppGraph,
    private val scope: CoroutineScope,
) : Player.Listener {
    private val reporter = YoutubeHistoryReporter(graph, scope)
    private val tracker = ListenTracker()
    private var current: Track? = null
    private var startedAtMs = 0L
    private var ticker: Job? = null

    private var radioJob: Job? = null
    private var radioSeed: String? = null
    private var radioFailedAt = 0L
    private var consecutiveErrors = 0

    private val prefs = graph.app.getSharedPreferences("player", android.content.Context.MODE_PRIVATE)

    init {
        // Modes de répétition et d'aléatoire gardés d'une session à l'autre.
        player.repeatMode = prefs.getInt(KEY_REPEAT, Player.REPEAT_MODE_OFF)
        player.shuffleModeEnabled = prefs.getBoolean(KEY_SHUFFLE, false)
        player.addListener(this)
    }

    fun release() {
        finishCurrent()
        ticker?.cancel()
        radioJob?.cancel()
        player.removeListener(this)
    }

    // ------------------------------------------------------------------ événements du lecteur

    override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
        finishCurrent()
        if (mediaItem != null) startFor(mediaItem)
        maybeExtendWithRadio()
    }

    override fun onTimelineChanged(timeline: androidx.media3.common.Timeline, reason: Int) {
        if (reason == Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED) {
            if (player.mediaItemCount == 0) finishCurrent()
            maybeExtendWithRadio()
        }
    }

    override fun onRepeatModeChanged(repeatMode: Int) {
        prefs.edit().putInt(KEY_REPEAT, repeatMode).apply()
        maybeExtendWithRadio()
    }

    override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
        prefs.edit().putBoolean(KEY_SHUFFLE, shuffleModeEnabled).apply()
        maybeExtendWithRadio()
    }

    override fun onPositionDiscontinuity(
        oldPosition: Player.PositionInfo,
        newPosition: Player.PositionInfo,
        reason: Int,
    ) {
        if (reason == Player.DISCONTINUITY_REASON_SEEK || reason == Player.DISCONTINUITY_REASON_SEEK_ADJUSTMENT) {
            tracker.seeked(newPosition.positionMs / 1000.0)
        }
    }

    override fun onIsPlayingChanged(isPlaying: Boolean) {
        if (isPlaying) {
            consecutiveErrors = 0
            if (current == null) player.currentMediaItem?.let { startFor(it) }
            tracker.seeked(player.currentPosition / 1000.0)
            startTicker()
        } else {
            ticker?.cancel()
        }
        graph.emit(PlaybackEvent.PlayingChanged(current, isPlaying, player.currentPosition))
    }

    override fun onPlaybackStateChanged(playbackState: Int) {
        if (playbackState == Player.STATE_ENDED) {
            finishCurrent()
            maybeExtendWithRadio(ended = true)
        }
    }

    override fun onPlayerError(error: PlaybackException) {
        Log.w(TAG, "lecture impossible (${error.errorCodeName})")
        consecutiveErrors++
        if (consecutiveErrors <= MAX_SKIPS && player.hasNextMediaItem()) {
            player.seekToNextMediaItem()
            player.prepare()
            player.play()
        }
    }

    // ------------------------------------------------------------------ suivi d'écoute

    private fun startFor(item: MediaItem) {
        val track = TrackMedia.toTrack(item, graph.tracks)
        current = track
        startedAtMs = System.currentTimeMillis()
        tracker.start(player.currentPosition.coerceAtLeast(0) / 1000.0)
        val dur = player.duration.takeIf { it > 0 } ?: track.durationSecs?.let { it * 1000L }
        graph.emit(PlaybackEvent.TrackStarted(track, startedAtMs, dur))
        if (player.isPlaying) startTicker()
    }

    private fun finishCurrent() {
        val track = current ?: return
        current = null
        ticker?.cancel()
        val listened = tracker.end()
        graph.emit(PlaybackEvent.TrackEnded(track, startedAtMs, tracker.playedSecs, listened))
        if (listened) reporter.end(tracker.lastPositionSecs)
    }

    private fun startTicker() {
        if (ticker?.isActive == true) return
        ticker = scope.launch {
            while (isActive) {
                delay(TICK_MS)
                if (!player.isPlaying) continue
                val track = current ?: continue
                for (step in tracker.progress(player.currentPosition / 1000.0)) {
                    when (step) {
                        ListenTracker.Step.Listened -> {
                            graph.emit(PlaybackEvent.Listened(track, startedAtMs))
                            val len = player.duration.takeIf { it > 0 }?.let { it / 1000.0 }
                                ?: track.durationSecs?.toDouble()
                            reporter.start(track.videoId, len)
                        }
                        is ListenTracker.Step.Watchtime -> reporter.watchtime(step.positionSecs)
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ radio automatique

    private fun maybeExtendWithRadio(ended: Boolean = false) {
        val n = player.mediaItemCount
        // En répétition, la file boucle : pas de radio. En aléatoire, le « dernier » titre
        // est celui qui n'a pas de suivant dans l'ordre mélangé.
        if (n == 0 || player.repeatMode != Player.REPEAT_MODE_OFF) return
        val last = if (player.shuffleModeEnabled) !player.hasNextMediaItem() else
            QueueRules.shouldExtendWithRadio(player.currentMediaItemIndex, n)
        if (!last) return
        val seed = player.getMediaItemAt(n - 1).mediaId
        if (radioJob?.isActive == true) return
        if (seed == radioSeed) {
            // Déjà fait pour ce titre ; après un échec, nouvel essai au plus toutes les 30 s.
            val failedRecently = radioFailedAt != 0L && SystemClock.elapsedRealtime() - radioFailedAt < RADIO_RETRY_MS
            if (radioFailedAt == 0L || failedRecently || !ended) return
        }
        radioSeed = seed
        radioFailedAt = 0L
        radioJob = scope.launch {
            val core = graph.core.value
            val radio = try {
                withContext(Dispatchers.IO) { core.radio(seed) }
            } catch (e: Exception) {
                Log.i(TAG, "radio automatique indisponible (${e.javaClass.simpleName})")
                radioFailedAt = SystemClock.elapsedRealtime()
                return@launch
            }
            val count = player.mediaItemCount
            // La file a changé entre-temps (autre liste lancée) : on ne touche à rien.
            if (count == 0 || player.getMediaItemAt(count - 1).mediaId != seed) return@launch
            if (player.repeatMode != Player.REPEAT_MODE_OFF) return@launch
            val ids = (0 until count).map { player.getMediaItemAt(it).mediaId }
            val fresh = QueueRules.freshRadioTracks(ids, radio) { it.videoId }
            if (fresh.isEmpty()) return@launch
            val wasEnded = player.playbackState == Player.STATE_ENDED
            graph.tracks.remember(fresh)
            player.addMediaItems(fresh.map(TrackMedia::toMediaItem))
            if (wasEnded) {
                player.seekToDefaultPosition(count)
                player.prepare()
                player.play()
            }
        }
    }

    private companion object {
        const val TAG = "PlaybackCoordinator"
        const val TICK_MS = 1_000L
        const val MAX_SKIPS = 3
        const val RADIO_RETRY_MS = 30_000L
        const val KEY_REPEAT = "repeat_mode"
        const val KEY_SHUFFLE = "shuffle"
    }
}

/**
 * Remontée des écoutes à l'historique YouTube (compte connecté), dans l'ordre, sur un fil
 * d'E/S dédié. Échecs ignorés ; seul un message générique est journalisé (jamais d'URL).
 */
@OptIn(ExperimentalCoroutinesApi::class)
private class YoutubeHistoryReporter(private val graph: AppGraph, private val scope: CoroutineScope) {
    private val io = Dispatchers.IO.limitedParallelism(1)
    private var live: Live? = null

    private class Live(val core: YtmCore, val report: ListenReport, var lastEt: Double)

    /** Début d'écoute (10 s atteintes) : ping de lecture puis premier ping de temps d'écoute. */
    fun start(videoId: String, lengthSecs: Double?) {
        val positionSecs = 0.0
        scope.launch(io) {
            live = null
            if (!graph.reportListensToYoutube) return@launch
            val core = graph.core.value
            if (!core.loggedIn()) return@launch
            try {
                live = Live(core, core.reportListenStart(videoId, lengthSecs), positionSecs)
            } catch (e: Exception) {
                Log.i(TAG, "écoute non remontée (${e.javaClass.simpleName})")
            }
        }
    }

    fun watchtime(positionSecs: Double) {
        scope.launch(io) { ping(positionSecs, false) }
    }

    fun end(positionSecs: Double) {
        scope.launch(io) {
            ping(positionSecs, true)
            live = null
        }
    }

    private fun ping(positionSecs: Double, isFinal: Boolean) {
        val l = live ?: return
        if (positionSecs <= l.lastEt && !isFinal) return
        val to = maxOf(positionSecs, l.lastEt)
        try {
            l.core.reportWatchtime(l.report, l.lastEt, to, isFinal)
        } catch (e: Exception) {
            Log.i(TAG, "ping de temps d'écoute en échec (${e.javaClass.simpleName})")
        }
        l.lastEt = to
    }

    private companion object {
        const val TAG = "YoutubeHistory"
    }
}
