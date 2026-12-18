package fr.ytmusicnative.app.ui.common

import uniffi.ytm_mobile.Track

/** Entrée « téléchargement » du menu d'un titre : libellé et disponibilité. */
data class DownloadMenuEntry(val label: String, val enabled: Boolean = true)

/**
 * Actions de téléchargement vues par le menu d'un titre ([TrackMenu]). La tâche « hors ligne »
 * fournit l'implémentation et l'installe au démarrage, par exemple depuis
 * `OfflineModule.install(graph)` : `DownloadActions.install(MonImplementation(graph))`.
 *
 * Tant qu'aucune implémentation n'est installée, [None] affiche « Télécharger » désactivé.
 * Les méthodes sont appelées sur le thread principal et doivent rester rapides (lancer le
 * travail ailleurs).
 */
interface DownloadActions {
    /**
     * Entrée à afficher pour `track` (« Télécharger », « Annuler le téléchargement »,
     * « Supprimer le téléchargement »…), lue à l'ouverture du menu ; `null` : pas d'entrée.
     */
    fun menuEntry(track: Track): DownloadMenuEntry?

    /** L'entrée de [menuEntry] a été choisie pour `track`. */
    fun onMenuAction(track: Track)

    /** Implémentation vide (hors ligne pas encore fourni) : entrée visible mais inactive. */
    object None : DownloadActions {
        override fun menuEntry(track: Track) = DownloadMenuEntry("Télécharger", enabled = false)
        override fun onMenuAction(track: Track) = Unit
    }

    companion object {
        @Volatile
        var current: DownloadActions = None
            private set

        /** Installe l'implémentation (une fois, au démarrage de l'application). */
        fun install(actions: DownloadActions) {
            current = actions
        }
    }
}
