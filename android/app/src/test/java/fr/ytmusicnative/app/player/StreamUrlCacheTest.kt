package fr.ytmusicnative.app.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StreamUrlCacheTest {
    private data class Info(val url: String, val expiresAt: Long)

    private var now = 1_000L

    private fun cache(max: Int = 32) =
        StreamUrlCache<Info>({ it.expiresAt }, { now }, marginSecs = 60, maxEntries = max)

    @Test
    fun reusesUntilMarginBeforeExpiry() {
        val c = cache()
        c.put("a", Info("u1", expiresAt = 2_000))
        assertEquals("u1", c.get("a")?.url)
        now = 1_939
        assertEquals("u1", c.get("a")?.url)
        now = 1_940 // 60 s avant expiration : on résout de nouveau
        assertNull(c.get("a"))
    }

    @Test
    fun invalidateForcesResolution() {
        val c = cache()
        c.put("a", Info("u1", 5_000))
        c.invalidate("a")
        assertNull(c.get("a"))
    }

    @Test
    fun alreadyExpiredEntryIsNeverServed() {
        val c = cache()
        c.put("a", Info("u1", 900))
        assertNull(c.get("a"))
    }

    @Test
    fun capacityPurgesExpiredFirst() {
        val c = cache(max = 2)
        c.put("old", Info("u0", 1_010)) // dans la marge : périmé
        c.put("b", Info("u1", 9_000))
        c.put("c", Info("u2", 9_000))
        assertEquals("u1", c.get("b")?.url)
        assertEquals("u2", c.get("c")?.url)
        assertNull(c.get("old"))
    }
}
