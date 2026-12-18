package fr.ytmusicnative.app.ui.lyrics

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.util.userMessage
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Lyrics
import uniffi.ytm_mobile.Track
import uniffi.ytm_mobile.normalizeGeniusUrl

/** Saisie du lien Genius manuel. */
data class LinkForm(val open: Boolean = false, val busy: Boolean = false, val error: String? = null)

/** Paroles du titre en cours (`YtmCore.lyrics`), rechargées à chaque changement de titre. */
class LyricsViewModel(private val graph: AppGraph) : ViewModel() {
    private val _lyrics = MutableStateFlow<LoadState<Lyrics?>>(LoadState.Idle)
    val lyrics: StateFlow<LoadState<Lyrics?>> = _lyrics.asStateFlow()
    private val _link = MutableStateFlow(LinkForm())
    val link: StateFlow<LinkForm> = _link.asStateFlow()

    private var track: Track? = null
    private var job: Job? = null

    init {
        viewModelScope.launch {
            graph.player.state
                .map { it.current }
                .distinctUntilChanged { a, b -> a?.videoId == b?.videoId }
                .collect { t ->
                    track = t
                    _link.value = LinkForm()
                    load()
                }
        }
    }

    fun retry() = load()

    private fun load() {
        job?.cancel()
        val t = track
        if (t == null) {
            _lyrics.value = LoadState.Idle
            return
        }
        job = viewModelScope.launch {
            _lyrics.value = LoadState.Loading
            val core = graph.core.value
            _lyrics.value = try {
                LoadState.Ready(withContext(Dispatchers.IO) { core.lyrics(t) })
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                LoadState.Error(e.userMessage())
            }
        }
    }

    fun toggleLinkForm() {
        val l = _link.value
        if (!l.busy) _link.value = l.copy(open = !l.open, error = null)
    }

    /** Lien Genius saisi pour le titre en cours : vérifié, téléchargé, retenu par le cœur. */
    fun setGeniusLink(input: String) {
        val t = track ?: return
        if (_link.value.busy) return
        val text = LyricsLogic.pastedLink(input)
        if (text.isEmpty()) {
            _link.value = _link.value.copy(open = true, error = "Collez le lien de la page Genius du titre.")
            return
        }
        _link.value = LinkForm(open = true, busy = true)
        job?.cancel()
        job = viewModelScope.launch {
            val core = graph.core.value
            try {
                val l = withContext(Dispatchers.IO) {
                    val url = normalizeGeniusUrl(text)
                    core.setGeniusLink(t.videoId, url)
                }
                if (track?.videoId != t.videoId) return@launch
                _lyrics.value = LoadState.Ready(l)
                _link.value = LinkForm()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (track?.videoId == t.videoId) _link.value = LinkForm(open = true, error = e.userMessage())
            }
        }
    }

    /** Oublie le lien manuel du titre en cours et recharge les paroles automatiques. */
    fun forgetGeniusLink() {
        val t = track ?: return
        viewModelScope.launch {
            val core = graph.core.value
            withContext(Dispatchers.IO) { core.forgetGeniusLink(t.videoId) }
            if (track?.videoId == t.videoId) load()
        }
    }
}
