package fr.ytmusicnative.app.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.ytm_mobile.ArtistRef
import uniffi.ytm_mobile.LikeStatus
import uniffi.ytm_mobile.Thumbnail
import uniffi.ytm_mobile.Track

class MediaUrisTest {
    @Test
    fun roundTripVideoId() {
        val uri = MediaUris.forVideo("dQw4w9WgXcQ")
        assertEquals("ytm://video/dQw4w9WgXcQ", uri)
        assertEquals("dQw4w9WgXcQ", MediaUris.videoId(uri))
    }

    @Test
    fun otherUrisAreNotVideos() {
        assertNull(MediaUris.videoId("file:///data/x.m4a"))
        assertNull(MediaUris.videoId("ytm://video/"))
        assertNull(MediaUris.videoId(null))
    }

    @Test
    fun chunksAreBoundedByBlockAndEnd() {
        val b = ChunkPlan.BLOCK_SIZE
        assertEquals(b, ChunkPlan.nextLength(0, 10 * b))
        assertEquals(100L, ChunkPlan.nextLength(10 * b - 100, 10 * b))
        assertEquals(0L, ChunkPlan.nextLength(10 * b, 10 * b))
        assertEquals(0L, ChunkPlan.nextLength(10 * b + 5, 10 * b))
    }

    @Test
    fun queryRangeAppendsParameter() {
        assertEquals("http://a/b?x=1&range=0-9", ChunkPlan.withQueryRange("http://a/b?x=1", 0, 9))
        assertEquals("http://a/b?range=5-9", ChunkPlan.withQueryRange("http://a/b", 5, 9))
    }

    private val thumbs = listOf(Thumbnail("s", 60, 60), Thumbnail("m", 226, 226), Thumbnail("l", 544, 544))

    @Test
    fun bestThumbnailIsSmallestLargeEnough() {
        assertEquals("m", TrackMedia.bestThumbnailUrl(thumbs, 200))
        assertEquals("l", TrackMedia.bestThumbnailUrl(thumbs, 544))
        assertEquals("l", TrackMedia.bestThumbnailUrl(thumbs, 1200)) // à défaut, la plus grande
        assertNull(TrackMedia.bestThumbnailUrl(emptyList(), 100))
    }

    @Test
    fun artistLineJoinsNames() {
        val t = Track(
            "id", "Titre", listOf(ArtistRef("A", null), ArtistRef("B", "UC1")), null, 200, thumbs,
            LikeStatus.INDIFFERENT, null,
        )
        assertEquals("A, B", TrackMedia.artistLine(t))
    }

    @Test
    fun smallGoogleArtworkIsUpscaled() {
        val base = "https://lh3.googleusercontent.com/abc"
        val thumbs = listOf(Thumbnail("$base=w60-h60-l90-rj", 60, 60), Thumbnail("$base=w120-h120-l90-rj", 120, 120))
        assertEquals("$base=w1080-h1080-l90-rj", TrackMedia.bestThumbnailUrl(thumbs, 1080))
        assertEquals("$base=w1200-h1200-l90-rj", TrackMedia.bestThumbnailUrl(thumbs, 4000))
        assertEquals("$base=w120-h120-l90-rj", TrackMedia.bestThumbnailUrl(thumbs, 100))
        assertEquals("https://yt3.ggpht.com/x=s1080-c-k", TrackMedia.resized("https://yt3.ggpht.com/x=s88-c-k", 1080))
        assertEquals("https://i.ytimg.com/vi/id/hqdefault.jpg", TrackMedia.resized("https://i.ytimg.com/vi/id/hqdefault.jpg", 1080))
        assertEquals("file:/data/c.jpg", TrackMedia.resized("file:/data/c.jpg", 1080))
    }
}
