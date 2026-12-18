package fr.ytmusicnative.app.ui.library

/** Règles pures des pages de bibliothèque (testées sans Android). */
object LibraryLogic {
    /** Identifiant de la playlist « Titres aimés ». */
    const val LIKED_ID = "LM"

    /** Nombre de lignes restantes sous l'écran à partir duquel on charge la suite. */
    const val LOAD_MORE_THRESHOLD = 8

    /**
     * Charger la page suivante ? Oui quand une suite existe, qu'aucun chargement n'est en
     * cours et que la dernière ligne visible est à moins de [threshold] lignes de la fin.
     */
    fun shouldLoadMore(
        lastVisibleIndex: Int,
        totalItems: Int,
        hasMore: Boolean,
        loading: Boolean,
        threshold: Int = LOAD_MORE_THRESHOLD,
    ): Boolean = hasMore && !loading && totalItems > 0 && lastVisibleIndex >= totalItems - 1 - threshold

    /**
     * Jeton de la page d'après, à partir de celui qu'on vient d'utiliser et de la réponse :
     * `null` (fin) si YouTube ne renvoie plus de jeton, renvoie le même (boucle) ou une page
     * vide.
     */
    fun nextContinuation(used: String, received: String?, pageEmpty: Boolean): String? =
        received?.takeIf { it.isNotBlank() && it != used && !pageEmpty }

    /** Durée totale lisible : « 45 min », « 1 h 05 », « moins d'une minute ». */
    fun formatTotal(totalSecs: Long): String {
        val minutes = totalSecs / 60
        return when {
            totalSecs <= 0 -> ""
            minutes < 1 -> "moins d'une minute"
            minutes < 60 -> "$minutes min"
            else -> "%d h %02d".format(minutes / 60, minutes % 60)
        }
    }

    /**
     * Résumé d'une liste : « 12 titres · 45 min » ; `more` (suite non chargée) : « Plus de
     * 100 titres » sans durée (elle serait fausse).
     */
    fun tracksSummary(count: Int, durationsSecs: List<Int?>, more: Boolean = false): String {
        val titles = if (count <= 1) "$count titre" else "$count titres"
        if (more) return "Plus de $titles"
        val total = formatTotal(durationsSecs.sumOf { (it ?: 0).toLong() })
        return if (total.isEmpty()) titles else "$titles · $total"
    }

    /**
     * Playlists de la bibliothèque avec « Titres aimés » en tête : déplacée si YouTube la
     * renvoie, ajoutée (`liked()`) sinon.
     */
    fun <T> likedFirst(list: List<T>, id: (T) -> String, liked: () -> T): List<T> {
        val existing = list.firstOrNull { id(it) == LIKED_ID }
        return listOf(existing ?: liked()) + list.filter { id(it) != LIKED_ID }
    }
}
