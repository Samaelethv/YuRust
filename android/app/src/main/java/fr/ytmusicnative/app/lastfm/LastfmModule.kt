package fr.ytmusicnative.app.lastfm

import android.util.Log
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.offline.OfflineModule
import fr.ytmusicnative.app.offline.readTextOrNull
import fr.ytmusicnative.app.offline.writeTextAtomically
import fr.ytmusicnative.app.player.PlaybackEvent
import java.io.File
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.builtins.ListSerializer
import uniffi.ytm_mobile.Track

/**
 * Scrobbling Last.fm, installé par `YtmApp.onCreate` : « now playing » au début d'un titre,
 * scrobble à sa fin si la règle est atteinte ([ScrobbleRule] : > 30 s et moitié ou 4 min
 * réellement écoutées). Les écoutes passent par une file persistée (`lastfm_queue.json`,
 * 500 au plus) envoyée par lots de 50, au démarrage, après chaque écoute et au retour du
 * réseau : les écoutes hors ligne sont envoyées plus tard. Réglages et secrets chiffrés
 * ([LastfmCredentialsStore]) ; ni clé, ni secret, ni session dans les journaux.
 */
object LastfmModule {
    private const val TAG = "Lastfm"
    private const val RETRY_DELAY_MS = 60_000L

    private lateinit var store: LastfmCredentialsStore
    private lateinit var queueFile: File

    /** Une seule opération Last.fm à la fois (file, réglages). */
    @OptIn(ExperimentalCoroutinesApi::class)
    private val io: CoroutineDispatcher = Dispatchers.IO.limitedParallelism(1)

    private val _settings = MutableStateFlow(LastfmSettings())
    val settings: StateFlow<LastfmSettings> = _settings.asStateFlow()

    private val _queue = MutableStateFlow<List<QueuedScrobble>>(emptyList())

    /** Écoutes en attente d'envoi. */
    val queue: StateFlow<List<QueuedScrobble>> = _queue.asStateFlow()

    private val _sessionInvalid = MutableStateFlow(false)

    /** La session a été refusée (erreur 9) : compte déconnecté, à signaler dans l'écran. */
    val sessionInvalid: StateFlow<Boolean> = _sessionInvalid.asStateFlow()

    private val _lastError = MutableStateFlow<String?>(null)

    /** Dernier échec d'envoi (temporaire), pour information. */
    val lastError: StateFlow<String?> = _lastError.asStateFlow()

    @Volatile
    private var nextFlushAtMs = 0L

    /** Titre en cours : durée connue au démarrage (pour la règle). */
    private data class Current(val videoId: String, val startedAtMs: Long, val durationSecs: Double?)

    @Volatile
    private var current: Current? = null

    private var installed = false

    fun install(graph: AppGraph) {
        if (installed) return
        installed = true
        store = LastfmCredentialsStore(graph.app)
        queueFile = File(graph.app.filesDir, "lastfm_queue.json")
        _settings.value = store.load()
        _queue.value = queueFile.readTextOrNull()?.let {
            runCatching { LastfmResponse.json.decodeFromString(ListSerializer(QueuedScrobble.serializer()), it) }.getOrNull()
        }.orEmpty().takeLast(ScrobbleQueue.QUEUE_MAX)

        graph.appScope.launch {
            graph.playbackEvents.collect { ev ->
                when (ev) {
                    is PlaybackEvent.TrackStarted -> {
                        val dur = ev.durationMs?.takeIf { it > 0 }?.let { it / 1000.0 } ?: ev.track.durationSecs?.toDouble()
                        current = Current(ev.track.videoId, ev.startedAtMs, dur)
                        launch(io) {
                            nowPlaying(ev.track, dur)
                            flush(force = false)
                        }
                    }
                    is PlaybackEvent.TrackEnded -> {
                        val c = current?.takeIf { it.videoId == ev.track.videoId && it.startedAtMs == ev.startedAtMs }
                        val dur = c?.durationSecs ?: ev.track.durationSecs?.toDouble()
                        if (c != null) current = null
                        if (ScrobbleRule.qualifies(dur, ev.playedSecs)) {
                            launch(io) { scrobble(ev.track, dur, ev.startedAtMs) }
                        }
                    }
                    else -> {}
                }
            }
        }
        // Retour du réseau : envoi immédiat de la file (écoutes faites hors ligne).
        graph.appScope.launch {
            OfflineModule.network.online.filter { it }.collect {
                launch(io) { flush(force = true) }
            }
        }
    }

    // ------------------------------------------------------------ réglages

    /** Modifie et enregistre les réglages (chiffrés). */
    suspend fun update(transform: (LastfmSettings) -> LastfmSettings) = withContext(io) {
        val next = transform(_settings.value)
        _settings.value = next
        try {
            store.save(next)
        } catch (e: Exception) {
            Log.w(TAG, "réglages Last.fm non enregistrés (${e.javaClass.simpleName})")
        }
        if (next.connected) _sessionInvalid.value = false
        flush(force = true)
    }

