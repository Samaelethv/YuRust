package fr.ytmusicnative.app.ui.library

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
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.YtmCore

/**
 * Chargement d'une page par le cœur (`load`, sur `Dispatchers.IO`), relancé quand le cœur
 * change (connexion / déconnexion). `errorPrefix` : début du message d'erreur.
 */
class CoreLoadViewModel<T>(
    private val graph: AppGraph,
    private val errorPrefix: String,
    private val load: (YtmCore) -> T,
) : ViewModel() {
    private val _state = MutableStateFlow<LoadState<T>>(LoadState.Loading)
    val state: StateFlow<LoadState<T>> = _state.asStateFlow()
    private val _refreshing = MutableStateFlow(false)
    val refreshing: StateFlow<Boolean> = _refreshing.asStateFlow()
    private var job: Job? = null

    init {
        viewModelScope.launch { graph.core.collect { reload(spinner = true) } }
    }

    /** Recharge ; `spinner` : remplace le contenu par l'indicateur de chargement. */
    fun reload(spinner: Boolean = false) {
        job?.cancel()
        job = viewModelScope.launch {
            if (spinner || _state.value !is LoadState.Ready) _state.value = LoadState.Loading
            _refreshing.value = !spinner
            val core = graph.core.value
            _state.value = try {
                LoadState.Ready(withContext(Dispatchers.IO) { load(core) })
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                LoadState.Error("$errorPrefix : ${e.userMessage()}")
            }
            _refreshing.value = false
        }
    }
}
