package fr.ytmusicnative.app.lastfm

import java.net.URLEncoder
import java.security.MessageDigest
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.intOrNull
import uniffi.ytm_mobile.Track

// Logique pure de Last.fm (comme native/src/integrations/lastfm.rs), testée sur la JVM.

/** Signature des appels (`api_sig`). */
object LastfmSignature {
    /**
     * Chaîne à hacher : paramètres triés par nom (sans `format`, `callback` ni `api_sig`),
     * noms et valeurs concaténés, puis le secret.
     */
    fun base(params: Map<String, String>, secret: String): String = buildString {
        for ((k, v) in params.toSortedMap()) {
            if (k == "format" || k == "callback" || k == "api_sig") continue
            append(k).append(v)
        }
        append(secret)
    }

    /** MD5 hexadécimal minuscule de [base] (UTF-8). */
    fun apiSig(params: Map<String, String>, secret: String): String = md5Hex(base(params, secret))

    fun md5Hex(s: String): String =
        MessageDigest.getInstance("MD5").digest(s.toByteArray(Charsets.UTF_8)).joinToString("") { "%02x".format(it) }
}

/** Règle officielle du scrobble. */
object ScrobbleRule {
    /**
     * Scrobblable si le titre dure plus de 30 s et a été écouté au moins la moitié de sa durée
     * ou 4 minutes. Durée inconnue : non scrobblable.
     */
    fun qualifies(durationSecs: Double?, playedSecs: Double): Boolean {
        if (durationSecs == null || durationSecs <= 30.0) return false
        return playedSecs >= minOf(durationSecs * 0.5, 240.0)
    }
}

/** Nettoyage et contrôle de la clé API / du secret partagé (32 caractères hexadécimaux). */
object LastfmKeys {
    /** Ne garde que les caractères alphanumériques ASCII (espaces, retours, invisibles retirés). */
    fun clean(s: String): String = s.filter { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' }

    fun looksValid(s: String): Boolean = s.length == 32 && s.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }

    /** Avertissement à afficher pour une valeur saisie (déjà nettoyée), ou `null`. */
    fun warning(label: String, value: String): String? = when {
        value.isEmpty() || looksValid(value) -> null
        value.length != 32 -> "$label fait ${value.length} caractères au lieu de 32 : vérifiez la copie."
        else -> "$label contient des caractères non hexadécimaux : vérifiez la copie."
    }

    fun sameWarning(key: String, secret: String): String? =
        if (key.isNotEmpty() && key == secret) {
            "La clé API et le secret partagé sont identiques : ce sont deux valeurs différentes."
        } else {
            null
        }
}

/** Écoute en attente d'envoi (file persistée `lastfm_queue.json`). */
@Serializable
data class QueuedScrobble(
    val artist: String,
    val track: String,
    val album: String? = null,
    val duration: Int? = null,
    /** Début de l'écoute, secondes Unix. */
    val timestamp: Long,
)

/** File des scrobbles : 500 au plus (les plus anciens abandonnés), envois par lots de 50. */
object ScrobbleQueue {
    const val QUEUE_MAX = 500
    const val BATCH_SIZE = 50

    fun pushCapped(queue: List<QueuedScrobble>, item: QueuedScrobble): List<QueuedScrobble> =
        (queue + item).takeLast(QUEUE_MAX)

    fun batches(queue: List<QueuedScrobble>): List<List<QueuedScrobble>> = queue.chunked(BATCH_SIZE)

    /** Paramètres de `track.scrobble` pour un lot (indices `[i]`). */
    fun scrobbleParams(batch: List<QueuedScrobble>, sessionKey: String): Map<String, String> {
        val p = linkedMapOf("sk" to sessionKey)
        batch.forEachIndexed { i, s ->
            p["artist[$i]"] = s.artist
            p["track[$i]"] = s.track
            p["timestamp[$i]"] = s.timestamp.toString()
            s.album?.let { p["album[$i]"] = it }
            s.duration?.let { p["duration[$i]"] = it.toString() }
        }
        return p
    }

    /** Premier artiste, sans le suffixe « - Topic » des chaînes automatiques de YouTube. */
    fun firstArtist(t: Track): String? {
        val name = t.artists.firstOrNull()?.name?.trim() ?: return null
        return name.removeSuffix(" - Topic").trim().takeIf { it.isNotEmpty() }
    }

    fun queuedFrom(t: Track, durationSecs: Double?, startedAtMs: Long): QueuedScrobble? {
        val artist = firstArtist(t) ?: return null
        return QueuedScrobble(
            artist = artist,
            track = t.title,
            album = t.album?.name?.takeIf { it.isNotEmpty() },
            duration = durationSecs?.let { Math.round(it).toInt() }?.takeIf { it > 0 },
            timestamp = startedAtMs / 1000,
        )
    }
}

/** Erreur d'un appel Last.fm. */
sealed class LastfmError(message: String) : Exception(message) {
    /** Panne réseau, réponse illisible, HTTP 5xx, erreurs 11 / 16 / 29 : réessayer plus tard. */
    class Retry(message: String) : LastfmError(message)

    /** Erreur 9 : session invalide. */
    class InvalidSession : LastfmError("session Last.fm invalide")

    /** Autre erreur définitive de l'API. */
    class Api(val code: Int, message: String) : LastfmError("erreur Last.fm $code : $message")
}

object LastfmResponse {
    internal val json = Json { ignoreUnknownKeys = true }

    /** Corps JSON → objet, ou l'erreur classée. */
    fun parse(body: String): JsonObject {
        val v = try {
            json.parseToJsonElement(body) as? JsonObject
        } catch (_: Exception) {
            null
        } ?: throw LastfmError.Retry("réponse Last.fm illisible")
        val code = (v["error"] as? JsonPrimitive)?.intOrNull ?: return v
        val msg = (v["message"] as? JsonPrimitive)?.content.orEmpty()
        throw when (code) {
            9 -> LastfmError.InvalidSession()
            11, 16, 29 -> LastfmError.Retry("Last.fm indisponible ou limite atteinte ($code)")
            else -> LastfmError.Api(code, msg)
        }
    }

    /** Texte d'un champ chaîne (`null` si absent). */
    fun str(o: JsonElement?, key: String): String? =
        ((o as? JsonObject)?.get(key) as? JsonPrimitive)?.takeIf { it.isString }?.content
}

/** Corps `application/x-www-form-urlencoded`. */
fun formEncode(params: Map<String, String>): String =
    params.entries.joinToString("&") { (k, v) -> URLEncoder.encode(k, "UTF-8") + "=" + URLEncoder.encode(v, "UTF-8") }

const val LASTFM_API_URL = "https://ws.audioscrobbler.com/2.0/"
const val LASTFM_CREATE_KEY_URL = "https://www.last.fm/api/account/create"

/** Page d'autorisation d'un jeton (`auth.getToken`). */
fun lastfmAuthUrl(apiKey: String, token: String): String =
    "https://www.last.fm/api/auth/?" + formEncode(linkedMapOf("api_key" to apiKey, "token" to token))
