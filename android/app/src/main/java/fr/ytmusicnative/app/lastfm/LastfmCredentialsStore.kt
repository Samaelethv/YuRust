package fr.ytmusicnative.app.lastfm

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.serialization.Serializable

/** Réglages Last.fm (secrets compris). Ne jamais journaliser. */
@Serializable
data class LastfmSettings(
    val apiKey: String = "",
    val apiSecret: String = "",
    val sessionKey: String? = null,
    val username: String? = null,
    /** Scrobbler les écoutes (le compte peut rester connecté sans scrobbler). */
    val enabled: Boolean = true,
) {
    val connected: Boolean get() = !sessionKey.isNullOrEmpty() && apiKey.isNotEmpty() && apiSecret.isNotEmpty()

    override fun toString() = "LastfmSettings(connected=$connected, enabled=$enabled)"
}

/**
 * Stockage chiffré des réglages Last.fm : AES-256-GCM, clé de l'Android Keystore (non
 * exportable), fichier `files/lastfm.enc` = IV (12 octets) + texte chiffré. Exclu des
 * sauvegardes (`allowBackup=false`). Seuls des messages génériques sont journalisés.
 */
class LastfmCredentialsStore(context: Context) {
    private val file = File(context.filesDir, "lastfm.enc")

    fun load(): LastfmSettings {
        if (!file.isFile) return LastfmSettings()
        return try {
            val bytes = file.readBytes()
            require(bytes.size > IV_LEN) { "fichier tronqué" }
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, IV_LEN))
            val plain = cipher.doFinal(bytes, IV_LEN, bytes.size - IV_LEN)
            LastfmResponse.json.decodeFromString(LastfmSettings.serializer(), String(plain, Charsets.UTF_8))
        } catch (e: Exception) {
            Log.w(TAG, "réglages Last.fm illisibles, réinitialisés (${e.javaClass.simpleName})")
            clear()
            LastfmSettings()
        }
    }

    fun save(settings: LastfmSettings) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val iv = cipher.iv
        check(iv.size == IV_LEN)
        val json = LastfmResponse.json.encodeToString(LastfmSettings.serializer(), settings)
        val enc = cipher.doFinal(json.toByteArray(Charsets.UTF_8))
        val tmp = File(file.parentFile, "lastfm.enc.tmp")
        tmp.writeBytes(iv + enc)
        if (!tmp.renameTo(file)) {
            file.delete()
            check(tmp.renameTo(file)) { "écriture des réglages Last.fm impossible" }
        }
    }

    fun clear() {
        file.delete()
        try {
            val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
            if (ks.containsAlias(ALIAS)) ks.deleteEntry(ALIAS)
        } catch (_: Exception) {
        }
    }

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        gen.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build(),
        )
        return gen.generateKey()
    }

    private companion object {
        const val TAG = "LastfmStore"
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "ytm_lastfm_v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_LEN = 12
        const val TAG_BITS = 128
    }
}
