package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.lyrics.LinePlace
import fr.ytmusicnative.app.ui.lyrics.LyricsLogic
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LyricsLogicTest {
    private val starts = listOf<Long?>(1_000, 5_000, 9_000, 12_000)

    @Test
    fun noLineBeforeTheFirst() {
        assertNull(LyricsLogic.currentIndex(starts, synced = true, positionMs = 0))
        assertNull(LyricsLogic.currentIndex(starts, synced = true, positionMs = 999))
    }

    @Test
    fun lineStartsExactlyAtItsTime() {
        assertEquals(0, LyricsLogic.currentIndex(starts, true, 1_000))
        assertEquals(0, LyricsLogic.currentIndex(starts, true, 4_999))
        assertEquals(1, LyricsLogic.currentIndex(starts, true, 5_000))
        assertEquals(2, LyricsLogic.currentIndex(starts, true, 11_000))
    }

    @Test
    fun lastLineStaysCurrentAfterTheEnd() {
        assertEquals(3, LyricsLogic.currentIndex(starts, true, 600_000))
    }

    @Test
    fun unsyncedHasNoCurrentLine() {
        assertNull(LyricsLogic.currentIndex(starts, synced = false, positionMs = 6_000))
        assertNull(LyricsLogic.currentIndex(listOf(null, null), synced = false, positionMs = 6_000))
    }

    @Test
    fun lineWithoutTimeStopsTheSearch() {
        // Comme le cœur : seules les lignes de tête datées comptent.
        assertEquals(0, LyricsLogic.currentIndex(listOf(1_000, null, 3_000), true, 5_000))
    }

    @Test
    fun emptyLyrics() {
        assertNull(LyricsLogic.currentIndex(emptyList(), true, 5_000))
    }

    @Test
    fun places() {
        assertEquals(LinePlace.Past, LyricsLogic.place(0, 2, true))
        assertEquals(LinePlace.Current, LyricsLogic.place(2, 2, true))
        assertEquals(LinePlace.Upcoming, LyricsLogic.place(3, 2, true))
        assertEquals(LinePlace.Upcoming, LyricsLogic.place(0, null, true))
        assertEquals(LinePlace.Unsynced, LyricsLogic.place(0, null, false))
    }

    @Test
    fun manualPause() {
        assertEquals(0, LyricsLogic.manualPauseLeft(10_000, 0))
        assertEquals(0, LyricsLogic.manualPauseLeft(10_000, 9_000))
        assertEquals(2_500, LyricsLogic.manualPauseLeft(10_000, 12_500))
    }

    @Test
    fun pastedLinkKeepsTheAddress() {
        assertEquals("https://genius.com/Artist-song-lyrics", LyricsLogic.pastedLink("  https://genius.com/Artist-song-lyrics \n"))
        assertEquals(
            "https://genius.com/Artist-song-lyrics",
            LyricsLogic.pastedLink("Regarde ça https://genius.com/Artist-song-lyrics trop bien"),
        )
        assertEquals("genius.com/Artist-song-lyrics", LyricsLogic.pastedLink("genius.com/Artist-song-lyrics"))
        assertEquals("pas un lien", LyricsLogic.pastedLink(" pas un lien "))
    }
}
