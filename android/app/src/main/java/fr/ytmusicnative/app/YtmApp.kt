package fr.ytmusicnative.app

import android.app.Application
import fr.ytmusicnative.app.lastfm.LastfmModule
import fr.ytmusicnative.app.offline.OfflineModule

class YtmApp : Application() {
    lateinit var graph: AppGraph
        private set

    override fun onCreate() {
        super.onCreate()
        graph = AppGraph(this)
        // Points d'extension des tâches « hors ligne » et « Last.fm » (sans toucher à ce fichier).
        OfflineModule.install(graph)
        LastfmModule.install(graph)
    }
}
