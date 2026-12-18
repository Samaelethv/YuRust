package fr.ytmusicnative.app.player

import android.os.Bundle
import androidx.core.net.toUri
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import uniffi.ytm_mobile.AlbumRef
import uniffi.ytm_mobile.ArtistRef
import uniffi.ytm_mobile.LikeStatus
import uniffi.ytm_mobile.Thumbnail
import uniffi.ytm_mobile.Track

/** Conversion `Track` (cœur Rust) ⇄ `MediaItem` (Media3). */
object TrackMedia {
    /** Largeur visée pour la pochette de la notification / de l'écran verrouillé. */
    const val ARTWORK_WIDTH = 544

    private const val EXTRA_ARTIST_IDS = "ytm.artistIds"
    private const val EXTRA_ARTIST_NAMES = "ytm.artistNames"
    private const val EXTRA_ALBUM_ID = "ytm.albumId"

    fun artistLine(track: Track): String = track.artists.joinToString(", ") { it.name }

    /** Taille maximale demandée aux serveurs d'images de Google. */
    const val MAX_ARTWORK_WIDTH = 1200

    private val SIZE_WH = Regex("""=w\d+-h\d+""")
    private val SIZE_S = Regex("""=s\d+""")

    /**
     * Plus petite miniature d'au moins `minWidth` px. Si aucune n'est assez grande, la plus
     * grande, agrandie côté serveur quand l'adresse le permet (googleusercontent / ggpht :
     * `=w120-h120…` → `=wN-hN…`), car YouTube Music ne propose souvent que 60 et 120 px.
     */
    fun bestThumbnailUrl(thumbnails: List<Thumbnail>, minWidth: Int): String? {
        if (thumbnails.isEmpty()) return null
        val big = thumbnails.filter { it.width >= minWidth }.minByOrNull { it.width }
        if (big != null) return big.url
        val largest = thumbnails.maxBy { it.width }
        return resized(largest.url, minWidth.coerceAtMost(MAX_ARTWORK_WIDTH))
    }

    /** Adresse d'une image Google redimensionnée à `size` px (inchangée sinon). */
    fun resized(url: String, size: Int): String {
        if (!url.startsWith("https://") || size <= 0) return url
        val host = url.substringAfter("https://").substringBefore('/')
        if (!host.endsWith("googleusercontent.com") && !host.endsWith("ggpht.com")) return url
        return when {
            SIZE_WH.containsMatchIn(url) -> SIZE_WH.replaceFirst(url, "=w$size-h$size")
            SIZE_S.containsMatchIn(url) -> SIZE_S.replaceFirst(url, "=s$size")
            else -> url
        }
    }

    fun toMediaItem(track: Track): MediaItem {
        val extras = Bundle().apply {
            putStringArray(EXTRA_ARTIST_NAMES, track.artists.map { it.name }.toTypedArray())
            putStringArray(EXTRA_ARTIST_IDS, track.artists.map { it.browseId.orEmpty() }.toTypedArray())
            track.album?.browseId?.let { putString(EXTRA_ALBUM_ID, it) }
        }
        val meta = MediaMetadata.Builder()
            .setTitle(track.title)
            .setArtist(artistLine(track))
            .setAlbumTitle(track.album?.name)
            .setArtworkUri(bestThumbnailUrl(track.thumbnails, ARTWORK_WIDTH)?.toUri())
            .setDurationMs(track.durationSecs?.let { it * 1000L })
            .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
            .setIsPlayable(true)
            .setIsBrowsable(false)
            .setExtras(extras)
            .build()
        return MediaItem.Builder()
            .setMediaId(track.videoId)
            .setUri(MediaUris.forVideo(track.videoId))
            .setMediaMetadata(meta)
            .build()
    }

    /**
     * Titre d'un `MediaItem` : celui du registre s'il y est (données complètes), sinon
     * reconstruit à partir des métadonnées.
     */
    fun toTrack(item: MediaItem, registry: TrackRegistry?): Track {
        registry?.get(item.mediaId)?.let { return it }
        val m = item.mediaMetadata
        val names = m.extras?.getStringArray(EXTRA_ARTIST_NAMES)
        val ids = m.extras?.getStringArray(EXTRA_ARTIST_IDS)
        val artists = names?.mapIndexed { i, n -> ArtistRef(n, ids?.getOrNull(i)?.takeIf { it.isNotEmpty() }) }
            ?: listOfNotNull(m.artist?.toString()?.let { ArtistRef(it, null) })
        return Track(
            videoId = item.mediaId,
            title = m.title?.toString().orEmpty(),
            artists = artists,
            album = m.albumTitle?.toString()?.let { AlbumRef(it, m.extras?.getString(EXTRA_ALBUM_ID)) },
            durationSecs = m.durationMs?.let { (it / 1000).toInt() },
            thumbnails = listOfNotNull(m.artworkUri?.toString()?.let { Thumbnail(it, ARTWORK_WIDTH, ARTWORK_WIDTH) }),
            likeStatus = LikeStatus.INDIFFERENT,
            notInterested = null,
        )
    }
}

/**
 * Titres complets (artistes avec identifiants, pochettes…) des éléments de la file, par
 * `videoId` : le service et l'interface vivent dans le même processus et le partagent.
 */
class TrackRegistry(private val capacity: Int = 3000) {
    private val map = object : LinkedHashMap<String, Track>(256, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Track>?) = size > capacity
    }

    @Synchronized
    fun get(videoId: String): Track? = map[videoId]

    @Synchronized
    fun remember(tracks: Collection<Track>) {
        for (t in tracks) map[t.videoId] = t
    }

    fun remember(track: Track) = remember(listOf(track))
}
