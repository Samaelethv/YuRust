package fr.ytmusicnative.app.player

import android.net.Uri

/**
 * Point d'entrée d'une source locale de lecture : avant d'ouvrir le flux YouTube d'un titre,
 * le lecteur demande s'il existe une copie locale (titre téléchargé). La tâche « hors ligne »
 * fournit l'implémentation et l'installe avec `graph.localMediaResolver = …` (dans
 * `offline/OfflineModule.install`).
 *
 * Appelée sur un thread de chargement d'ExoPlayer (jamais le thread principal) : elle peut
 * lire le disque, mais doit rester rapide.
 */
fun interface LocalMediaResolver {
    /**
     * Adresse lisible par ExoPlayer (`file://…` ou `content://…`) du titre `videoId`, ou `null`
     * pour lire le flux réseau.
     */
    fun localUri(videoId: String): Uri?

    companion object {
        /** Aucune copie locale : toujours le flux réseau. */
        val None = LocalMediaResolver { null }
    }
}
