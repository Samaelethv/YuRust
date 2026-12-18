package fr.ytmusicnative.app.player

import android.content.Context
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSourceException
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.datasource.TransferListener
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.util.userMessage
import java.io.IOException
import uniffi.ytm_mobile.StreamInfo

/** Résout le flux d'un titre (`forceRefresh` : URL expirée, ignorer le cache). Bloquant. */
fun interface StreamResolver {
    fun resolve(videoId: String, forceRefresh: Boolean): StreamInfo
}

/** Résolution par le cœur Rust (`YtmCore.streamInfo`) avec cache jusqu'à expiration. */
class CoreStreamResolver(private val graph: AppGraph) : StreamResolver {
    override fun resolve(videoId: String, forceRefresh: Boolean): StreamInfo {
        if (forceRefresh) graph.streamCache.invalidate(videoId) else graph.streamCache.get(videoId)?.let { return it }
        val info = try {
            graph.core.value.streamInfo(videoId)
        } catch (e: Exception) {
            throw IOException("flux introuvable : ${e.userMessage()}", e)
        }
        graph.streamCache.put(videoId, info)
        return info
    }
}

/**
 * Flux YouTube d'un titre `ytm://video/<id>`, résolu paresseusement à l'ouverture et lu par
 * plages de [ChunkPlan.BLOCK_SIZE] (jamais de requête sans plage : YouTube bride le débit).
 * HTTP 403/410 (URL expirée) : nouvelle résolution puis la plage est redemandée. Serveur qui
 * ignore `Range` (HTTP 200) : passage au paramètre `&range=`. Comme `native/src/player/http.rs`.
 */
@OptIn(UnstableApi::class)
class YtmStreamDataSource(
    private val httpFactory: HttpDataSource.Factory,
    private val resolver: StreamResolver,
) : BaseDataSource(/* isNetwork = */ true) {
    private var dataSpec: DataSpec? = null
    private var videoId = ""
    private var url = ""
    private var contentLength = 0L
    private var position = 0L
    private var end = 0L
    private var chunk: HttpDataSource? = null
    private var chunkRemaining = 0L
    private var queryRange = false
    private var opened = false

    override fun open(dataSpec: DataSpec): Long {
        this.dataSpec = dataSpec
        transferInitializing(dataSpec)
        videoId = MediaUris.videoId(dataSpec.uri.toString())
            ?: throw DataSourceException(PlaybackException.ERROR_CODE_IO_UNSPECIFIED)
        applyInfo(resolver.resolve(videoId, false))
        if (dataSpec.position > contentLength) {
            throw DataSourceException(PlaybackException.ERROR_CODE_IO_READ_POSITION_OUT_OF_RANGE)
        }
        position = dataSpec.position
        end = if (dataSpec.length == C.LENGTH_UNSET.toLong()) {
            contentLength
        } else {
            minOf(contentLength, position + dataSpec.length)
        }
        queryRange = false
        opened = true
        transferStarted(dataSpec)
        return end - position
    }

    private fun applyInfo(info: StreamInfo) {
        if (info.contentLength <= 0) throw IOException("taille du flux inconnue")
        url = info.url
        // Une nouvelle résolution garde la taille d'origine (même format audio attendu).
        if (contentLength == 0L) contentLength = info.contentLength
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        var shortReads = 0
        while (true) {
            if (position >= end) return C.RESULT_END_OF_INPUT
            if (chunk == null || chunkRemaining <= 0) openChunk()
            val want = minOf(length.toLong(), chunkRemaining).toInt()
            val n = try {
                chunk!!.read(buffer, offset, want)
            } catch (e: IOException) {
                closeChunk()
                throw e
            }
            if (n == C.RESULT_END_OF_INPUT) {
                // Plage plus courte qu'annoncé : on redemande la suite.
                closeChunk()
                if (++shortReads > 3) throw IOException("flux audio interrompu")
                continue
            }
            position += n
            chunkRemaining -= n
            bytesTransferred(n)
            if (chunkRemaining <= 0) closeChunk()
            return n
        }
    }

    private fun openChunk() {
        var refreshed = false
        while (true) {
            val len = ChunkPlan.nextLength(position, end)
            val spec = if (queryRange) {
                DataSpec.Builder().setUri(ChunkPlan.withQueryRange(url, position, position + len - 1)).build()
            } else {
                DataSpec.Builder().setUri(url).setPosition(position).setLength(len).build()
            }
            val ds = httpFactory.createDataSource()
            try {
                ds.open(spec)
                if (!queryRange && ds.responseCode == 200 && (position > 0 || len < contentLength)) {
                    // Le serveur ignore l'en-tête Range : on passe par &range=.
                    ds.close()
                    queryRange = true
                    continue
                }
                chunk = ds
                chunkRemaining = len
                return
            } catch (e: HttpDataSource.InvalidResponseCodeException) {
                ds.close()
                if ((e.responseCode == 403 || e.responseCode == 410) && !refreshed) {
                    refreshed = true
                    applyInfo(resolver.resolve(videoId, true))
                    continue
                }
                throw e
            } catch (e: IOException) {
                ds.close()
                throw e
            }
        }
    }

    private fun closeChunk() {
        val c = chunk ?: return
        chunk = null
        chunkRemaining = 0
        try {
            c.close()
        } catch (_: IOException) {
        }
    }

    override fun getUri(): Uri? = dataSpec?.uri

    override fun close() {
        closeChunk()
        contentLength = 0
        if (opened) {
            opened = false
            transferEnded()
        }
        dataSpec = null
    }
}

