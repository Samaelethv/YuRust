package fr.ytmusicnative.app.auth

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

/**
 * Analyse pure de ce que renvoie le WebView de connexion (cookies, `ytcfg`), comme
 * `native/src/auth/login.rs`. Aucune valeur n'est jamais journalisée.
 */
object LoginParsing {
    const val LOGIN_URL =
        "https://accounts.google.com/ServiceLogin?service=youtube&continue=https://music.youtube.com/"

    /** Adresses dont on lit les cookies YouTube (envoyés au cœur), dans l'ordre de priorité. */
    val YOUTUBE_COOKIE_URLS = listOf("https://music.youtube.com/", "https://www.youtube.com/")

    /** Adresses dont on lit les cookies Google (gardés chiffrés, jamais envoyés à YouTube). */
    val GOOGLE_COOKIE_URLS = listOf("https://accounts.google.com/", "https://www.google.com/")

    /** Lit `VISITOR_DATA` et `DATASYNC_ID` dans `ytcfg` (renvoie une chaîne JSON). */
    const val YTCFG_SCRIPT =
        "(function(){try{var d=(window.ytcfg&&window.ytcfg.data_)||{};" +
            "return JSON.stringify({v:d.VISITOR_DATA||null,d:d.DATASYNC_ID||null});}catch(e){return '{}';}})()"

    /**
     * User-Agent de connexion : celui du WebView sans les marques « WebView » (`; wv`,
     * `Version/4.0`), soit un Chrome mobile cohérent avec le moteur réel. Annoncer un autre
     * navigateur (Firefox) fait refuser la connexion par Google (« pas sécurisé »).
     */
    fun chromeUserAgent(webViewUa: String): String =
        webViewUa
            .replace("; wv)", ")")
            .replace(Regex("""Version/\d+(\.\d+)*\s+"""), "")
            .trim()

    /** Essais du script ytcfg (toutes les 500 ms) avant d'abandonner VISITOR_DATA. */
    const val MAX_YTCFG_TRIES = 10

    fun isMusicUrl(url: String?): Boolean = url?.startsWith("https://music.youtube.com") == true

    /**
     * Décode un en-tête `Cookie` tel que le donne `CookieManager.getCookie` :
     * `a=1; b=2; c=x=y`. Les noms vides sont ignorés ; le premier d'un même nom l'emporte.
     */
    fun parseCookieHeader(raw: String?): List<Pair<String, String>> {
        if (raw.isNullOrBlank()) return emptyList()
        val out = LinkedHashMap<String, String>()
        for (part in raw.split(';')) {
            val p = part.trim()
            if (p.isEmpty()) continue
            val eq = p.indexOf('=')
            val name = (if (eq < 0) p else p.substring(0, eq)).trim()
            val value = if (eq < 0) "" else p.substring(eq + 1).trim()
            if (name.isEmpty()) continue
            out.putIfAbsent(name, value)
        }
        return out.map { it.key to it.value }
    }

    /** Fusionne plusieurs listes : le premier cookie d'un nom donné l'emporte. */
    fun mergeCookies(vararg lists: List<Pair<String, String>>): List<Pair<String, String>> {
        val out = LinkedHashMap<String, String>()
        for (l in lists) for ((k, v) in l) out.putIfAbsent(k, v)
        return out.map { it.key to it.value }
    }

    /** La session est authentifiée (cookie `SAPISID` ou `__Secure-3PAPISID` non vide). */
    fun hasAuth(cookies: List<Pair<String, String>>): Boolean =
        cookies.any { (k, v) -> (k == "SAPISID" || k == "__Secure-3PAPISID") && v.isNotEmpty() }

    /**
     * Décode le résultat de `WebView.evaluateJavascript(YTCFG_SCRIPT)` : une chaîne JSON qui
     * contient elle-même du JSON (`"{\"v\":\"…\",\"d\":null}"`). Renvoie (visitorData, datasyncId).
     */
    fun parseYtcfgResult(raw: String?): Pair<String?, String?> {
        if (raw.isNullOrBlank()) return null to null
        return try {
            val outer = Json.parseToJsonElement(raw)
            val inner = (outer as? JsonPrimitive)?.takeIf { it.isString }?.content ?: return null to null
            val obj = Json.parseToJsonElement(inner) as? JsonObject ?: return null to null
            fun get(k: String) = (obj[k] as? JsonPrimitive)?.takeIf { it.isString }
                ?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotEmpty() }
            get("v") to get("d")
        } catch (_: Exception) {
            null to null
        }
    }
}
