package fr.ytmusicnative.app.auth

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginParsingTest {
    @Test
    fun parsesCookieHeader() {
        val c = LoginParsing.parseCookieHeader("SID=abc; HSID=x=y==;  PREF=f6=40000000&tz=Europe.Paris ; flag")
        assertEquals(
            listOf("SID" to "abc", "HSID" to "x=y==", "PREF" to "f6=40000000&tz=Europe.Paris", "flag" to ""),
            c,
        )
    }

    @Test
    fun emptyOrBlankHeaderGivesNothing() {
        assertTrue(LoginParsing.parseCookieHeader(null).isEmpty())
        assertTrue(LoginParsing.parseCookieHeader("  ").isEmpty())
        assertTrue(LoginParsing.parseCookieHeader("; ;=v;").isEmpty())
    }

    @Test
    fun firstCookieOfANameWins() {
        assertEquals(listOf("a" to "1"), LoginParsing.parseCookieHeader("a=1; a=2"))
        val merged = LoginParsing.mergeCookies(
            listOf("SAPISID" to "music", "A" to "1"),
            listOf("SAPISID" to "www", "B" to "2"),
        )
        assertEquals(listOf("SAPISID" to "music", "A" to "1", "B" to "2"), merged)
    }

    @Test
    fun authNeedsSapisid() {
        assertTrue(LoginParsing.hasAuth(listOf("SAPISID" to "x")))
        assertTrue(LoginParsing.hasAuth(listOf("__Secure-3PAPISID" to "y")))
        assertFalse(LoginParsing.hasAuth(listOf("SAPISID" to "")))
        assertFalse(LoginParsing.hasAuth(listOf("SID" to "z", "VISITOR_INFO1_LIVE" to "v")))
    }

    @Test
    fun parsesYtcfgResultOfEvaluateJavascript() {
        // evaluateJavascript renvoie la valeur JS encodée en JSON : ici une chaîne JSON.
        val raw = "\"{\\\"v\\\":\\\"CgtWSVNJVE9SXzE%3D\\\",\\\"d\\\":\\\"1234||5678\\\"}\""
        assertEquals("CgtWSVNJVE9SXzE%3D" to "1234||5678", LoginParsing.parseYtcfgResult(raw))
    }

    @Test
    fun ytcfgNullsAndGarbage() {
        assertEquals(null to null, LoginParsing.parseYtcfgResult("\"{\\\"v\\\":null,\\\"d\\\":null}\""))
        assertEquals(null to null, LoginParsing.parseYtcfgResult("\"{}\""))
        assertEquals(null to null, LoginParsing.parseYtcfgResult("null"))
        assertEquals(null to null, LoginParsing.parseYtcfgResult("pas du json"))
        assertEquals(null to null, LoginParsing.parseYtcfgResult(null))
        assertEquals("v" to null, LoginParsing.parseYtcfgResult("\"{\\\"v\\\":\\\"v\\\",\\\"d\\\":\\\"\\\"}\""))
    }

    @Test
    fun musicUrlDetection() {
        assertTrue(LoginParsing.isMusicUrl("https://music.youtube.com/"))
        assertFalse(LoginParsing.isMusicUrl("https://accounts.google.com/ServiceLogin"))
        assertFalse(LoginParsing.isMusicUrl("http://music.youtube.com/"))
        assertFalse(LoginParsing.isMusicUrl(null))
    }

    @Test
    fun chromeUserAgentRemovesWebViewMarkers() {
        val wv = "Mozilla/5.0 (Linux; Android 15; Pixel 8 Build/AP3A.240905.015; wv) AppleWebKit/537.36 " +
            "(KHTML, like Gecko) Version/4.0 Chrome/131.0.6778.135 Mobile Safari/537.36"
        assertEquals(
            "Mozilla/5.0 (Linux; Android 15; Pixel 8 Build/AP3A.240905.015) AppleWebKit/537.36 " +
                "(KHTML, like Gecko) Chrome/131.0.6778.135 Mobile Safari/537.36",
            LoginParsing.chromeUserAgent(wv),
        )
    }
}