/**
 * Aiguillage selon le schéma : `ytm://` → [YtmStreamDataSource], le reste (`file://`,
 * `content://`, `https://`) → `DefaultDataSource`.
 */
@OptIn(UnstableApi::class)
private class RoutingDataSource(
    private val ytm: DataSource,
    private val other: DataSource,
) : DataSource {
    private var active: DataSource? = null

    override fun addTransferListener(transferListener: TransferListener) {
        ytm.addTransferListener(transferListener)
        other.addTransferListener(transferListener)
    }

    override fun open(dataSpec: DataSpec): Long {
        val ds = if (dataSpec.uri.scheme == MediaUris.SCHEME) ytm else other
        active = ds
        return ds.open(dataSpec)
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int =
        checkNotNull(active).read(buffer, offset, length)

    override fun getUri(): Uri? = active?.uri

    override fun getResponseHeaders(): Map<String, List<String>> = active?.responseHeaders ?: emptyMap()

    override fun close() {
        try {
            active?.close()
        } finally {
            active = null
        }
    }
}

/**
 * Fabrique des sources du lecteur : `ResolvingDataSource` remplace d'abord `ytm://video/<id>`
 * par la copie locale si [LocalMediaResolver] en connaît une, puis l'aiguillage lit le fichier
 * ou le flux YouTube.
 */
@OptIn(UnstableApi::class)
class YtmDataSourceFactory(private val context: Context, private val graph: AppGraph) : DataSource.Factory {
    private val http = DefaultHttpDataSource.Factory()
        .setConnectTimeoutMs(10_000)
        .setReadTimeoutMs(30_000)
        .setAllowCrossProtocolRedirects(true)
    private val resolver = CoreStreamResolver(graph)
    private val local = DefaultDataSource.Factory(context)

    override fun createDataSource(): DataSource {
        val routing = RoutingDataSource(YtmStreamDataSource(http, resolver), local.createDataSource())
        return ResolvingDataSource(routing) { spec ->
            val id = MediaUris.videoId(spec.uri.toString())
            val localUri = id?.let {
                try {
                    graph.localMediaResolver.localUri(it)
                } catch (_: Exception) {
                    null
                }
            }
            if (localUri != null) spec.withUri(localUri) else spec
        }
    }
}
