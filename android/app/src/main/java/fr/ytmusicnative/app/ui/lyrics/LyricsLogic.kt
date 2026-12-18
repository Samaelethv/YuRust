package fr.ytmusicnative.app.ui.lyrics

/** Place d'une ligne de paroles par rapport à la ligne en cours. */
enum class LinePlace { Past, Current, Upcoming, Unsynced }

/** Règles pures des paroles (testées sans Android). */
object LyricsLogic {
    /** Après un défilement à la main, le suivi automatique reprend au bout de ce délai. */
    const val MANUAL_SCROLL_PAUSE_MS = 4_000L

    /**
     * Ligne en cours à `positionMs` : la dernière des lignes de tête dont le début est atteint
     * (même règle que le cœur, `Lyrics::current_index`) ; `null` avant la première ligne ou
     * si les paroles ne sont pas synchronisées. `startTimes` : début de chaque ligne (ms).
     */
    fun currentIndex(startTimes: List<Long?>, synced: Boolean, positionMs: Long): Int? {
        if (!synced) return null
        var n = 0
        while (n < startTimes.size) {
            val start = startTimes[n] ?: break
            if (start > positionMs) break
            n++
        }
        return if (n == 0) null else n - 1
    }

    /** Place de la ligne `index` quand la ligne en cours est `current`. */
    fun place(index: Int, current: Int?, synced: Boolean): LinePlace = when {
        !synced -> LinePlace.Unsynced
        current == null -> LinePlace.Upcoming
        index < current -> LinePlace.Past
        index == current -> LinePlace.Current
        else -> LinePlace.Upcoming
    }

    /** Temps restant (ms) avant la reprise du suivi automatique ; 0 : suivi actif. */
    fun manualPauseLeft(nowMs: Long, manualUntilMs: Long): Long = (manualUntilMs - nowMs).coerceAtLeast(0)

    /** Texte collé ramené à un lien : premier mot qui ressemble à une adresse, sans espaces. */
    fun pastedLink(text: String): String {
        val words = text.trim().split(Regex("\\s+"))
        return words.firstOrNull { it.startsWith("http://") || it.startsWith("https://") || it.contains("genius.com") }
            ?: text.trim()
    }
}
