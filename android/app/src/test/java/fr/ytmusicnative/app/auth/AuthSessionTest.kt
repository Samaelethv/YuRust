package fr.ytmusicnative.app.auth

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AuthSessionTest {
    private val session = AuthSession.of(
        youtube = listOf("SAPISID" to "secret-yt", "SID" to "sid-value"),
        google = listOf("SID" to "secret-google"),
        visitorData = "visitor-secret",
        datasyncId = null,
    )

    @Test
    fun jsonRoundTrip() {
        assertEquals(session, AuthSession.fromJson(session.toJson()))
    }

    @Test
    fun toStringRevealsNoValue() {
        val text = session.toString() + session.youtubeCookies.toString() + session.googleCookies.toString()
        for (secret in listOf("secret-yt", "sid-value", "secret-google", "visitor-secret")) {
            assertFalse("valeur visible dans toString", secret in text)
        }
    }

    @Test
    fun authenticatedOnlyWithSapisid() {
        assertTrue(session.isAuthenticated)
        assertFalse(AuthSession.of(listOf("SID" to "x"), emptyList(), null, null).isAuthenticated)
    }

    @Test
    fun unknownFieldsAreIgnored() {
        val s = AuthSession.fromJson("""{"youtubeCookies":[{"name":"SAPISID","value":"v"}],"futur":1}""")
        assertTrue(s.isAuthenticated)
        assertTrue(s.googleCookies.isEmpty())
    }
}
