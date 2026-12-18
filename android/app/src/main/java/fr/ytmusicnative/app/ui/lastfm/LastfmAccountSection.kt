package fr.ytmusicnative.app.ui.lastfm

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.lastfm.LASTFM_CREATE_KEY_URL
import fr.ytmusicnative.app.lastfm.LastfmError
import fr.ytmusicnative.app.lastfm.LastfmKeys
import fr.ytmusicnative.app.lastfm.LastfmModule
import fr.ytmusicnative.app.lastfm.lastfmAuthUrl
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** Étapes de la connexion (autorisation « application de bureau » : jeton → navigateur → session). */
sealed interface AuthStep {
    data object Idle : AuthStep
    data object GettingToken : AuthStep
    /** Jeton obtenu, navigateur ouvert : en attente de l'autorisation. */
    data class WaitingUser(val token: String) : AuthStep
    data object GettingSession : AuthStep
}

/** Saisie de la clé / du secret et connexion Last.fm (survit à l'aller-retour dans le navigateur). */
class LastfmAuthViewModel : ViewModel() {
    private val _apiKey = MutableStateFlow(LastfmModule.settings.value.apiKey)
    val apiKey: StateFlow<String> = _apiKey.asStateFlow()
    private val _secret = MutableStateFlow(LastfmModule.settings.value.apiSecret)
    val secret: StateFlow<String> = _secret.asStateFlow()
    private val _step = MutableStateFlow<AuthStep>(AuthStep.Idle)
    val step: StateFlow<AuthStep> = _step.asStateFlow()
    private val _message = MutableStateFlow<String?>(null)
    val message: StateFlow<String?> = _message.asStateFlow()

    /** Champs nettoyés à la saisie : seuls les caractères alphanumériques ASCII restent. */
    fun setApiKey(v: String) {
        _apiKey.value = LastfmKeys.clean(v)
    }

    fun setSecret(v: String) {
        _secret.value = LastfmKeys.clean(v)
    }

    fun connect(openUrl: (String) -> Unit) {
        val key = _apiKey.value
        val secret = _secret.value
        _message.value = null
        _step.value = AuthStep.GettingToken
        viewModelScope.launch {
            try {
                val token = LastfmModule.requestToken(key, secret)
                _step.value = AuthStep.WaitingUser(token)
                openUrl(lastfmAuthUrl(key, token))
            } catch (e: LastfmError.Api) {
                _step.value = AuthStep.Idle
                _message.value = if (e.code == 10 || e.code == 26) {
                    "Clé API refusée par Last.fm : vérifiez la clé."
                } else if (e.code == 13) {
                    "Signature refusée : vérifiez le secret partagé."
                } else {
                    "Connexion impossible : ${e.message}"
                }
            } catch (e: Exception) {
                _step.value = AuthStep.Idle
                _message.value = "Connexion impossible : ${e.message}"
            }
        }
    }

    fun reopen(openUrl: (String) -> Unit) {
        val s = _step.value as? AuthStep.WaitingUser ?: return
        openUrl(lastfmAuthUrl(_apiKey.value, s.token))
    }

    /** « J'ai autorisé » ou retour dans l'application (`quiet` : pas de message si pas encore autorisé). */
    fun finish(quiet: Boolean = false) {
        val s = _step.value as? AuthStep.WaitingUser ?: return
        _step.value = AuthStep.GettingSession
        viewModelScope.launch {
            try {
                LastfmModule.completeSession(_apiKey.value, _secret.value, s.token)
                _step.value = AuthStep.Idle
                _message.value = null
            } catch (e: LastfmError.Api) {
                when (e.code) {
                    14 -> {
                        _step.value = s
                        if (!quiet) _message.value = "Autorisation pas encore reçue : validez l'accès dans le navigateur, puis réessayez."
                    }
                    15 -> {
                        _step.value = AuthStep.Idle
                        _message.value = "Le jeton a expiré : relancez la connexion."
                    }
                    else -> {
                        _step.value = s
                        _message.value = "Échec : ${e.message}. Réessayez."
                    }
                }
            } catch (e: Exception) {
                _step.value = s
                if (!quiet) _message.value = "Échec : ${e.message}. Réessayez."
            }
        }
    }

    fun cancel() {
        _step.value = AuthStep.Idle
        _message.value = null
    }
}