    /** Déconnexion : session effacée (la clé et le secret restent pour se reconnecter). */
    suspend fun disconnect() {
        _sessionInvalid.value = false
        update { it.copy(sessionKey = null, username = null) }
    }

    // ------------------------------------------------------------ authentification (bureau)

    /** `auth.getToken` : jeton à faire autoriser dans le navigateur ([lastfmAuthUrl]). */
    suspend fun requestToken(apiKey: String, secret: String): String = withContext(Dispatchers.IO) {
        val v = LastfmHttp.call("auth.getToken", emptyMap(), apiKey, secret)
        LastfmResponse.str(v, "token") ?: throw LastfmError.Retry("réponse Last.fm inattendue (pas de jeton)")
    }

    /**
     * `auth.getSession` une fois le jeton autorisé : enregistre la session et le nom.
     * [LastfmError.Api] 14 : pas encore autorisé ; 15 : jeton expiré.
     */
    suspend fun completeSession(apiKey: String, secret: String, token: String): String {
        val (sk, name) = withContext(Dispatchers.IO) {
            val v = LastfmHttp.call("auth.getSession", mapOf("token" to token), apiKey, secret)
            val s = v["session"]
            val name = LastfmResponse.str(s, "name")
            val key = LastfmResponse.str(s, "key")
            if (name == null || key == null) throw LastfmError.Retry("réponse Last.fm inattendue (pas de session)")
            key to name
        }
        update { it.copy(apiKey = apiKey, apiSecret = secret, sessionKey = sk, username = name, enabled = true) }
        return name
    }

    // ------------------------------------------------------------ scrobble (sur `io`)

    private fun credentials(): LastfmSettings? = _settings.value.takeIf { it.connected && it.enabled }

    private fun nowPlaying(track: Track, durationSecs: Double?) {
        val s = credentials() ?: return
        if (!OfflineModule.network.online.value) return
        val artist = ScrobbleQueue.firstArtist(track) ?: return
        val p = linkedMapOf("sk" to s.sessionKey!!, "artist" to artist, "track" to track.title)
        track.album?.name?.takeIf { it.isNotEmpty() }?.let { p["album"] = it }
        durationSecs?.takeIf { it > 0 }?.let { p["duration"] = Math.round(it).toString() }
        try {
            LastfmHttp.call("track.updateNowPlaying", p, s.apiKey, s.apiSecret)
        } catch (e: LastfmError.InvalidSession) {
            invalidSession()
        } catch (e: Exception) {
            // Sans conséquence : le scrobble suivra.
        }
    }

    private fun scrobble(track: Track, durationSecs: Double?, startedAtMs: Long) {
        if (credentials() == null) return
        val item = ScrobbleQueue.queuedFrom(track, durationSecs, startedAtMs) ?: return
        setQueue(ScrobbleQueue.pushCapped(_queue.value, item))
        flush(force = false)
    }

    private fun setQueue(q: List<QueuedScrobble>) {
        _queue.value = q
        try {
            if (q.isEmpty()) queueFile.delete()
            else queueFile.writeTextAtomically(LastfmResponse.json.encodeToString(ListSerializer(QueuedScrobble.serializer()), q))
        } catch (e: Exception) {
            Log.w(TAG, "file Last.fm non enregistrée (${e.javaClass.simpleName})")
        }
    }

    /** Envoie la file par lots ; s'arrête au premier échec temporaire (nouvel essai plus tard). */
    private fun flush(force: Boolean) {
        if (_queue.value.isEmpty()) return
        if (!force && System.currentTimeMillis() < nextFlushAtMs) return
        val s = credentials() ?: return
        if (!OfflineModule.network.online.value) return
        while (_queue.value.isNotEmpty()) {
            val batch = _queue.value.take(ScrobbleQueue.BATCH_SIZE)
            try {
                LastfmHttp.call("track.scrobble", ScrobbleQueue.scrobbleParams(batch, s.sessionKey!!), s.apiKey, s.apiSecret)
                setQueue(_queue.value.drop(batch.size))
                nextFlushAtMs = 0
                _lastError.value = null
            } catch (e: LastfmError.Retry) {
                Log.i(TAG, "envoi reporté, ${_queue.value.size} écoute(s) en file")
                nextFlushAtMs = System.currentTimeMillis() + RETRY_DELAY_MS
                _lastError.value = e.message
                return
            } catch (e: LastfmError.InvalidSession) {
                invalidSession()
                return
            } catch (e: LastfmError.Api) {
                // Lot refusé définitivement : abandonné pour ne pas bloquer la file.
                Log.w(TAG, "lot de ${batch.size} écoute(s) refusé (code ${e.code})")
                _lastError.value = e.message
                setQueue(_queue.value.drop(batch.size))
            }
        }
    }

    /** Erreur 9 : déconnexion propre. */
    private fun invalidSession() {
        val next = _settings.value.copy(sessionKey = null, username = null)
        _settings.value = next
        runCatching { store.save(next) }
        _sessionInvalid.value = true
        Log.w(TAG, "session invalide, compte déconnecté")
    }
}
