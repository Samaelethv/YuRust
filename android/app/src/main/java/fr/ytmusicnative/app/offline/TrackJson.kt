package fr.ytmusicnative.app.offline

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import uniffi.ytm_mobile.AlbumRef
import uniffi.ytm_mobile.ArtistRef
import uniffi.ytm_mobile.LikeStatus
import uniffi.ytm_mobile.LyricLine
import uniffi.ytm_mobile.Lyrics
import uniffi.ytm_mobile.Thumbnail
import uniffi.ytm_mobile.Track

/** JSON des fichiers de l'application : tolérant (champs inconnus ignorés), compact. */
internal val AppJson = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
}

/** Forme enregistrable d'un [Track] (les types uniffi ne sont pas sérialisables). */
@Serializable
data class TrackJson(
    val videoId: String,
    val title: String,
    val artists: List<RefJson> = emptyList(),
    val album: RefJson? = null,
    val durationSecs: Int? = null,
    val thumbnails: List<ThumbJson> = emptyList(),
) {
    fun toTrack(): Track = Track(
        videoId = videoId,
        title = title,
        artists = artists.map { ArtistRef(it.name, it.browseId) },
        album = album?.let { AlbumRef(it.name, it.browseId) },
        durationSecs = durationSecs,
        thumbnails = thumbnails.map { Thumbnail(it.url, it.width, it.height) },
        likeStatus = LikeStatus.INDIFFERENT,
        notInterested = null,
    )

    companion object {
        fun of(t: Track) = TrackJson(
            videoId = t.videoId,
            title = t.title,
            artists = t.artists.map { RefJson(it.name, it.browseId) },
            album = t.album?.let { RefJson(it.name, it.browseId) },
            durationSecs = t.durationSecs,
            thumbnails = t.thumbnails.map { ThumbJson(it.url, it.width, it.height) },
        )
    }
}

@Serializable
data class RefJson(val name: String, val browseId: String? = null)

@Serializable
data class ThumbJson(val url: String, val width: Int, val height: Int)

/** Paroles enregistrées avec un titre téléchargé. */
@Serializable
data class LyricsJson(val lines: List<LineJson>, val synced: Boolean, val source: String) {
    fun toLyrics() = Lyrics(lines.map { LyricLine(it.startMs, it.text) }, synced, source)

    companion object {
        fun of(l: Lyrics) = LyricsJson(l.lines.map { LineJson(it.startMs, it.text) }, l.synced, l.source)
    }
}

@Serializable
data class LineJson(val startMs: Long? = null, val text: String)
