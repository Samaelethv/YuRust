package fr.ytmusicnative.app.auth

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Un cookie (nom, valeur). `toString` masque la valeur. */
@Serializable
data class StoredCookie(val name: String, val value: String) {
    override fun toString(): String = "StoredCookie($name=…)"
}

/**
 * Session Google / YouTube Music capturée par le WebView de connexion. Stockée uniquement
 * chiffrée ([SessionStore]) ; `toString` ne révèle aucune valeur.
 *
 * * [youtubeCookies] : cookies `.youtube.com` (music.youtube.com puis www.youtube.com), donnés
 *   au cœur Rust (`YtmCore`) ;
 * * [googleCookies] : cookies `.google.com`, conservés pour l'appareil seulement (jamais envoyés
 *   à YouTube) ;
 * * [visitorData] / [datasyncId] : `ytcfg` de music.youtube.com.
 */
@Serializable
data class AuthSession(
    val youtubeCookies: List<StoredCookie>,
    val googleCookies: List<StoredCookie> = emptyList(),
    val visitorData: String? = null,
    val datasyncId: String? = null,
) {
    val isAuthenticated: Boolean
        get() = LoginParsing.hasAuth(youtubeCookies.map { it.name to it.value })

    fun toJson(): String = json.encodeToString(serializer(), this)

    override fun toString(): String =
        "AuthSession(youtubeCookies=${youtubeCookies.size}, googleCookies=${googleCookies.size}, " +
            "visitorData=${if (visitorData != null) "…" else "null"}, datasyncId=${if (datasyncId != null) "…" else "null"})"

    companion object {
        private val json = Json { ignoreUnknownKeys = true }

        fun fromJson(text: String): AuthSession = json.decodeFromString(serializer(), text)

        fun of(
            youtube: List<Pair<String, String>>,
            google: List<Pair<String, String>>,
            visitorData: String?,
            datasyncId: String?,
        ) = AuthSession(
            youtubeCookies = youtube.map { StoredCookie(it.first, it.second) },
            googleCookies = google.map { StoredCookie(it.first, it.second) },
            visitorData = visitorData,
            datasyncId = datasyncId,
        )
    }
}
