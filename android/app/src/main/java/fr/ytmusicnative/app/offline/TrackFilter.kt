package fr.ytmusicnative.app.offline

import java.text.Normalizer
import uniffi.ytm_mobile.Track

/** Filtre texte des titres téléchargés (pur) : titre, artistes, album ; casse et accents ignorés. */
object TrackFilter {
    private val marks = Regex("\\p{Mn}+")

    fun normalize(s: String): String =
        marks.replace(Normalizer.normalize(s, Normalizer.Form.NFD), "").lowercase()

    /** Chaque mot de la requête doit apparaître quelque part. */
    fun matches(track: Track, query: String): Boolean {
        val words = normalize(query).split(' ').filter { it.isNotBlank() }
        if (words.isEmpty()) return true
        val hay = normalize(
            buildString {
                append(track.title).append(' ')
                track.artists.forEach { append(it.name).append(' ') }
                track.album?.let { append(it.name) }
            },
        )
        return words.all { it in hay }
    }
}
