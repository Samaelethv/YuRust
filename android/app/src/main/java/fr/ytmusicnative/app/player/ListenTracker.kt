package fr.ytmusicnative.app.player

/**
 * Compte le temps réellement écouté du titre courant (sauts exclus) : logique pure, portée de
 * `ListenTracker` du bureau (`native/src/integrations/history.rs`).
 *
 * * à 10 s d'écoute : [Step.Listened] (l'écoute compte : historique YouTube, historique local,
 *   Last.fm…) puis le premier ping de temps d'écoute ;
 * * ensuite un ping [Step.Watchtime] toutes les 30 s d'écoute.
 */
class ListenTracker {
    private var active = false
    private var played = 0.0
    private var lastPos = 0.0
    private var listened = false
    private var ticksSent = 0

    /** Secondes réellement écoutées depuis [start]. */
    val playedSecs: Double get() = played

    /** Dernière position connue (secondes). */
    val lastPositionSecs: Double get() = lastPos

    /** L'écoute a atteint le seuil (déjà signalée). */
    val hasListened: Boolean get() = listened

    fun start(positionSecs: Double = 0.0) {
        active = true
        played = 0.0
        lastPos = positionSecs
        listened = false
        ticksSent = 0
    }

    /** Saut ou reprise : la nouvelle position ne compte pas comme écoutée. */
    fun seeked(positionSecs: Double) {
        lastPos = positionSecs
    }

    /** Position courante pendant la lecture (appelée ~1 fois par seconde). */
    fun progress(positionSecs: Double): List<Step> {
        if (!active) return emptyList()
        val delta = positionSecs - lastPos
        if (delta in 0.0..SEEK_THRESHOLD_SECS) played += delta
        lastPos = positionSecs
        val out = ArrayList<Step>(2)
        if (!listened && played >= MIN_LISTEN_SECS) {
            listened = true
            out += Step.Listened
        }
        val due = if (ticksSent == 0) {
            played >= MIN_LISTEN_SECS
        } else {
            played >= MIN_LISTEN_SECS + ticksSent * WATCHTIME_EVERY_SECS
        }
        if (due) {
            ticksSent++
            out += Step.Watchtime(positionSecs)
        }
        return out
    }

    /** Fin du titre : oublie le suivi. Renvoie `true` si l'écoute avait été signalée. */
    fun end(): Boolean {
        val was = active && listened
        active = false
        return was
    }

    sealed interface Step {
        /** Le titre a été écouté assez longtemps. */
        data object Listened : Step

        /** Ping de temps d'écoute à cette position (secondes de média). */
        data class Watchtime(val positionSecs: Double) : Step
    }

    companion object {
        /** Secondes d'écoute avant qu'un titre compte comme écouté. */
        const val MIN_LISTEN_SECS = 10.0

        /** Intervalle (secondes écoutées) entre deux pings, après le premier. */
        const val WATCHTIME_EVERY_SECS = 30.0

        /** Un écart de position plus grand est un saut, pas de l'écoute. */
        const val SEEK_THRESHOLD_SECS = 3.0
    }
}
