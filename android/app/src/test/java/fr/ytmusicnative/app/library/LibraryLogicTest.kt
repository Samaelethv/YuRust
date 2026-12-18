package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.library.LibraryLogic
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LibraryLogicTest {
    @Test
    fun loadMoreNearTheEnd() {
        assertTrue(LibraryLogic.shouldLoadMore(lastVisibleIndex = 91, totalItems = 100, hasMore = true, loading = false))
        assertFalse(LibraryLogic.shouldLoadMore(lastVisibleIndex = 90, totalItems = 100, hasMore = true, loading = false))
        assertTrue(LibraryLogic.shouldLoadMore(lastVisibleIndex = 99, totalItems = 100, hasMore = true, loading = false))
    }

    @Test
    fun noLoadMoreWithoutContinuationOrWhileLoading() {
        assertFalse(LibraryLogic.shouldLoadMore(99, 100, hasMore = false, loading = false))
        assertFalse(LibraryLogic.shouldLoadMore(99, 100, hasMore = true, loading = true))
        assertFalse(LibraryLogic.shouldLoadMore(0, 0, hasMore = true, loading = false))
    }

    @Test
    fun shortListLoadsMoreAtOnce() {
        assertTrue(LibraryLogic.shouldLoadMore(lastVisibleIndex = 2, totalItems = 5, hasMore = true, loading = false))
    }

    @Test
    fun continuationStopsOnLoopOrEmptyPage() {
        assertEquals("B", LibraryLogic.nextContinuation("A", "B", pageEmpty = false))
        assertNull(LibraryLogic.nextContinuation("A", null, pageEmpty = false))
        assertNull(LibraryLogic.nextContinuation("A", "A", pageEmpty = false))
        assertNull(LibraryLogic.nextContinuation("A", "B", pageEmpty = true))
        assertNull(LibraryLogic.nextContinuation("A", " ", pageEmpty = false))
    }

    @Test
    fun totals() {
        assertEquals("", LibraryLogic.formatTotal(0))
        assertEquals("moins d'une minute", LibraryLogic.formatTotal(42))
        assertEquals("45 min", LibraryLogic.formatTotal(45 * 60 + 10))
        assertEquals("1 h 05", LibraryLogic.formatTotal(65 * 60))
    }

    @Test
    fun summaries() {
        assertEquals("1 titre · 3 min", LibraryLogic.tracksSummary(1, listOf(200)))
        assertEquals("3 titres · 7 min", LibraryLogic.tracksSummary(3, listOf(200, null, 250)))
        assertEquals("2 titres", LibraryLogic.tracksSummary(2, listOf(null, null)))
        assertEquals("Plus de 100 titres", LibraryLogic.tracksSummary(100, List(100) { 200 }, more = true))
    }

    @Test
    fun likedSongsFirst() {
        val made = LibraryLogic.likedFirst(listOf("PL1", "PL2"), { it }) { "LM" }
        assertEquals(listOf("LM", "PL1", "PL2"), made)
        val moved = LibraryLogic.likedFirst(listOf("PL1", "LM", "PL2"), { it }) { error("déjà présente") }
        assertEquals(listOf("LM", "PL1", "PL2"), moved)
    }
}
