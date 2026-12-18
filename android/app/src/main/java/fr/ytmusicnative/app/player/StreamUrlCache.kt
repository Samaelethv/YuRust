package fr.ytmusicnative.app.player

import java.util.concurrent.ConcurrentHashMap

/**
 * Cache des flux résolus (`YtmCore.streamInfo`), par `videoId`. Une entrée est réutilisée tant
 * qu'il lui reste plus de [marginSecs] avant expiration ; au-delà, ou après un HTTP 403/410
 * ([invalidate]), le flux est résolu de nouveau. Logique pure (horloge injectée).
 */
class StreamUrlCache<V : Any>(
    private val expiresAtSecs: (V) -> Long,
    private val nowSecs: () -> Long = { System.currentTimeMillis() / 1000 },
    private val marginSecs: Long = 60,
    private val maxEntries: Int = 32,
) {
    private val map = ConcurrentHashMap<String, V>()

    /** Entrée encore valide, ou `null`. */
    fun get(videoId: String): V? {
        val v = map[videoId] ?: return null
        val left = expiresAtSecs(v) - nowSecs()
        if (left <= marginSecs) {
            map.remove(videoId, v)
            return null
        }
        return v
    }

    fun put(videoId: String, value: V) {
        if (map.size >= maxEntries) {
            // Purge simple : d'abord les entrées expirées, sinon tout (rare : 32 titres distincts).
            val now = nowSecs()
            map.entries.removeIf { expiresAtSecs(it.value) - now <= marginSecs }
            if (map.size >= maxEntries) map.clear()
        }
        map[videoId] = value
    }

    fun invalidate(videoId: String) {
        map.remove(videoId)
    }

    fun clear() = map.clear()
}
