package fr.ytmusicnative.app.player

import android.app.PendingIntent
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import fr.ytmusicnative.app.MainActivity
import fr.ytmusicnative.app.YtmApp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.Dispatchers
import kotlin.random.Random

/**
 * Service de lecture : ExoPlayer dans une `MediaSession` Media3. Media3 le passe en service de
 * premier plan (`FOREGROUND_SERVICE_MEDIA_PLAYBACK`) avec la notification média dès que la
 * lecture démarre : la musique continue écran éteint (wake lock CPU + Wi-Fi :
 * `C.WAKE_MODE_NETWORK`) et se commande depuis la notification, l'écran verrouillé, le casque
 * et le Bluetooth (boutons média routés vers la session).
 *
 * L'interface s'y connecte par [PlayerController] (`MediaController`).
 */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null
    private var coordinator: PlaybackCoordinator? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    override fun onCreate() {
        super.onCreate()
        val graph = (application as YtmApp).graph
        val exo = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(YtmDataSourceFactory(this, graph)))
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(C.USAGE_MEDIA)
                    .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                    .build(),
                /* handleAudioFocus = */ true,
            )
            .setHandleAudioBecomingNoisy(true) // casque débranché → pause
            .setWakeMode(C.WAKE_MODE_NETWORK) // écran éteint : CPU et Wi-Fi gardés éveillés
            .build()
        val player = QueueRulesPlayer(exo)
        coordinator = PlaybackCoordinator(exo, graph, scope)

        val openApp = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(openApp)
            .build()
        // Notification visible aussi sur l'écran verrouillé (voir LockScreenNotificationProvider).
        setMediaNotificationProvider(LockScreenNotificationProvider(this))
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    /** Appli balayée depuis les récents : on continue si la musique joue, sinon on s'arrête. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        val p = session?.player
        if (p == null || !p.playWhenReady || p.mediaItemCount == 0 || p.playbackState == Player.STATE_ENDED) {
            stopSelf()
        }
    }

    override fun onDestroy() {
        coordinator?.release()
        coordinator = null
        session?.run {
            player.release()
            release()
        }
        session = null
        scope.cancel()
        super.onDestroy()
    }
}

/**
 * Applique la règle des 3 s de [QueueRules.previousAction] à « précédent », d'où qu'il vienne
 * (notification, écran verrouillé, casque, interface).
 *
 * Un titre inséré ou déplacé juste après le courant (« Lire ensuite ») est aussi joué juste
 * après lui en lecture aléatoire. L'ordre aléatoire est tenu à jour même quand ce mode est
 * coupé : l'activer ensuite ne perd pas le titre.
 */
@OptIn(UnstableApi::class)
class QueueRulesPlayer(private val exo: ExoPlayer) : ForwardingPlayer(exo) {
    override fun addMediaItem(index: Int, mediaItem: MediaItem) = addMediaItems(index, listOf(mediaItem))

    override fun addMediaItems(index: Int, mediaItems: List<MediaItem>) {
        val current = currentMediaItemIndex
        val order = shuffleOrder()
        super.addMediaItems(index, mediaItems)
        if (order.isNotEmpty() && mediaItems.isNotEmpty() && index == current + 1) {
            applyShuffleOrder(QueueRules.shuffleOrderAfterInsert(order, current, mediaItems.size))
        }
    }

    override fun moveMediaItem(currentIndex: Int, newIndex: Int) {
        val current = currentMediaItemIndex
        val order = shuffleOrder()
        super.moveMediaItem(currentIndex, newIndex)
        val valid = currentIndex in order.indices && newIndex in order.indices
        if (valid && currentIndex != current && newIndex == QueueRules.indexAfterMove(current, currentIndex, newIndex) + 1) {
            applyShuffleOrder(QueueRules.shuffleOrderAfterMoveNext(order, current, currentIndex, newIndex))
        }
    }

    /** Index des titres dans l'ordre aléatoire actuel. */
    private fun shuffleOrder(): List<Int> {
        val timeline = exo.currentTimeline
        if (timeline.isEmpty) return emptyList()
        return generateSequence(timeline.getFirstWindowIndex(true)) { i ->
            timeline.getNextWindowIndex(i, Player.REPEAT_MODE_OFF, true)
        }.takeWhile { it != C.INDEX_UNSET }.toList()
    }

    private fun applyShuffleOrder(order: List<Int>) {
        if (order.size != exo.mediaItemCount) return
        exo.setShuffleOrder(DefaultShuffleOrder(order.toIntArray(), Random.nextLong()))
    }

    override fun seekToPrevious() {
        if (shuffleModeEnabled) {
            super.seekToPrevious()
            return
        }
        val index = if (mediaItemCount == 0) null else currentMediaItemIndex
        when (val a = QueueRules.previousAction(index, currentPosition)) {
            PreviousAction.Restart -> seekTo(0)
            is PreviousAction.Track -> seekToDefaultPosition(a.index)
            PreviousAction.Nothing -> Unit
        }
    }
}
