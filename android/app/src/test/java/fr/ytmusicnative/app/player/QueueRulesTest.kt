package fr.ytmusicnative.app.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QueueRulesTest {
    // ------------------------------------------------------------ règle des 3 s

    @Test
    fun previousRestartsAfterThreeSeconds() {
        assertEquals(PreviousAction.Restart, QueueRules.previousAction(2, 3_500))
    }

    @Test
    fun previousGoesBackBeforeThreeSeconds() {
        assertEquals(PreviousAction.Track(1), QueueRules.previousAction(2, 1_000))
    }

    @Test
    fun exactlyThreeSecondsGoesBack() {
        // « au-delà » de 3 s seulement : à 3 000 ms pile on recule encore.
        assertEquals(PreviousAction.Track(0), QueueRules.previousAction(1, 3_000))
        assertEquals(PreviousAction.Restart, QueueRules.previousAction(1, 3_001))
    }

    @Test
    fun previousOnFirstTrackRestarts() {
        assertEquals(PreviousAction.Restart, QueueRules.previousAction(0, 500))
    }

    @Test
    fun previousOnEmptyQueueDoesNothing() {
        assertEquals(PreviousAction.Nothing, QueueRules.previousAction(null, 10_000))
        assertEquals(PreviousAction.Nothing, QueueRules.previousAction(-1, 0))
    }

    // ------------------------------------------------------------ file d'attente

    @Test
    fun playNextFollowsCurrentInShuffleOrder() {
        // File a b c d (courant : b), ordre aléatoire d b a c ; on insère x puis y après b.
        val order = QueueRules.shuffleOrderAfterInsert(listOf(3, 1, 0, 2), current = 1, count = 2)
        // File a b x y c d : d b x y a c.
        assertEquals(listOf(5, 1, 2, 3, 0, 4), order)
    }

    @Test
    fun moveAfterCurrentFollowsItInShuffleOrder() {
        for (from in 0..4) for (current in 0..4) {
            if (from == current) continue
            val ids = listOf("a", "b", "c", "d", "e")
            val order = listOf(3, 1, 4, 0, 2)
            val to = if (from > current) current + 1 else current
            val queue = ids.toMutableList().apply { add(to, removeAt(from)) }
            val played = QueueRules.shuffleOrderAfterMoveNext(order, current, from, to).map { queue[it] }
            assertEquals(ids.toSet(), played.toSet())
            assertEquals(5, played.size)
            assertEquals(ids[from], played[played.indexOf(ids[current]) + 1])
        }
    }

    @Test
    fun clampStartBoundsToQueue() {
        assertNull(QueueRules.clampStart(0, 0))
        assertEquals(1, QueueRules.clampStart(1, 3))
        assertEquals(1, QueueRules.clampStart(9, 2))
        assertEquals(0, QueueRules.clampStart(-4, 2))
    }

    @Test
    fun playNextInsertsAfterCurrent() {
        assertEquals(2, QueueRules.playNextIndex(1, 3))
        assertEquals(3, QueueRules.playNextIndex(2, 3)) // dernier titre : à la fin
    }

    @Test
    fun playNextTwicePutsLatestFirst() {
        // Simulation sur une liste : t0 (courant), t1 ; « lire ensuite » a puis b.
        val q = mutableListOf("t0", "t1")
        q.add(QueueRules.playNextIndex(0, q.size), "a")
        q.add(QueueRules.playNextIndex(0, q.size), "b")
        assertEquals(listOf("t0", "b", "a", "t1"), q)
    }

    @Test
    fun playNextOnEmptyQueueStartsAtZero() {
        assertEquals(0, QueueRules.playNextIndex(null, 0))
        assertEquals(0, QueueRules.playNextIndex(-1, 0))
    }

    @Test
    fun indexAfterMoveFollowsCurrent() {
        assertEquals(4, QueueRules.indexAfterMove(current = 2, from = 2, to = 4)) // le courant bouge
        assertEquals(1, QueueRules.indexAfterMove(current = 2, from = 0, to = 3)) // avant → après
        assertEquals(3, QueueRules.indexAfterMove(current = 2, from = 4, to = 0)) // après → avant
        assertEquals(2, QueueRules.indexAfterMove(current = 2, from = 3, to = 4)) // sans effet
    }

    // ------------------------------------------------------------ radio automatique

    @Test
    fun radioOnlyWhenLastTrackPlays() {
        assertFalse(QueueRules.shouldExtendWithRadio(0, 0))
        assertFalse(QueueRules.shouldExtendWithRadio(0, 3))
        assertTrue(QueueRules.shouldExtendWithRadio(2, 3))
        assertTrue(QueueRules.shouldExtendWithRadio(0, 1))
    }

    @Test
    fun freshRadioSkipsQueuedAndDuplicateTracks() {
        val fresh = QueueRules.freshRadioTracks(listOf("a", "b"), listOf("b", "c", "a", "d", "c")) { it }
        assertEquals(listOf("c", "d"), fresh)
        assertTrue(QueueRules.freshRadioTracks(listOf("a"), listOf("a")) { it }.isEmpty())
    }
}
