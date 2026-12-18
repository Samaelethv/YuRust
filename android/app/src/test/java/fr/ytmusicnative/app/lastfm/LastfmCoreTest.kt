package fr.ytmusicnative.app.lastfm

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import uniffi.ytm_mobile.AlbumRef
import uniffi.ytm_mobile.ArtistRef
import uniffi.ytm_mobile.LikeStatus
import uniffi.ytm_mobile.Track

class LastfmCoreTest {
    // ------------------------------------------------------------ signature

    @Test
    fun signatureBaseSortsAndSkipsFormatAndCallback() {
        val p = mapOf("method" to "auth.getSession", "api_key" to "KEY", "token" to "TOK", "format" to "json", "callback" to "cb")
        assertEquals("api_keyKEYmethodauth.getSessiontokenTOKSECRET", LastfmSignature.base(p, "SECRET"))
    }

    @Test
    fun apiSigIsLowercaseMd5OfBase() {
        // md5("") et md5("abc") : valeurs de référence (RFC 1321).
        assertEquals("d41d8cd98f00b204e9800998ecf8427e", LastfmSignature.md5Hex(""))
        assertEquals("900150983cd24fb0d6963f7d28e17f72", LastfmSignature.md5Hex("abc"))
        val p = mapOf("a" to "b")
        assertEquals(LastfmSignature.md5Hex("abc"), LastfmSignature.apiSig(p, "c"))
    }

    @Test
    fun signatureUsesUtf8() {
        val p = mapOf("track" to "Café")
        assertEquals(LastfmSignature.md5Hex("trackCafés"), LastfmSignature.apiSig(p, "s"))
        assertEquals(32, LastfmSignature.apiSig(p, "s").length)
    }

    @Test
    fun scrobbleParamsAreIndexedAndSignedInOrder() {
        val batch = listOf(
            QueuedScrobble("A", "T1", "Al", 200, 1000),
            QueuedScrobble("B", "T2", null, null, 2000),
        )
        val p = ScrobbleQueue.scrobbleParams(batch, "SK")
        assertEquals("SK", p["sk"])
        assertEquals("A", p["artist[0]"])
        assertEquals("T2", p["track[1]"])
        assertEquals("2000", p["timestamp[1]"])
        assertEquals("Al", p["album[0]"])
        assertEquals("200", p["duration[0]"])
        assertFalse(p.containsKey("album[1]"))
        assertFalse(p.containsKey("duration[1]"))
        // Tri lexicographique des noms : « album[0] » avant « artist[0] ».
        assertTrue(LastfmSignature.base(p, "").startsWith("album[0]Alartist[0]Aartist[1]B"))
    }

    // ------------------------------------------------------------ règle de scrobble

    @Test
    fun ruleRequiresMoreThan30Seconds() {
        assertFalse(ScrobbleRule.qualifies(30.0, 30.0))
        assertFalse(ScrobbleRule.qualifies(20.0, 20.0))
        assertTrue(ScrobbleRule.qualifies(31.0, 15.5))
    }

    @Test
    fun ruleHalfOrFourMinutes() {
        assertFalse(ScrobbleRule.qualifies(200.0, 99.9))
        assertTrue(ScrobbleRule.qualifies(200.0, 100.0))
        // Titre de 10 min : 4 min suffisent.
        assertFalse(ScrobbleRule.qualifies(600.0, 239.0))
        assertTrue(ScrobbleRule.qualifies(600.0, 240.0))
    }

    @Test
    fun ruleUnknownDurationNeverQualifies() {
        assertFalse(ScrobbleRule.qualifies(null, 1000.0))
    }

    // ------------------------------------------------------------ clés

    @Test
    fun cleanKeepsOnlyAsciiAlphanumerics() {
        assertEquals("abc123DEF", LastfmKeys.clean(" abc 123\nDEF\t​ "))
        assertEquals("", LastfmKeys.clean("   "))
        assertEquals("caf", LastfmKeys.clean("café"))
    }

    @Test
    fun looksValidIs32Hex() {
        assertTrue(LastfmKeys.looksValid("0123456789abcdef0123456789ABCDEF"))
        assertFalse(LastfmKeys.looksValid("0123456789abcdef0123456789abcde"))
        assertFalse(LastfmKeys.looksValid("0123456789abcdef0123456789abcdeg"))
    }

