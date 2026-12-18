package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.library.DownloadAllLogic
import fr.ytmusicnative.app.ui.library.DownloadAllState
import org.junit.Assert.assertEquals
import org.junit.Test

class DownloadAllLogicTest {
    @Test
    fun startWhenNothingDownloaded() {
        assertEquals(DownloadAllState.Start, DownloadAllLogic.state(listOf("a", "b"), emptySet(), emptySet()))
    }

    @Test
    fun progressCountsDownloadedTracks() {
        assertEquals(
            DownloadAllState.InProgress(1, 3),
            DownloadAllLogic.state(listOf("a", "b", "c", "a"), setOf("a"), setOf("b")),
        )
    }

    @Test
    fun doneWhenAllDownloaded() {
        assertEquals(DownloadAllState.Done, DownloadAllLogic.state(listOf("a", "b"), setOf("a", "b", "z"), emptySet()))
    }

    @Test
    fun partialWithoutActiveDownloadsCanStartAgain() {
        assertEquals(DownloadAllState.Start, DownloadAllLogic.state(listOf("a", "b"), setOf("a"), emptySet()))
    }
}
