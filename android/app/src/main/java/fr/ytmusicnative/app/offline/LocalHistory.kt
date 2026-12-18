package fr.ytmusicnative.app.offline

import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer

/** Écoute de l'historique local (horodatage du début, ms). */
@Serializable
data class HistoryEntry(val track: TrackJson, val playedAtMs: Long)

/**
 * Règles de l'historique local (pures, comme `native/src/integrations/history.rs`) : plus
 * récent en tête, un même titre consécutif est fusionné, 500 entrées au plus.
 */
object HistoryRules {
    const val MAX_ENTRIES = 500

    fun push(entries: List<HistoryEntry>, entry: HistoryEntry): List<HistoryEntry> {
        val rest = if (entries.firstOrNull()?.track?.videoId == entry.track.videoId) entries.drop(1) else entries
        return (listOf(entry) + rest).take(MAX_ENTRIES)
    }
}

/**
 * Historique local (`files/history.json`), alimenté par les événements `Listened` (10 s
 * réellement écoutées) : fonctionne sans compte et hors ligne.
 */
class LocalHistoryStore(private val file: File) {
    private val lock = Any()
    private val _entries = MutableStateFlow(load())

    val entries: StateFlow<List<HistoryEntry>> = _entries.asStateFlow()

    private fun load(): List<HistoryEntry> = file.readTextOrNull()?.let {
        runCatching { AppJson.decodeFromString(ListSerializer(HistoryEntry.serializer()), it) }.getOrNull()
    }.orEmpty().take(HistoryRules.MAX_ENTRIES)

    fun add(entry: HistoryEntry) = synchronized(lock) {
        _entries.value = HistoryRules.push(_entries.value, entry)
        save()
    }

    fun clear() = synchronized(lock) {
        _entries.value = emptyList()
        save()
    }

    private fun save() {
        runCatching {
            file.writeTextAtomically(AppJson.encodeToString(ListSerializer(HistoryEntry.serializer()), _entries.value))
        }
    }
}
