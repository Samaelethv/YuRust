package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.stats.StatsFormat
import org.junit.Assert.assertEquals
import org.junit.Test

class StatsFormatTest {
    @Test
    fun durationsMatchTheRustCore() {
        assertEquals("0 min", StatsFormat.duration(59))
        assertEquals("42 min", StatsFormat.duration(42 * 60))
        assertEquals("3 h 05", StatsFormat.duration(3 * 3600 + 5 * 60))
    }

    @Test
    fun playsLabel() {
        assertEquals("1 écoute · 3 min", StatsFormat.plays(1, 180))
        assertEquals("12 écoutes · 1 h 00", StatsFormat.plays(12, 3600))
    }

    @Test
    fun axisStepIsRound() {
        assertEquals(60, StatsFormat.niceStep(100))
        assertEquals(1800, StatsFormat.niceStep(4000))
        assertEquals(3600, StatsFormat.niceStep(3 * 3600))
    }
}
