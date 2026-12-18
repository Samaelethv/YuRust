package fr.ytmusicnative.app.player

import uniffi.ytm_mobile.Track

/**
 * Événements de lecture émis par [PlaybackService] sur `AppGraph.playbackEvents` (même
 * pendant que l'écran est éteint et que l'interface n'existe pas). Point d'extension pour
 * l'historique local, Last.fm (scrobble), etc.
 */
sealed interface PlaybackEvent {
    /** Un titre commence (horloge murale `startedAtMs`, durée si connue). */
    data class TrackStarted(val track: Track, val startedAtMs: Long, val durationMs: Long?) : PlaybackEvent

    /** Le titre a été réellement écouté 10 s (seuil de l'historique, comme le bureau). */
    data class Listened(val track: Track, val startedAtMs: Long) : PlaybackEvent

    /** Le titre se termine (fin, passage à un autre, file remplacée). */
    data class TrackEnded(
        val track: Track,
        val startedAtMs: Long,
        val playedSecs: Double,
        val listened: Boolean,
    ) : PlaybackEvent

    /** Lecture / pause. */
    data class PlayingChanged(val track: Track?, val isPlaying: Boolean, val positionMs: Long) : PlaybackEvent
}
