package fr.ytmusicnative.app.offline

import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import uniffi.ytm_mobile.Lyrics
import uniffi.ytm_mobile.Thumbnail
import uniffi.ytm_mobile.Track

/** Un titre téléchargé (entrée de l'index `downloads.json`). */
@Serializable
data class DownloadedEntry(
    val track: TrackJson,
    /** Nom du fichier audio dans le dossier des téléchargements. */
    val file: String,
    val sizeBytes: Long,
    val downloadedAtMs: Long,
    val hasCover: Boolean = false,
    val hasLyrics: Boolean = false,
)

/** Titre téléchargé vu par l'interface : pochette locale si elle existe. */
data class DownloadedTrack(val track: Track, val sizeBytes: Long, val downloadedAtMs: Long)

/**
 * Dossier des téléchargements (`files/downloads/`, stockage privé de l'application) : par titre
 * `<videoId>.<m4a|webm>` (audio), `<videoId>.jpg` (pochette), `<videoId>.lyrics.json`
 * (paroles), et l'index `downloads.json`. Un téléchargement s'écrit dans `<videoId>.part` puis
 * est validé par [commit]. Sûr entre threads. Sans dépendance Android (testable sur la JVM).
 */
class DownloadStore(val dir: File) {
    private val indexFile = File(dir, "downloads.json")
    private val lock = Any()
    private val entries = LinkedHashMap<String, DownloadedEntry>()
    private val _items = MutableStateFlow<List<DownloadedTrack>>(emptyList())

    /** Titres téléchargés, les plus récents d'abord. */
    val items: StateFlow<List<DownloadedTrack>> = _items.asStateFlow()

    init {
        dir.mkdirs()
        load()
        cleanupParts()
    }

    private fun load() {
        val list = indexFile.readTextOrNull()?.let {
            runCatching { AppJson.decodeFromString(ListSerializer(DownloadedEntry.serializer()), it) }.getOrNull()
        }.orEmpty()
        synchronized(lock) {
            for (e in list) {
                // Fichier audio disparu (nettoyage du système, restauration…) : entrée ignorée.
                if (isSafeId(e.track.videoId) && File(dir, e.file).isFile) entries[e.track.videoId] = e
            }
            publish()
        }
    }

    /** `.part` laissés par un téléchargement interrompu (processus tué). */
    private fun cleanupParts() {
        dir.listFiles { f -> f.name.endsWith(".part") }?.forEach { it.delete() }
    }

    private fun publish() {
        _items.value = entries.values.sortedByDescending { it.downloadedAtMs }.map { it.toDownloaded() }
    }

    private fun saveIndex() {
        indexFile.writeTextAtomically(
            AppJson.encodeToString(ListSerializer(DownloadedEntry.serializer()), entries.values.toList()),
        )
    }

    private fun DownloadedEntry.toDownloaded(): DownloadedTrack {
        var t = track.toTrack()
        if (hasCover) {
            val cover = coverFile(t.videoId)
            t = t.copy(thumbnails = listOf(Thumbnail(cover.toURI().toString(), COVER_SIZE, COVER_SIZE)) + t.thumbnails)
        }
        return DownloadedTrack(t, sizeBytes, downloadedAtMs)
    }

    fun isDownloaded(videoId: String): Boolean = synchronized(lock) { entries.containsKey(videoId) }

    /** Fichier audio d'un titre téléchargé (appelé par le lecteur : rapide, sans E/S). */
    fun audioFile(videoId: String): File? {
        val e = synchronized(lock) { entries[videoId] } ?: return null
        return File(dir, e.file)
    }

    fun coverFile(videoId: String) = File(dir, "$videoId.jpg")

    fun lyricsFile(videoId: String) = File(dir, "$videoId.lyrics.json")

    /** Fichier temporaire d'un téléchargement en cours (`null` : identifiant refusé). */
    fun partFile(videoId: String): File? = if (isSafeId(videoId)) File(dir, "$videoId.part") else null

    /** Paroles enregistrées d'un titre téléchargé. */
    fun lyrics(videoId: String): Lyrics? {
        if (!isSafeId(videoId)) return null
        val text = lyricsFile(videoId).readTextOrNull() ?: return null
        return runCatching { AppJson.decodeFromString(LyricsJson.serializer(), text).toLyrics() }.getOrNull()
    }

    /**
     * Valide un téléchargement : `.part` renommé en fichier audio, pochette et paroles écrites,
     * index mis à jour.
     */
    fun commit(track: Track, part: File, extension: String, cover: ByteArray?, lyrics: Lyrics?, nowMs: Long) {
        val id = track.videoId
        require(isSafeId(id)) { "identifiant de titre invalide" }
        val name = "$id.$extension"
        val target = File(dir, name)
        target.delete()
        check(part.renameTo(target)) { "fichier audio non enregistré" }
        val hasCover = cover != null && runCatching { coverFile(id).writeAtomically(cover) }.isSuccess
        val hasLyrics = lyrics != null && runCatching {
            lyricsFile(id).writeTextAtomically(AppJson.encodeToString(LyricsJson.serializer(), LyricsJson.of(lyrics)))
        }.isSuccess
        synchronized(lock) {
            entries[id]?.takeIf { it.file != name }?.let { File(dir, it.file).delete() }
            entries[id] = DownloadedEntry(TrackJson.of(track), name, target.length(), nowMs, hasCover, hasLyrics)
            saveIndex()
            publish()
        }
    }

    /** Supprime un titre téléchargé (audio, pochette, paroles). */
    fun remove(videoId: String) {
        synchronized(lock) {
            val e = entries.remove(videoId) ?: return
            File(dir, e.file).delete()
            coverFile(videoId).delete()
            lyricsFile(videoId).delete()
            saveIndex()
            publish()
        }
    }

    /** Taille totale des fichiers audio. */
    fun totalSize(): Long = synchronized(lock) { entries.values.sumOf { it.sizeBytes } }

    companion object {
        const val COVER_SIZE = 1080

        private val SAFE_ID = Regex("^[A-Za-z0-9_-]{1,64}$")

        /** Identifiant utilisable comme nom de fichier (pas de `/`, `..`, etc.). */
        fun isSafeId(id: String): Boolean = SAFE_ID.matches(id)

        /** Extension du fichier audio selon le type MIME du flux. */
        fun extensionFor(mime: String): String =
            if (mime.substringBefore(';').trim().equals("audio/webm", ignoreCase = true)) "webm" else "m4a"
    }
}

/** Taille lisible : « 3,4 Mo », « 1,2 Go ». */
fun formatBytes(bytes: Long): String {
    if (bytes < 1024) return "$bytes o"
    val units = listOf("Ko", "Mo", "Go", "To")
    var v = bytes / 1024.0
    var i = 0
    while (v >= 1024 && i < units.lastIndex) {
        v /= 1024
        i++
    }
    return String.format(java.util.Locale.FRANCE, "%.1f %s", v, units[i])
}
