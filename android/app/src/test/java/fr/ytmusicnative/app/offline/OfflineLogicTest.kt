package fr.ytmusicnative.app.offline

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.ytm_mobile.AlbumRef
import uniffi.ytm_mobile.ArtistRef
import uniffi.ytm_mobile.LikeStatus
import uniffi.ytm_mobile.LyricLine
import uniffi.ytm_mobile.Lyrics
import uniffi.ytm_mobile.Thumbnail
import uniffi.ytm_mobile.Track

class OfflineLogicTest {
    private fun track(id: String, title: String = "Titre $id", artist: String = "Artiste") = Track(
        videoId = id,
        title = title,
        artists = listOf(ArtistRef(artist, "UC1")),
        album = AlbumRef("Album", "MPRE1"),
        durationSecs = 180,
        thumbnails = listOf(Thumbnail("https://i/x.jpg", 120, 120)),
        likeStatus = LikeStatus.INDIFFERENT,
        notInterested = null,
    )

    // ------------------------------------------------------------ file des téléchargements

    @Test
    fun queueSkipsDownloadedQueuedAndUnsafe() {
        val q = DownloadQueue()
        val added = q.enqueue(listOf(track("a"), track("b"), track("a"), track("../x")), isDownloaded = { it == "b" })
        assertEquals(1, added)
        assertEquals(listOf("a"), q.snapshot().map { it.track.videoId })
        assertEquals(0, q.enqueue(listOf(track("a"))) { false })
    }

    @Test
    fun queueOrderRunningCancelAndRetry() {
        val q = DownloadQueue()
        q.enqueue(listOf(track("a"), track("b"), track("c"))) { false }
        assertEquals("a", q.takeNext()!!.videoId)
        q.progress("a", 10, 100)
        assertEquals(JobState.Running(10, 100), q.snapshot().first().state)

        // Annuler un titre en file le retire ; en cours, il est marqué.
        q.cancel("b")
        q.cancel("a")
        assertTrue(q.isCancelled("a"))
        assertEquals(listOf("a", "c"), q.snapshot().map { it.track.videoId })
        q.finished("a")
        assertFalse(q.isCancelled("a"))

        assertEquals("c", q.takeNext()!!.videoId)
        q.failed("c", "réseau")
        assertNull(q.takeNext())
        assertEquals(JobState.Failed("réseau"), q.snapshot().single().state)
        assertEquals(0, q.pendingCount())
        // Un échec relancé repasse en file.
        assertEquals(1, q.enqueue(listOf(track("c"))) { false })
        assertEquals(JobState.Queued, q.snapshot().single().state)
    }

    @Test
    fun requeueAndPending() {
        val q = DownloadQueue()
        q.enqueue(listOf(track("a"), track("b"))) { false }
        q.takeNext()
        q.requeue("a")
        assertEquals(listOf("a", "b"), q.pendingTracks().map { it.videoId })
        assertTrue(q.hasQueued())
        // Annulé pendant qu'il tournait puis interrompu : disparaît.
        q.takeNext()
        q.cancel("a")
        q.requeue("a")
        assertEquals(listOf("b"), q.pendingTracks().map { it.videoId })
    }

    // ------------------------------------------------------------ dossier des téléchargements

