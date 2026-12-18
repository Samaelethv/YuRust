package fr.ytmusicnative.app.offline

import java.io.File

/** Écriture atomique : fichier temporaire voisin puis renommage. */
internal fun File.writeAtomically(bytes: ByteArray) {
    parentFile?.mkdirs()
    val tmp = File(parentFile, "$name.tmp")
    tmp.writeBytes(bytes)
    if (!tmp.renameTo(this)) {
        delete()
        check(tmp.renameTo(this)) { "écriture impossible : $name" }
    }
}

internal fun File.writeTextAtomically(text: String) = writeAtomically(text.toByteArray(Charsets.UTF_8))

/** Contenu texte, ou `null` si absent / illisible. */
internal fun File.readTextOrNull(): String? = try {
    if (isFile) readText(Charsets.UTF_8) else null
} catch (_: Exception) {
    null
}
