package fr.ytmusicnative.app.offline

import uniffi.ytm_mobile.Track

/** État d'un téléchargement non terminé. */
sealed interface JobState {
    data object Queued : JobState
    data class Running(val bytes: Long, val total: Long) : JobState
    data class Failed(val message: String) : JobState
}

/** Téléchargement en file, en cours ou en échec. */
data class ActiveDownload(val track: Track, val state: JobState)

/**
 * File des téléchargements (logique pure, comme `native/src/offline/downloader.rs`) : ordre
 * d'arrivée, un titre déjà téléchargé / en file / en cours est ignoré, un échec est relancé.
 * Non synchronisée : [DownloadManager] l'utilise sous verrou.
 */
class DownloadQueue {
    private val jobs = LinkedHashMap<String, ActiveDownload>()
    private val cancelled = HashSet<String>()

    /** Ajoute des titres ; renvoie le nombre ajouté. */
    fun enqueue(tracks: List<Track>, isDownloaded: (String) -> Boolean): Int {
        var added = 0
        for (t in tracks) {
            val id = t.videoId
            if (!DownloadStore.isSafeId(id) || isDownloaded(id)) continue
            when (jobs[id]?.state) {
                JobState.Queued, is JobState.Running -> continue
                else -> {}
            }
            cancelled.remove(id)
            jobs.remove(id) // un échec relancé repasse en fin de file
            jobs[id] = ActiveDownload(t, JobState.Queued)
            added++
        }
        return added
    }

    /** Prochain titre en file, passé « en cours ». */
    fun takeNext(): Track? {
        val next = jobs.values.firstOrNull { it.state == JobState.Queued } ?: return null
        jobs[next.track.videoId] = next.copy(state = JobState.Running(0, 0))
        return next.track
    }

    fun progress(id: String, bytes: Long, total: Long) {
        val j = jobs[id] ?: return
        if (j.state is JobState.Running) jobs[id] = j.copy(state = JobState.Running(bytes, total))
    }

    /**
     * Annule : un titre en file ou en échec disparaît ; un titre en cours est marqué (le
     * téléchargement s'arrête au prochain bloc, voir [isCancelled]).
     */
    fun cancel(id: String) {
        when (jobs[id]?.state) {
            JobState.Queued, is JobState.Failed -> jobs.remove(id)
            is JobState.Running -> cancelled += id
            null -> {}
        }
    }

    fun isCancelled(id: String) = id in cancelled

    /** Fin d'un téléchargement (réussi ou annulé) : retiré de la file. */
    fun finished(id: String) {
        jobs.remove(id)
        cancelled.remove(id)
    }

    fun failed(id: String, message: String) {
        val j = jobs[id] ?: return
        if (cancelled.remove(id)) jobs.remove(id) else jobs[id] = j.copy(state = JobState.Failed(message))
    }

    /** Interrompu (réseau perdu, travail arrêté par le système) : repasse en file. */
    fun requeue(id: String) {
        val j = jobs[id] ?: return
        if (cancelled.remove(id)) jobs.remove(id) else jobs[id] = j.copy(state = JobState.Queued)
    }

    /** Titres à reprendre après un redémarrage (en file ou en cours). */
    fun pendingTracks(): List<Track> =
        jobs.values.filter { it.state !is JobState.Failed }.map { it.track }

    fun hasQueued() = jobs.values.any { it.state == JobState.Queued }

    fun pendingCount() = jobs.values.count { it.state !is JobState.Failed }

    /** En cours d'abord, puis en file, puis échecs (ordre d'arrivée dans chaque groupe). */
    fun snapshot(): List<ActiveDownload> = jobs.values.sortedBy {
        when (it.state) {
            is JobState.Running -> 0
            JobState.Queued -> 1
            is JobState.Failed -> 2
        }
    }
}
