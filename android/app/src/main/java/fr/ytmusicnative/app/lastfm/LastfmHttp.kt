package fr.ytmusicnative.app.lastfm

import java.io.IOException
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import kotlinx.serialization.json.JsonObject

/**
 * Appels HTTP à l'API Last.fm (bloquants : appeler sur `Dispatchers.IO`). Rien n'est
 * journalisé et les erreurs ne contiennent jamais l'URL ni les paramètres (clé, session).
 */
object LastfmHttp {
    private const val USER_AGENT = "ytmusic-native-android"

    /** Appel signé en POST (`format=json`). */
    fun call(method: String, extra: Map<String, String>, apiKey: String, secret: String): JsonObject {
        val params = HashMap(extra)
        params["method"] = method
        params["api_key"] = apiKey
        val sig = LastfmSignature.apiSig(params, secret)
        val body = formEncode(params + mapOf("api_sig" to sig, "format" to "json"))
        return request(URL(LASTFM_API_URL)) { conn ->
            conn.requestMethod = "POST"
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/x-www-form-urlencoded; charset=utf-8")
            conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
        }
    }

    /** Appel de lecture en GET, sans signature (clé API seule), pour les statistiques. */
    fun read(method: String, extra: Map<String, String>, apiKey: String): JsonObject {
        val q = formEncode(linkedMapOf("method" to method) + extra + mapOf("api_key" to apiKey, "format" to "json"))
        return request(URL("$LASTFM_API_URL?$q")) { it.requestMethod = "GET" }
    }

    private fun request(url: URL, prepare: (HttpURLConnection) -> Unit): JsonObject {
        val conn = try {
            (url.openConnection() as HttpURLConnection).apply {
                connectTimeout = 15_000
                readTimeout = 15_000
                setRequestProperty("User-Agent", USER_AGENT)
                prepare(this)
            }
        } catch (e: SocketTimeoutException) {
            throw LastfmError.Retry("réseau : délai dépassé")
        } catch (e: IOException) {
            throw LastfmError.Retry("réseau : échec de connexion")
        }
        try {
            val code = try {
                conn.responseCode
            } catch (e: SocketTimeoutException) {
                throw LastfmError.Retry("réseau : délai dépassé")
            } catch (e: IOException) {
                throw LastfmError.Retry("réseau : échec de connexion")
            }
            val stream = if (code in 200..399) conn.inputStream else conn.errorStream
            val text = try {
                stream?.use { it.readBytes().toString(Charsets.UTF_8) }.orEmpty()
            } catch (e: IOException) {
                throw LastfmError.Retry("réponse Last.fm illisible")
            }
            if (code >= 500) throw LastfmError.Retry("HTTP $code")
            return LastfmResponse.parse(text)
        } finally {
            conn.disconnect()
        }
    }
}
