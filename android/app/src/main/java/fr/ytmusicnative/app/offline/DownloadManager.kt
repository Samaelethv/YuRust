package fr.ytmusicnative.app.offline

import android.content.Context
import android.net.Uri
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.work.Constraints
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.player.CoreStreamResolver
import fr.ytmusicnative.app.player.MediaUris
import fr.ytmusicnative.app.player.TrackMedia
import fr.ytmusicnative.app.player.YtmStreamDataSource
import fr.ytmusicnative.app.util.userMessage
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.builtins.ListSerializer
import uniffi.ytm_mobile.Track

/**
 * Téléchargements : file ([DownloadQueue]) persistée dans `download_queue.json`, exécutée par
 * [DownloadWorker] (WorkManager, au premier plan : continue écran éteint et application
 * fermée, Wi-Fi ou données mobiles). Deux titres à la fois ; le flux est lu par plages comme
 * pendant la lecture ([YtmStreamDataSource] : nouvelle résolution si l'URL expire), puis
 * pochette et paroles sont enregistrées. Jamais d'URL de flux dans les journaux.
 */
class DownloadManager(
    private val context: Context,
    private val graph: AppGraph,
    val store: DownloadStore,
    private val network: NetworkMonitor,
) {
    private val lock = Any()
    private val queue = DownloadQueue()
    private val queueFile = File(store.dir, "download_queue.json")
    private val _active = MutableStateFlow<List<ActiveDownload>>(emptyList())

    /** Téléchargements en cours, en file et en échec (pour l'écran Téléchargements). */
    val active: StateFlow<List<ActiveDownload>> = _active.asStateFlow()

    init {
        // Reprise après redémarrage du processus : les titres non terminés repartent.
        val saved = queueFile.readTextOrNull()?.let {
            runCatching { AppJson.decodeFromString(ListSerializer(TrackJson.serializer()), it) }.getOrNull()
        }.orEmpty()
        if (saved.isNotEmpty()) enqueue(saved.map { it.toTrack() })
    }

    fun enqueue(tracks: List<Track>) {
        if (tracks.isEmpty()) return
        val added = synchronized(lock) {
            queue.enqueue(tracks, store::isDownloaded).also { if (it > 0) changed() }
        }
        if (added > 0) schedule()
    }

    fun cancel(videoId: String) = synchronized(lock) {
        queue.cancel(videoId)
        changed()
    }

    /** Annule s'il est en cours et supprime les fichiers s'il est téléchargé. */
    fun delete(videoId: String) {
        cancel(videoId)
        store.remove(videoId)
    }

    fun retryFailed() {
        val failed = _active.value.filter { it.state is JobState.Failed }.map { it.track }
        enqueue(failed)
    }

    fun pendingCount(): Int = synchronized(lock) { queue.pendingCount() }

    /** À appeler sous verrou : publie l'état et enregistre la file. */
    private fun changed() {
        _active.value = queue.snapshot()
        val pending = queue.pendingTracks().map { TrackJson.of(it) }
        runCatching {
            if (pending.isEmpty()) queueFile.delete()
            else queueFile.writeTextAtomically(AppJson.encodeToString(ListSerializer(TrackJson.serializer()), pending))
        }
    }

    /**
     * Programme le travail. APPEND_OR_REPLACE : si un travail tourne déjà, un nouveau passe
     * derrière lui (il trouvera la file vide ou la reprendra), sans course entre « file vide »
     * et « nouveau titre ».
     */
    fun schedule() {
        val request = OneTimeWorkRequestBuilder<DownloadWorker>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(WORK_NAME, ExistingWorkPolicy.APPEND_OR_REPLACE, request)
    }

    /**
     * Exécute la file jusqu'à ce qu'elle soit vide (appelé par [DownloadWorker]). Renvoie
     * `false` si le réseau a été perdu : les titres interrompus restent en file pour la reprise.
     */
    suspend fun runQueue(onProgress: (remaining: Int) -> Unit): Boolean {
        val networkLost = AtomicBoolean(false)
        coroutineScope {
            repeat(MAX_CONCURRENT) {
                launch {
                    while (!networkLost.get()) {
                        val track = synchronized(lock) { queue.takeNext().also { if (it != null) changed() } } ?: break
                        onProgress(pendingCount())
                        if (!downloadOne(track)) networkLost.set(true)
                    }
                }
            }
        }
        onProgress(pendingCount())
        return !networkLost.get()
    }

    /** Un titre ; `false` si interrompu faute de réseau (remis en file). */
    private suspend fun downloadOne(track: Track): Boolean {
        val id = track.videoId
        val part = store.partFile(id)
        try {
            requireNotNull(part) { "identifiant de titre invalide" }
            val ext = withContext(Dispatchers.IO) { fetchAudio(id, part) }
            if (isCancelled(id)) {
                part.delete()
                synchronized(lock) { queue.finished(id); changed() }
                return true
            }
            val cover = withContext(Dispatchers.IO) { fetchCover(track) }
            val lyrics = withContext(Dispatchers.IO) {
                try {
                    graph.core.value.lyrics(track)
                } catch (_: Exception) {
                    null
                }
            }
            if (isCancelled(id)) throw Cancelled()
            withContext(Dispatchers.IO) { store.commit(track, part, ext, cover, lyrics, System.currentTimeMillis()) }
            synchronized(lock) { queue.finished(id); changed() }
            return true
        } catch (e: CancellationException) {
            // Travail arrêté par le système : reprise au prochain lancement.
            part?.delete()
            synchronized(lock) { queue.requeue(id); changed() }
            throw e
        } catch (e: Cancelled) {
            part?.delete()
            synchronized(lock) { queue.finished(id); changed() }
            return true
        } catch (e: Exception) {
            part?.delete()
            if (!network.online.value) {
                synchronized(lock) { queue.requeue(id); changed() }
                return false
            }
            Log.w(TAG, "échec du téléchargement de $id (${e.javaClass.simpleName})")
            synchronized(lock) { queue.failed(id, e.userMessage()); changed() }
            return true
        }
    }

    private fun isCancelled(id: String) = synchronized(lock) { queue.isCancelled(id) }

    private class Cancelled : Exception("téléchargement annulé")

    /** Écrit le flux audio dans `part` ; renvoie l'extension du fichier. Bloquant. */
    @OptIn(UnstableApi::class)
    private suspend fun fetchAudio(id: String, part: File): String {
        val resolver = CoreStreamResolver(graph)
        val info = resolver.resolve(id, false)
        val ext = DownloadStore.extensionFor(info.mime)
        val http = DefaultHttpDataSource.Factory()
            .setConnectTimeoutMs(10_000)
            .setReadTimeoutMs(30_000)
            .setAllowCrossProtocolRedirects(true)
        val buffer = ByteArray(64 * 1024)
        var written = 0L
        var attempts = 0
        var lastReport = 0L
        FileOutputStream(part).use { out ->
            while (true) {
                val ds = YtmStreamDataSource(http, resolver)
                try {
                    val spec = DataSpec.Builder().setUri(Uri.parse(MediaUris.forVideo(id))).setPosition(written).build()
                    val total = written + ds.open(spec)
                    while (true) {
                        currentCoroutineContext().ensureActive()
                        if (isCancelled(id)) throw Cancelled()
                        val n = ds.read(buffer, 0, buffer.size)
                        if (n == C.RESULT_END_OF_INPUT) break
                        out.write(buffer, 0, n)
                        written += n
                        attempts = 0
                        val now = System.currentTimeMillis()
                        if (now - lastReport > 300) {
                            lastReport = now
                            synchronized(lock) { queue.progress(id, written, total); _active.value = queue.snapshot() }
                        }
                    }
                    if (written <= 0) throw IOException("flux audio vide")
                    out.flush()
                    out.fd.sync()
                    return ext
                } catch (e: IOException) {
                    if (++attempts >= 3 || !network.online.value) throw e
                    delay(1000L * attempts)
                } finally {
                    try {
                        ds.close()
                    } catch (_: IOException) {
                    }
                }
            }
        }
        error("inaccessible")
    }

    /** Pochette (8 Mo au plus), `null` si indisponible. Bloquant. */
    private fun fetchCover(track: Track): ByteArray? {
        val url = TrackMedia.bestThumbnailUrl(track.thumbnails, DownloadStore.COVER_SIZE) ?: return null
        if (!url.startsWith("https://") && !url.startsWith("http://")) return null
        return try {
            val conn = URL(url).openConnection() as HttpURLConnection
            conn.connectTimeout = 10_000
            conn.readTimeout = 20_000
            try {
                if (conn.responseCode !in 200..299) return null
                conn.inputStream.use { input ->
                    val bytes = input.readNBytesCompat(MAX_COVER_BYTES + 1)
                    bytes.takeIf { it.isNotEmpty() && it.size <= MAX_COVER_BYTES }
                }
            } finally {
                conn.disconnect()
            }
        } catch (_: Exception) {
            null
        }
    }

    companion object {
        private const val TAG = "Downloads"
        const val WORK_NAME = "ytm-downloads"
        const val MAX_CONCURRENT = 2
        private const val MAX_COVER_BYTES = 8 * 1024 * 1024
    }
}

/** Lit au plus `limit` octets (InputStream.readNBytes n'existe qu'à partir d'Android 13). */
private fun java.io.InputStream.readNBytesCompat(limit: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val buf = ByteArray(16 * 1024)
    while (out.size() < limit) {
        val n = read(buf, 0, minOf(buf.size, limit - out.size()))
        if (n < 0) break
        out.write(buf, 0, n)
    }
    return out.toByteArray()
}
