package fr.ytmusicnative.app.player

import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.ui.common.toast
import fr.ytmusicnative.app.util.userMessage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.LikeStatus
import uniffi.ytm_mobile.Track

/**
 * Ce que l'app sait des « J'aime » (pur, testable) :
 * - [liked] : titres de la playlist « Titres aimés » du compte, chargée au démarrage ;
 * - [overrides] : choix faits dans l'app depuis, prioritaires (vrai = aimé).
 */
data class LikeState(
    val liked: Set<String> = emptySet(),
    val overrides: Map<String, Boolean> = emptyMap(),
) {
    /** [fromTrack] : statut porté par le titre lui-même (réponses de l'API), en dernier recours. */
    fun isLiked(videoId: String, fromTrack: LikeStatus = LikeStatus.INDIFFERENT): Boolean =
        overrides[videoId] ?: (videoId in liked || fromTrack == LikeStatus.LIKE)

    fun with(videoId: String, like: Boolean): LikeState = copy(overrides = overrides + (videoId to like))
}

/** « J'aime » des titres : état partagé par le lecteur et les menus, envoi au compte. */
class LikeStore(private val graph: AppGraph) {
    private val _state = MutableStateFlow(LikeState())
    val state: StateFlow<LikeState> = _state.asStateFlow()

    init {
        // Un nouveau cœur est créé à chaque connexion / déconnexion : on recharge la liste.
        graph.appScope.launch {
            graph.core.collect { core ->
                _state.value = LikeState()
                if (!graph.isLoggedIn) return@collect
                val ids = runCatching {
                    withContext(Dispatchers.IO) {
                        var page = core.likedSongs()
                        val ids = page.tracks.mapTo(HashSet()) { it.videoId }
                        // Pages suivantes (limitées : ~100 titres par page).
                        var pages = 1
                        while (pages < MAX_PAGES) {
                            val token = page.continuation ?: break
                            page = core.playlistContinuation(token)
                            page.tracks.mapTo(ids) { it.videoId }
                            pages++
                        }
                        ids
                    }
                }.getOrNull() ?: return@collect
                _state.update { it.copy(liked = ids) }
            }
        }
    }

    fun isLiked(track: Track): Boolean = _state.value.isLiked(track.videoId, track.likeStatus)

    /** Aime le titre, ou retire le « J'aime » s'il est déjà aimé. */
    fun toggle(track: Track) {
        if (!graph.isLoggedIn) {
            graph.toast("Connecte-toi pour aimer des titres.")
            return
        }
        val before = _state.value
        val like = !before.isLiked(track.videoId, track.likeStatus)
        _state.value = before.with(track.videoId, like)
        val core = graph.core.value
        graph.appScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    core.rate(track.videoId, if (like) LikeStatus.LIKE else LikeStatus.INDIFFERENT)
                }
                graph.toast(if (like) "Ajouté aux titres aimés" else "Retiré des titres aimés")
            } catch (e: Exception) {
                _state.update { it.with(track.videoId, !like) }
                graph.toast("« J'aime » non enregistré : ${e.userMessage()}")
            }
        }
    }

    private companion object {
        const val MAX_PAGES = 30
    }
}
