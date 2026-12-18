package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.theme.AmbientLogic
import org.junit.Assert.assertTrue
import org.junit.Test

class AmbientLogicTest {
    private fun fill(n: Int, r: Int, g: Int, b: Int) = IntArray(n * 3) { i -> when (i % 3) { 0 -> r; 1 -> g; else -> b } }

    @Test
    fun saturatedColorKeepsItsHueAndStaysDark() {
        val (r, g, b) = AmbientLogic.ambient(fill(64, 220, 30, 30))
        assertTrue("rouge dominant", r > g * 3 && r > b * 3)
        assertTrue("sombre", r <= 130)
    }

    @Test
    fun grayCoverGivesDarkBackground() {
        val (r, _, _) = AmbientLogic.ambient(fill(64, 200, 200, 200))
        assertTrue("pochette grise : fond sombre ($r)", r <= 70)
    }

    @Test
    fun saturatedPixelsBeatGrayOnes() {
        val (r, g, b) = AmbientLogic.ambient(fill(60, 128, 128, 128) + fill(60, 20, 60, 230))
        assertTrue(b > r && b > g)
    }
}