    @Test
    fun warnings() {
        assertNull(LastfmKeys.warning("La clé API", ""))
        assertNull(LastfmKeys.warning("La clé API", "0123456789abcdef0123456789abcdef"))
        assertEquals(
            "La clé API fait 5 caractères au lieu de 32 : vérifiez la copie.",
            LastfmKeys.warning("La clé API", "abcde"),
        )
        assertTrue(LastfmKeys.warning("Le secret partagé", "z".repeat(32))!!.contains("hexadécimaux"))
        assertTrue(LastfmKeys.sameWarning("a".repeat(32), "a".repeat(32)) != null)
        assertNull(LastfmKeys.sameWarning("a".repeat(32), "b".repeat(32)))
    }

    // ------------------------------------------------------------ file

    private fun q(i: Int) = QueuedScrobble("A$i", "T$i", null, null, i.toLong())

    @Test
    fun queueIsCappedDroppingOldest() {
        var queue = emptyList<QueuedScrobble>()
        for (i in 0 until 510) queue = ScrobbleQueue.pushCapped(queue, q(i))
        assertEquals(ScrobbleQueue.QUEUE_MAX, queue.size)
        assertEquals(q(10), queue.first())
        assertEquals(q(509), queue.last())
    }

    @Test
    fun batchesOf50InOrder() {
        val queue = (0 until 120).map(::q)
        val b = ScrobbleQueue.batches(queue)
        assertEquals(listOf(50, 50, 20), b.map { it.size })
        assertEquals(q(0), b[0][0])
        assertEquals(q(100), b[2][0])
        assertTrue(ScrobbleQueue.batches(emptyList()).isEmpty())
    }

    @Test
    fun queueSurvivesJsonRoundTrip() {
        val queue = listOf(QueuedScrobble("A", "T", "Al", 180, 1_700_000_000), q(1))
        val ser = kotlinx.serialization.builtins.ListSerializer(QueuedScrobble.serializer())
        val text = LastfmResponse.json.encodeToString(ser, queue)
        assertEquals(queue, LastfmResponse.json.decodeFromString(ser, text))
    }

    private fun track(artist: String?, album: String? = "Album") = Track(
        videoId = "abcdefghijk",
        title = "Titre",
        artists = listOfNotNull(artist?.let { ArtistRef(it, null) }),
        album = album?.let { AlbumRef(it, null) },
        durationSecs = 200,
        thumbnails = emptyList(),
        likeStatus = LikeStatus.INDIFFERENT,
        notInterested = null,
    )

    @Test
    fun queuedFromStripsTopicAndUsesStartSeconds() {
        val item = ScrobbleQueue.queuedFrom(track("Artiste - Topic"), 199.6, 1_700_000_123_456)!!
        assertEquals("Artiste", item.artist)
        assertEquals("Titre", item.track)
        assertEquals("Album", item.album)
        assertEquals(200, item.duration)
        assertEquals(1_700_000_123L, item.timestamp)
        assertNull(ScrobbleQueue.queuedFrom(track(null), 200.0, 0))
        assertNull(ScrobbleQueue.queuedFrom(track("A", album = ""), null, 0)!!.album)
    }

    // ------------------------------------------------------------ réponses

    @Test
    fun parseClassifiesErrors() {
        assertEquals("t", LastfmResponse.str(LastfmResponse.parse("""{"token":"t"}"""), "token"))
        try {
            LastfmResponse.parse("""{"error":9,"message":"Invalid session key"}""")
            fail()
        } catch (_: LastfmError.InvalidSession) {
        }
        for (code in listOf(11, 16, 29)) {
            try {
                LastfmResponse.parse("""{"error":$code,"message":"x"}""")
                fail()
            } catch (_: LastfmError.Retry) {
            }
        }
        try {
            LastfmResponse.parse("""{"error":14,"message":"Unauthorized Token"}""")
            fail()
        } catch (e: LastfmError.Api) {
            assertEquals(14, e.code)
        }
        try {
            LastfmResponse.parse("<html>")
            fail()
        } catch (_: LastfmError.Retry) {
        }
    }

    @Test
    fun authUrlEncodesParameters() {
        assertEquals("https://www.last.fm/api/auth/?api_key=k&token=a+b%26c", lastfmAuthUrl("k", "a b&c"))
    }
}
