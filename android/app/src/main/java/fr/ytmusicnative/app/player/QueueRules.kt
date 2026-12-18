package fr.ytmusicnative.app.player

/**
 * Règles pures de la file d'attente (aucun lecteur, aucun réseau) : testées seules, appliquées
 * par [PlaybackService] (notification, écran verrouillé, casque) et [PlayerController] (écrans).
 * Mêmes règles que le bureau (`native/src/player/queue.rs`).
 */
object QueueRules {
    /** Au-delà de cette position, « précédent » revient au début du titre. */
    const val RESTART_THRESHOLD_MS: Long = 3_000L

    /**
     * Règle du bouton « précédent » : au-delà de 3 s (ou sur le premier titre) on recommence le
     * titre courant, sinon on recule d'un titre. Exactement 3 s n'est pas « au-delà ».
     */
    fun previousAction(currentIndex: Int?, positionMs: Long): PreviousAction = when {
        currentIndex == null || currentIndex < 0 -> PreviousAction.Nothing
        positionMs > RESTART_THRESHOLD_MS || currentIndex == 0 -> PreviousAction.Restart
        else -> PreviousAction.Track(currentIndex - 1)
    }

    /** Index de départ d'une nouvelle file, borné au dernier titre ; `null` si la liste est vide. */
    fun clampStart(start: Int, size: Int): Int? =
        if (size <= 0) null else start.coerceIn(0, size - 1)

    /**
     * Où insérer un titre « Lire ensuite » : juste après le courant (le dernier « lire ensuite »
     * passe donc en premier). File vide : index 0, et la lecture doit démarrer.
     */
    fun playNextIndex(currentIndex: Int?, size: Int): Int =
        if (currentIndex == null || currentIndex < 0 || size == 0) 0 else (currentIndex + 1).coerceAtMost(size)

    /**
     * Radio automatique : à lancer quand le titre courant est le dernier de la file (on la
     * prépare pendant qu'il joue, pour enchaîner sans blanc, même écran éteint).
     */
    fun shouldExtendWithRadio(currentIndex: Int, size: Int): Boolean =
        size > 0 && currentIndex >= size - 1

    /**
     * Titres de la radio à ajouter : ceux qui ne sont pas déjà dans la file, sans doublon,
     * dans l'ordre de la radio.
     */
    fun <T> freshRadioTracks(queueIds: Collection<String>, radio: List<T>, id: (T) -> String): List<T> {
        val seen = HashSet(queueIds)
        return radio.filter { seen.add(id(it)) }
    }

    /**
     * Nouvel index courant après déplacement d'un titre de `from` vers `to` (déjà bornés) ;
     * le titre courant est suivi.
     */
    fun indexAfterMove(current: Int, from: Int, to: Int): Int = when {
        current == from -> to
        from < current && to >= current -> current - 1
        from > current && to <= current -> current + 1
        else -> current
    }
}

/** Ce que doit faire le lecteur pour « précédent ». */
sealed interface PreviousAction {
    /** Rejouer le titre courant depuis le début. */
    data object Restart : PreviousAction

    /** Jouer le titre d'index donné. */
    data class Track(val index: Int) : PreviousAction

    /** File vide : rien à faire. */
    data object Nothing : PreviousAction
}
