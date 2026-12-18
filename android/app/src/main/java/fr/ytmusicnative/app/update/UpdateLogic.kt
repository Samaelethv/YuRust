package fr.ytmusicnative.app.update

/** Fichier d'une release GitHub. */
data class ReleaseAsset(val name: String, val url: String, val size: Long)

/** Nouvelle version disponible (APK à télécharger). */
data class AppRelease(val version: String, val url: String, val size: Long)

/** Règles de mise à jour (pures, testables sans Android). */
object UpdateLogic {
    /** Seuls les fichiers servis par le dépôt public sont téléchargés. */
    const val ALLOWED_PREFIX = "https://github.com/Samaelethv/YuRust/releases/download/"
    const val APK_NAME = "yurust.apk"

    /** « v1.2.3 » / « 1.2 » → [1, 2, 3] / [1, 2, 0] ; null si illisible. */
    fun parseVersion(s: String): List<Long>? {
        val core = s.trim().trimStart('v', 'V').split('-', '+').first()
        val parts = core.split('.')
        if (parts.isEmpty() || parts.size > 3) return null
        val nums = parts.map { it.toLongOrNull() ?: return null }
        return nums + List(3 - nums.size) { 0L }
    }

    /** Vrai si [candidate] est strictement plus récente que [current]. */
    fun isNewer(candidate: String, current: String): Boolean {
        val a = parseVersion(candidate) ?: return false
        val b = parseVersion(current) ?: return false
        for (i in 0 until 3) if (a[i] != b[i]) return a[i] > b[i]
        return false
    }

    /** Release à proposer : plus récente, publiée, avec l'APK servi par le dépôt. */
    fun pick(tag: String, draft: Boolean, prerelease: Boolean, assets: List<ReleaseAsset>, current: String): AppRelease? {
        if (draft || prerelease || !isNewer(tag, current)) return null
        val apk = assets.firstOrNull { it.name == APK_NAME } ?: return null
        if (!apk.url.startsWith(ALLOWED_PREFIX)) return null
        return AppRelease(tag.trimStart('v', 'V'), apk.url, apk.size)
    }
}
