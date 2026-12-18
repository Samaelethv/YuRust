package fr.ytmusicnative.app

import android.app.Application
import android.webkit.CookieManager
import android.webkit.WebStorage
import androidx.compose.runtime.staticCompositionLocalOf
import fr.ytmusicnative.app.auth.AuthSession
import fr.ytmusicnative.app.auth.SessionStore
import fr.ytmusicnative.app.player.LocalMediaResolver
import fr.ytmusicnative.app.player.PlaybackEvent
import fr.ytmusicnative.app.player.PlayerController
import fr.ytmusicnative.app.player.StreamUrlCache
import fr.ytmusicnative.app.player.TrackRegistry
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import uniffi.ytm_mobile.Cookie
import uniffi.ytm_mobile.StreamInfo
import uniffi.ytm_mobile.YtmCore

/**
 * Objets partagés de l'application (un par processus, créé par [YtmApp]) : cœur Rust, session,
 * lecteur, points d'extension. Dans Compose : `LocalAppGraph.current`.
 */
class AppGraph(val app: Application) {
    /** Portée de l'application (thread principal), pour les tâches qui survivent aux écrans. */
    val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val sessionStore = SessionStore(app)
    private val _session = MutableStateFlow(sessionStore.load())

    /** Session Google (null : non connecté). Ne jamais journaliser son contenu. */
    val session: StateFlow<AuthSession?> = _session.asStateFlow()

    /** Dossier de données du cœur (cache du player YouTube, liens Genius). */
    val coreDataDir: File = File(app.filesDir, "ytm").apply { mkdirs() }

    private val _core = MutableStateFlow(createCore(_session.value))

    /**
     * Cœur Rust partagé (`YtmCore`, bloquant : appeler sur `Dispatchers.IO`). Remplacé à la
     * connexion / déconnexion : relire `core.value` à chaque appel, ou collecter le flux pour
     * recharger un écran.
     */
    val core: StateFlow<YtmCore> = _core.asStateFlow()

    /** Titres complets de la file (partagés entre le service et l'interface). */
    val tracks = TrackRegistry()

    /** Flux résolus encore valides. */
    val streamCache = StreamUrlCache<StreamInfo>({ it.expiresAt })

    /**
     * Source locale de lecture (titres téléchargés) : installée par la tâche hors ligne
     * (`offline/OfflineModule.install`). Par défaut : toujours le réseau.
     */
    @Volatile
    var localMediaResolver: LocalMediaResolver = LocalMediaResolver.None

    /**
     * Remonter les écoutes à l'historique YouTube (compte connecté). Réglage modifiable par
     * l'écran Paramètres ; vrai par défaut, comme le bureau.
     */
    @Volatile
    var reportListensToYoutube: Boolean = true

    private val _playbackEvents = MutableSharedFlow<PlaybackEvent>(
        extraBufferCapacity = 64,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )

    /** Événements de lecture du service (historique local, Last.fm…). */
    val playbackEvents: SharedFlow<PlaybackEvent> = _playbackEvents.asSharedFlow()

    /** Commandes de lecture pour les écrans. */
    val player: PlayerController by lazy { PlayerController(app, this) }

    /** « J'aime » des titres (lecteur, menus), chargés depuis le compte. */
    val likes: fr.ytmusicnative.app.player.LikeStore by lazy { fr.ytmusicnative.app.player.LikeStore(this) }

    fun emit(event: PlaybackEvent) {
        _playbackEvents.tryEmit(event)
    }

    val isLoggedIn: Boolean get() = _session.value != null

    /** Enregistre (chiffrée) la session capturée par l'écran de connexion. */
    fun login(session: AuthSession) {
        require(session.isAuthenticated) { "session non authentifiée" }
        sessionStore.save(session)
        _session.value = session
        streamCache.clear()
        _core.value = createCore(session)
    }

    /** Déconnexion : session, clé, cookies et stockage du WebView effacés. */
    fun logout() {
        sessionStore.clear()
        _session.value = null
        streamCache.clear()
        _core.value = createCore(null)
        CookieManager.getInstance().run {
            removeAllCookies(null)
            flush()
        }
        WebStorage.getInstance().deleteAllData()
    }

    private fun createCore(session: AuthSession?): YtmCore = YtmCore(
        coreDataDir.absolutePath,
        session?.youtubeCookies?.map { Cookie(it.name, it.value) },
        session?.visitorData,
        session?.datasyncId,
    )
}

val LocalAppGraph = staticCompositionLocalOf<AppGraph> { error("AppGraph non fourni") }
