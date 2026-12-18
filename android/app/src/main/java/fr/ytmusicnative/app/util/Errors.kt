package fr.ytmusicnative.app.util

import uniffi.ytm_mobile.YtmException

/**
 * Message lisible d'une erreur, à afficher à l'utilisateur. Les erreurs du cœur Rust portent
 * déjà un message sans URL ni cookie (`reason`).
 */
fun Throwable.userMessage(): String = when (this) {
    is YtmException.LoginRequired -> reason
    is YtmException.Network -> reason
    is YtmException.NotFound -> reason
    is YtmException.InvalidInput -> reason
    is YtmException.Api -> reason
    else -> cause?.takeIf { it is YtmException }?.userMessage()
        ?: message?.takeIf { it.isNotBlank() }
        ?: javaClass.simpleName
}
