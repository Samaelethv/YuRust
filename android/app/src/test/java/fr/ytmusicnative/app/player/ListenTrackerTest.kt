package fr.ytmusicnative.app.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ListenTrackerTest {
    private fun ListenTracker.playTo(fromSecs: Int, toSecs: Int): List<ListenTracker.Step> =
        (fromSecs + 1..toSecs).flatMap { progress(it.toDouble()) }

    @Test
    fun listenedAfterTenSecondsThenPingEveryThirty() {
        val t = ListenTracker().apply { start(0.0) }
        val steps = t.playTo(0, 75)
        assertEquals(
            listOf(
                ListenTracker.Step.Listened,
                ListenTracker.Step.Watchtime(10.0),
                ListenTracker.Step.Watchtime(40.0),
                ListenTracker.Step.Watchtime(70.0),
            ),
            steps,
        )
        assertTrue(t.end())
    }

    @Test
    fun seeksDoNotCountAsListening() {
        val t = ListenTracker().apply { start(0.0) }
        assertTrue(t.playTo(0, 5).isEmpty())
        // Saut à 120 s : l'écart n'est pas compté.
        assertTrue(t.progress(120.0).isEmpty())
        assertEquals(5.0, t.playedSecs, 0.001)
        // 5 s de plus : 10 s écoutées au total.
        val steps = t.playTo(120, 125)
        assertEquals(ListenTracker.Step.Listened, steps.first())
    }

    @Test
    fun explicitSeekResetsReference() {
        val t = ListenTracker().apply { start(0.0) }
        t.playTo(0, 4)
        t.seeked(60.0)
        assertTrue(t.progress(61.0).isEmpty())
        assertEquals(5.0, t.playedSecs, 0.001)
    }

    @Test
    fun backwardsJumpIsIgnored() {
        val t = ListenTracker().apply { start(30.0) }
        t.progress(31.0)
        t.progress(2.0) // retour au début
        assertEquals(1.0, t.playedSecs, 0.001)
    }

    @Test
    fun shortListenIsNotReported() {
        val t = ListenTracker().apply { start(0.0) }
        t.playTo(0, 9)
        assertFalse(t.hasListened)
        assertFalse(t.end())
    }

    @Test
    fun nothingBeforeStartOrAfterEnd() {
        val t = ListenTracker()
        assertTrue(t.progress(50.0).isEmpty())
        t.start(0.0)
        t.playTo(0, 12)
        t.end()
        assertTrue(t.playTo(12, 60).isEmpty())
    }
}
