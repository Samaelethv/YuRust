package fr.ytmusicnative.app.offline

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Accès au réseau (Wi-Fi, données mobiles, Ethernet…) : réseau par défaut avec la capacité
 * Internet. Sert au bandeau « Hors ligne », à l'ouverture sur Téléchargements et à l'envoi
 * de la file Last.fm au retour du réseau.
 */
class NetworkMonitor(context: Context) {
    private val cm = context.getSystemService(ConnectivityManager::class.java)
    private val _online = MutableStateFlow(currentlyOnline())

    /** Vrai quand un réseau avec accès Internet est disponible. */
    val online: StateFlow<Boolean> = _online.asStateFlow()

    init {
        try {
            cm?.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                    _online.value = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                }

                override fun onLost(network: Network) {
                    _online.value = currentlyOnline()
                }
            })
        } catch (_: Exception) {
            // Trop de rappels enregistrés (improbable) : l'état initial reste valable.
        }
    }

    private fun currentlyOnline(): Boolean {
        val cm = cm ?: return true
        return try {
            val caps = cm.getNetworkCapabilities(cm.activeNetwork ?: return false) ?: return false
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        } catch (_: Exception) {
            true
        }
    }
}
