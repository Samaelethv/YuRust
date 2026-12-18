package fr.ytmusicnative.app.ui.queue

import kotlin.math.roundToInt

/**
 * Règles pures de la file d'attente (testées sans Android). Un déplacement `from → to` suit
 * `Player.moveMediaItem` (Media3) : l'élément est retiré puis inséré à l'index `to` de la
 * liste résultante.
 */
object QueueLogic {
    /** Lignes laissées visibles au-dessus du titre en cours quand on défile jusqu'à lui. */
    const val ROWS_ABOVE_CURRENT = 2

    /** Liste après déplacement de `from` vers `to` (indices hors bornes : liste inchangée). */
    fun <T> applyMove(list: List<T>, from: Int, to: Int): List<T> {
        if (from !in list.indices || to !in list.indices || from == to) return list
        val out = list.toMutableList()
        out.add(to, out.removeAt(from))
        return out
    }

    /** Nouvelle position de l'élément d'index `index` après le déplacement `from → to`. */
    fun indexAfterMove(index: Int, from: Int, to: Int): Int = when {
        index < 0 || from == to -> index
        index == from -> to
        from < index && index <= to -> index - 1
        to <= index && index < from -> index + 1
        else -> index
    }

    /**
     * Index de dépôt d'une ligne saisie à `from` et glissée de `offsetPx` (positif : vers le
     * bas), toutes les lignes mesurant `rowHeightPx` : on change de place dès que la ligne a
     * parcouru la moitié d'une ligne voisine.
     */
    fun dropIndex(from: Int, offsetPx: Float, rowHeightPx: Float, size: Int): Int {
        if (size <= 0) return 0
        if (rowHeightPx <= 0f) return from.coerceIn(0, size - 1)
        return (from + (offsetPx / rowHeightPx).roundToInt()).coerceIn(0, size - 1)
    }

    /**
     * Décalage d'aperçu (en lignes) de la ligne `index` pendant qu'on glisse `from` vers
     * `target` : les lignes entre les deux se poussent pour faire de la place.
     */
    fun previewShift(index: Int, from: Int, target: Int): Int = when {
        index == from -> 0
        from < target && index in (from + 1)..target -> -1
        target < from && index in target until from -> 1
        else -> 0
    }

    /** Cible de déplacement pour placer `from` juste après le titre en cours `current`. */
    fun playNextTarget(from: Int, current: Int): Int = if (from > current) current + 1 else current

    /** Première ligne à afficher pour voir le titre en cours avec un peu de contexte. */
    fun scrollAnchor(current: Int, rowsAbove: Int = ROWS_ABOVE_CURRENT): Int = (current - rowsAbove).coerceAtLeast(0)

    /** Nombre de titres après le titre en cours. */
    fun upcomingCount(size: Int, current: Int): Int = if (current < 0) size else (size - current - 1).coerceAtLeast(0)
}
