package fr.ytmusicnative.app.offline

import android.net.Uri
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.player.LocalMediaResolver
import fr.ytmusicnative.app.player.PlaybackEvent
import fr.ytmusicnative.app.ui.common.DownloadActions
import fr.ytmusicnative.app.ui.common.DownloadMenuEntry
import fr.ytmusicnative.app.ui.settings.AppSettings
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import uniffi.ytm_mobile.Lyrics
import uniffi.ytm_mobile.Track

/**
 * Initialisation du hors ligne, appelée une fois par `YtmApp.onCreate` :
 *
 * * téléchargements ([DownloadManager], [DownloadStore] dans `files/downloads/`) et source
 *   locale de lecture (`graph.localMediaResolver`) : un titre téléchargé se lit depuis son
 *   fichier, sans réseau ;
 * * entrées du menu des titres (`DownloadActions` de `ui/common`, défini par la tâche
 *   bibliothèque) ;
 * * historique local (événements `Listened`) ;
 * * réglages enregistrés ([AppSettings]) et état du réseau ([NetworkMonitor]).
 */
object OfflineModule {
    @Volatile
    private var state: State? = null

    private class State(
        val downloads: DownloadManager,
        val history: LocalHistoryStore,
        val network: NetworkMonitor,
        val settings: AppSettings,
        @Volatile var startOffline: Boolean,
    )

    fun install(graph: AppGraph) {
        if (state != null) return
        val app = graph.app
        val settings = AppSettings(app).also { it.applyTo(graph) }
        val network = NetworkMonitor(app)
        val store = DownloadStore(File(app.filesDir, "downloads"))
        val downloads = DownloadManager(app, graph, store, network)
        val history = LocalHistoryStore(File(app.filesDir, "history.json"))
        state = State(downloads, history, network, settings, startOffline = !network.online.value)

        graph.localMediaResolver = LocalMediaResolver { id -> store.audioFile(id)?.takeIf { it.isFile }?.let(Uri::fromFile) }
        DownloadActions.install(MenuActions(downloads))

        graph.appScope.launch {
            graph.playbackEvents.collect { ev ->
                if (ev is PlaybackEvent.TrackEnded) {
                    // Statistiques : temps réellement écouté (le cœur ignore moins de 10 s).
                    val core = graph.core.value
                    launch(Dispatchers.IO) { runCatching { core.recordPlay(ev.track, ev.playedSecs, ev.startedAtMs) } }
                }
                if (ev is PlaybackEvent.Listened) {
                    val entry = HistoryEntry(TrackJson.of(ev.track), ev.startedAtMs)
                    launch(Dispatchers.IO) { history.add(entry) }
                }
            }
        }
    }

    private fun require(): State = checkNotNull(state) { "OfflineModule.install non appelé" }

    val downloads: DownloadManager get() = require().downloads

    /** Pour le worker (processus relancé par WorkManager : `install` a lieu dans `YtmApp`). */
    internal fun downloadsOrNull(): DownloadManager? = state?.downloads

    val history: LocalHistoryStore get() = require().history

    val network: NetworkMonitor get() = require().network

    val settings: AppSettings get() = require().settings

    /** Télécharge des titres (« Tout télécharger ») ; déjà téléchargés ou en cours ignorés. */
    fun downloadAll(tracks: List<Track>) = downloads.enqueue(tracks)

    /** Paroles enregistrées d'un titre téléchargé (lecture hors ligne), sinon `null`. Bloquant. */
    fun savedLyrics(videoId: String): Lyrics? = state?.downloads?.store?.lyrics(videoId)

    /**
     * Vrai une seule fois si l'application a démarré sans réseau : l'interface ouvre alors
     * l'onglet Téléchargements.
     */
    fun consumeStartOffline(): Boolean {
        val s = state ?: return false
        val v = s.startOffline
        s.startOffline = false
        return v
    }
}

/** Entrée « téléchargement » du menu des titres. */
private class MenuActions(private val downloads: DownloadManager) : DownloadActions {
    override fun menuEntry(track: Track): DownloadMenuEntry {
        val id = track.videoId
        if (downloads.store.isDownloaded(id)) return DownloadMenuEntry("Supprimer le téléchargement")
        return when (downloads.active.value.firstOrNull { it.track.videoId == id }?.state) {
            JobState.Queued, is JobState.Running -> DownloadMenuEntry("Annuler le téléchargement")
            is JobState.Failed -> DownloadMenuEntry("Réessayer le téléchargement")
            null -> DownloadMenuEntry("Télécharger", enabled = DownloadStore.isSafeId(id))
        }
    }

    override fun onMenuAction(track: Track) {
        val id = track.videoId
        if (downloads.store.isDownloaded(id)) {
            downloads.delete(id)
            return
        }
        when (downloads.active.value.firstOrNull { it.track.videoId == id }?.state) {
            JobState.Queued, is JobState.Running -> downloads.cancel(id)
            is JobState.Failed, null -> downloads.enqueue(listOf(track))
        }
    }
    // « Tout télécharger » : OfflineModule.downloadAll(tracks) (pas de méthode homonyme ici, pour
    // ne pas entrer en conflit avec une éventuelle méthode par défaut de DownloadActions).
}