    @Test
    fun storeCommitListRemoveAndReload() {
        val dir = Files.createTempDirectory("dl").toFile()
        try {
            val store = DownloadStore(dir)
            val t = track("vid1")
            val part = store.partFile("vid1")!!
            part.writeBytes(ByteArray(1000) { it.toByte() })
            store.commit(t, part, "m4a", "JPEG".toByteArray(), Lyrics(listOf(LyricLine(1000, "la")), true, "LRCLIB"), 42)

            assertTrue(store.isDownloaded("vid1"))
            assertFalse(part.exists())
            val audio = store.audioFile("vid1")!!
            assertEquals("vid1.m4a", audio.name)
            assertEquals(1000L, audio.length())
            assertEquals(1000L, store.totalSize())
            val item = store.items.value.single()
            assertEquals("Titre vid1", item.track.title)
            // Pochette locale en tête des miniatures (lecture hors ligne).
            assertTrue(item.track.thumbnails.first().url.startsWith("file:"))
            assertEquals("LRCLIB", store.lyrics("vid1")!!.source)
            assertEquals(1000L, store.lyrics("vid1")!!.lines.single().startMs)

            // Rechargement depuis l'index ; un .part orphelin est supprimé.
            File(dir, "x.part").writeText("x")
            val again = DownloadStore(dir)
            assertTrue(again.isDownloaded("vid1"))
            assertFalse(File(dir, "x.part").exists())
            assertEquals(t.artists, again.items.value.single().track.artists)

            again.remove("vid1")
            assertFalse(again.isDownloaded("vid1"))
            assertNull(again.audioFile("vid1"))
            assertFalse(audio.exists())
            assertFalse(again.coverFile("vid1").exists())
            assertTrue(DownloadStore(dir).items.value.isEmpty())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun storeIgnoresEntriesWhoseFileVanished() {
        val dir = Files.createTempDirectory("dl").toFile()
        try {
            val store = DownloadStore(dir)
            val part = store.partFile("vid2")!!
            part.writeText("audio")
            store.commit(track("vid2"), part, "webm", null, null, 1)
            File(dir, "vid2.webm").delete()
            assertFalse(DownloadStore(dir).isDownloaded("vid2"))
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun safeIdsAndExtensions() {
        assertTrue(DownloadStore.isSafeId("dQw4w9WgXcQ"))
        assertTrue(DownloadStore.isSafeId("a-b_c"))
        assertFalse(DownloadStore.isSafeId("../etc"))
        assertFalse(DownloadStore.isSafeId(""))
        assertFalse(DownloadStore.isSafeId("a/b"))
        assertNull(DownloadStore(Files.createTempDirectory("dl").toFile().apply { deleteOnExit() }).partFile("a/b"))
        assertEquals("webm", DownloadStore.extensionFor("audio/webm; codecs=\"opus\""))
        assertEquals("m4a", DownloadStore.extensionFor("audio/mp4; codecs=\"mp4a.40.2\""))
    }

    @Test
    fun formatBytesFrench() {
        assertEquals("512 o", formatBytes(512))
        assertEquals("1,5 Ko", formatBytes(1536))
        assertEquals("3,0 Mo", formatBytes(3L * 1024 * 1024))
        assertEquals("1,2 Go", formatBytes((1.2 * 1024 * 1024 * 1024).toLong()))
    }

    // ------------------------------------------------------------ filtre, historique, JSON

    @Test
    fun filterIgnoresCaseAndAccents() {
        val t = track("a", title = "Évidemment", artist = "Kendji Girac")
        assertTrue(TrackFilter.matches(t, ""))
        assertTrue(TrackFilter.matches(t, "evidem"))
        assertTrue(TrackFilter.matches(t, "girac EVID"))
        assertTrue(TrackFilter.matches(t, "album"))
        assertFalse(TrackFilter.matches(t, "zzz"))
    }

    @Test
    fun historyMergesConsecutiveAndCaps() {
        fun e(id: String, at: Long) = HistoryEntry(TrackJson.of(track(id)), at)
        var h = emptyList<HistoryEntry>()
        h = HistoryRules.push(h, e("a", 1))
        h = HistoryRules.push(h, e("a", 2))
        assertEquals(listOf(2L), h.map { it.playedAtMs })
        h = HistoryRules.push(h, e("b", 3))
        h = HistoryRules.push(h, e("a", 4))
        assertEquals(listOf("a", "b", "a"), h.map { it.track.videoId })
        repeat(600) { h = HistoryRules.push(h, e("x$it", it.toLong())) }
        assertEquals(HistoryRules.MAX_ENTRIES, h.size)
        assertEquals("x599", h.first().track.videoId)
    }

    @Test
    fun localHistoryPersists() {
        val f = File(Files.createTempDirectory("h").toFile(), "history.json")
        try {
            val s = LocalHistoryStore(f)
            s.add(HistoryEntry(TrackJson.of(track("a")), 1))
            assertEquals("a", LocalHistoryStore(f).entries.value.single().track.videoId)
            s.clear()
            assertTrue(LocalHistoryStore(f).entries.value.isEmpty())
        } finally {
            f.parentFile.deleteRecursively()
        }
    }

    @Test
    fun trackJsonRoundTrip() {
        val t = track("vid")
        val back = AppJson.decodeFromString(TrackJson.serializer(), AppJson.encodeToString(TrackJson.serializer(), TrackJson.of(t))).toTrack()
        assertEquals(t, back)
        assertNotNull(LyricsJson.of(Lyrics(emptyList(), false, "YouTube Music")).toLyrics())
    }
}
