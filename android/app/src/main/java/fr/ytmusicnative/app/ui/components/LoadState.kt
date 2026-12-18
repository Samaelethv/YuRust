package fr.ytmusicnative.app.ui.components

/** État d'un chargement réseau d'écran. */
sealed interface LoadState<out T> {
    data object Idle : LoadState<Nothing>
    data object Loading : LoadState<Nothing>
    data class Error(val message: String) : LoadState<Nothing>
    data class Ready<T>(val value: T) : LoadState<T>
}