/**
 * Compte Last.fm : « Connecté en tant que … », scrobble actif, déconnexion ; sinon saisie de la
 * clé API et du secret (nettoyés, avertissement s'ils ne font pas 32 caractères hexadécimaux) et
 * autorisation dans le navigateur. Utilisé par l'écran Last.fm et les Paramètres.
 */
@Composable
fun LastfmAccountSection(modifier: Modifier = Modifier) {
    val vm: LastfmAuthViewModel = viewModel()
    val settings by LastfmModule.settings.collectAsStateWithLifecycle()
    val queue by LastfmModule.queue.collectAsStateWithLifecycle()
    val invalid by LastfmModule.sessionInvalid.collectAsStateWithLifecycle()
    val scope = androidx.compose.runtime.rememberCoroutineScope()

    Column(modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (settings.connected) {
            Text("Connecté en tant que ${settings.username ?: "?"}", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Scrobbler mes écoutes", modifier = Modifier.weight(1f))
                Switch(
                    checked = settings.enabled,
                    onCheckedChange = { on -> scope.launch { LastfmModule.update { it.copy(enabled = on) } } },
                )
            }
            if (queue.isNotEmpty()) {
                Text(
                    "${queue.size} écoute(s) en attente d'envoi (envoyées au retour du réseau).",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            OutlinedButton(onClick = { scope.launch { LastfmModule.disconnect() } }) { Text("Se déconnecter de Last.fm") }
        } else {
            ConnectForm(vm, invalid)
        }
    }
}

@Composable
private fun ConnectForm(vm: LastfmAuthViewModel, invalid: Boolean) {
    val apiKey by vm.apiKey.collectAsStateWithLifecycle()
    val secret by vm.secret.collectAsStateWithLifecycle()
    val step by vm.step.collectAsStateWithLifecycle()
    val message by vm.message.collectAsStateWithLifecycle()
    val uri = LocalUriHandler.current
    val open: (String) -> Unit = { url -> runCatching { uri.openUri(url) } }

    // Retour du navigateur : on tente la session sans attendre « J'ai autorisé ».
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) vm.finish(quiet = true) }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }

    if (invalid) {
        Text(
            "La session Last.fm n'est plus valide : le compte a été déconnecté. Reconnectez-le.",
            color = MaterialTheme.colorScheme.error,
            style = MaterialTheme.typography.bodyMedium,
        )
    }
    Text(
        "Créez une clé API sur last.fm (« Create API account »), puis copiez la clé et le secret partagé ci-dessous.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    TextButton(onClick = { open(LASTFM_CREATE_KEY_URL) }) { Text("Créer une clé API Last.fm") }
    OutlinedTextField(
        value = apiKey,
        onValueChange = vm::setApiKey,
        label = { Text("Clé API") },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii, autoCorrectEnabled = false),
        modifier = Modifier.fillMaxWidth(),
    )
    OutlinedTextField(
        value = secret,
        onValueChange = vm::setSecret,
        label = { Text("Secret partagé") },
        singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
        modifier = Modifier.fillMaxWidth(),
    )
    val warnings = listOfNotNull(
        LastfmKeys.warning("La clé API", apiKey),
        LastfmKeys.warning("Le secret partagé", secret),
        LastfmKeys.sameWarning(apiKey, secret),
    )
    for (w in warnings) {
        Text(w, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
    }
    val hasKeys = apiKey.isNotEmpty() && secret.isNotEmpty()
    when (val s = step) {
        AuthStep.Idle -> Button(onClick = { vm.connect(open) }, enabled = hasKeys) { Text("Connecter Last.fm") }
        AuthStep.GettingToken, AuthStep.GettingSession -> Row(verticalAlignment = Alignment.CenterVertically) {
            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            Spacer(Modifier.width(12.dp))
            Text(if (s == AuthStep.GettingToken) "Demande d'autorisation…" else "Vérification…")
        }
        is AuthStep.WaitingUser -> {
            Text("Autorisez l'accès dans le navigateur, puis revenez ici.", style = MaterialTheme.typography.bodyMedium)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { vm.finish() }) { Text("J'ai autorisé") }
                OutlinedButton(onClick = { vm.reopen(open) }) { Text("Rouvrir") }
                TextButton(onClick = vm::cancel) { Text("Annuler") }
            }
        }
    }
    message?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
}
