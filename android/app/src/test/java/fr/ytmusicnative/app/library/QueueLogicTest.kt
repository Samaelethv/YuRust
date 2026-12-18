package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.queue.QueueLogic
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

class QueueLogicTest {
    private val abc = listOf("a", "b", "c", "d", "e")

    @Test
    fun moveDownRemovesThenInserts() {
        // Même sens que Player.moveMediaItem : « b » finit à l'index 3.
        assertEquals(listOf("a", "c", "d", "b", "e"), QueueLogic.applyMove(abc, 1, 3))
    }

    @Test
    fun moveUp() {
        assertEquals(listOf("d", "a", "b", "c", "e"), QueueLogic.applyMove(abc, 3, 0))
    }

    @Test
    fun invalidMoveKeepsList() {
        assertSame(abc, QueueLogic.applyMove(abc, 2, 2))
        assertSame(abc, QueueLogic.applyMove(abc, -1, 2))
        assertSame(abc, QueueLogic.applyMove(abc, 1, 5))
    }

    @Test
    fun indexAfterMoveMatchesApplyMove() {
        // Pour chaque déplacement possible, chaque élément est retrouvé à l'index annoncé.
        for (from in abc.indices) for (to in abc.indices) {
            val moved = QueueLogic.applyMove(abc, from, to)
            for (i in abc.indices) {
                assertEquals("from=$from to=$to i=$i", abc[i], moved[QueueLogic.indexAfterMove(i, from, to)])
            }
        }
    }

    @Test
    fun indexAfterMoveKeepsNoCurrent() {
        assertEquals(-1, QueueLogic.indexAfterMove(-1, 0, 3))
    }

    @Test
    fun dropIndexFollowsHalfRows() {
        val h = 100f
        assertEquals(2, QueueLogic.dropIndex(2, 49f, h, 5))
        assertEquals(3, QueueLogic.dropIndex(2, 51f, h, 5))
        assertEquals(4, QueueLogic.dropIndex(2, 230f, h, 5))
        assertEquals(1, QueueLogic.dropIndex(2, -60f, h, 5))
    }

    @Test
    fun dropIndexStaysInQueue() {
        assertEquals(4, QueueLogic.dropIndex(2, 10_000f, 100f, 5))
        assertEquals(0, QueueLogic.dropIndex(2, -10_000f, 100f, 5))
        assertEquals(2, QueueLogic.dropIndex(2, 300f, 0f, 5))
        assertEquals(0, QueueLogic.dropIndex(0, 0f, 100f, 0))
    }

    @Test
    fun previewShiftMakesRoomWhereTheRowWillLand() {
        // Glisser 1 → 3 : les lignes 2 et 3 remontent d'une ligne.
        assertEquals(listOf(0, 0, -1, -1, 0), abc.indices.map { QueueLogic.previewShift(it, 1, 3) })
        // Glisser 3 → 1 : les lignes 1 et 2 descendent.
        assertEquals(listOf(0, 1, 1, 0, 0), abc.indices.map { QueueLogic.previewShift(it, 3, 1) })
        // Pas de déplacement : rien ne bouge.
        assertEquals(listOf(0, 0, 0, 0, 0), abc.indices.map { QueueLogic.previewShift(it, 2, 2) })
    }

    @Test
    fun previewMatchesFinalOrder() {
        // L'aperçu (position + décalage) donne exactement l'ordre final.
        for (from in abc.indices) for (to in abc.indices) {
            val preview = abc.indices
                .map { i -> i to (if (i == from) to else i + QueueLogic.previewShift(i, from, to)) }
                .sortedBy { it.second }
                .map { abc[it.first] }
            assertEquals("from=$from to=$to", QueueLogic.applyMove(abc, from, to), preview)
        }
    }

    @Test
    fun playNextTargetLandsRightAfterCurrent() {
        for (cur in abc.indices) for (from in abc.indices) {
            if (from == cur) continue
            val moved = QueueLogic.applyMove(abc, from, QueueLogic.playNextTarget(from, cur))
            val curPos = moved.indexOf(abc[cur])
            assertEquals("from=$from cur=$cur", abc[from], moved[curPos + 1])
        }
    }

    @Test
    fun scrollAnchorShowsRowsAbove() {
        assertEquals(0, QueueLogic.scrollAnchor(0))
        assertEquals(0, QueueLogic.scrollAnchor(1))
        assertEquals(8, QueueLogic.scrollAnchor(10))
    }

    @Test
    fun upcomingCount() {
        assertEquals(3, QueueLogic.upcomingCount(5, 1))
        assertEquals(0, QueueLogic.upcomingCount(5, 4))
        assertEquals(5, QueueLogic.upcomingCount(5, -1))
        assertEquals(0, QueueLogic.upcomingCount(0, -1))
    }
}
