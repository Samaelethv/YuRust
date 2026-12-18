package fr.ytmusicnative.app.auth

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

/**
 * Stockage chiffré de la session : AES-256-GCM avec une clé de l'Android Keystore (non
 * exportable, liée à l'appareil). Fichier `files/session.enc` = IV (12 octets) + texte chiffré.
 * Aucune sauvegarde (voir `data_extraction_rules.xml`). Rien n'est journalisé hormis des
 * messages génériques.
 */
class SessionStore(context: Context) {
    private val file = File(context.filesDir, "session.enc")

    fun load(): AuthSession? {
        if (!file.isFile) return null
        return try {
            val bytes = file.readBytes()
            require(bytes.size > IV_LEN) { "fichier tronqué" }
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, IV_LEN))
            val plain = cipher.doFinal(bytes, IV_LEN, bytes.size - IV_LEN)
            AuthSession.fromJson(String(plain, Charsets.UTF_8)).takeIf { it.isAuthenticated }
        } catch (e: Exception) {
            // Clé perdue (réinstallation, changement de verrouillage…) ou fichier abîmé.
            Log.w(TAG, "session illisible, déconnexion (${e.javaClass.simpleName})")
            clear()
            null
        }
    }

    fun save(session: AuthSession) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val iv = cipher.iv
        check(iv.size == IV_LEN)
        val enc = cipher.doFinal(session.toJson().toByteArray(Charsets.UTF_8))
        val tmp = File(file.parentFile, "session.enc.tmp")
        tmp.writeBytes(iv + enc)
        if (!tmp.renameTo(file)) {
            file.delete()
            check(tmp.renameTo(file)) { "écriture de la session impossible" }
        }
    }

    /** Supprime la session et la clé. */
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
        const val TAG = "SessionStore"
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "ytm_session_v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_LEN = 12
        const val TAG_BITS = 128
    }
}
