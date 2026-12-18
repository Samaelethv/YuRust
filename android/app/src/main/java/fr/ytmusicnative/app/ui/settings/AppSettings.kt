package fr.ytmusicnative.app.ui.settings

import android.content.Context
import fr.ytmusicnative.app.AppGraph

/**
 * Réglages enregistrés de l'application (préférences privées `settings`). Appliqués au
 * démarrage par `OfflineModule.install`.
 */
class AppSettings(context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    /** Remonter les écoutes à l'historique YouTube (compte connecté) ; vrai par défaut. */
    var reportListensToYoutube: Boolean
        get() = prefs.getBoolean(KEY_REPORT, true)
        set(value) = prefs.edit().putBoolean(KEY_REPORT, value).apply()

    /** Recopie les réglages dans les objets partagés. */
    fun applyTo(graph: AppGraph) {
        graph.reportListensToYoutube = reportListensToYoutube
    }

    private companion object {
        const val KEY_REPORT = "report_listens_to_youtube"
    }
}
