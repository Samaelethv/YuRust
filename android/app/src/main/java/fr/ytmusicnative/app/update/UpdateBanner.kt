package fr.ytmusicnative.app.update

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/** Bannière en haut de l'app quand une nouvelle version est disponible. */
@Composable
fun UpdateBanner() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val state by AppUpdater.state.collectAsStateWithLifecycle()
    LaunchedEffect(Unit) { AppUpdater.checkOnce() }

    val (text, button) = when (val s = state) {
        UpdateState.Hidden -> return
        is UpdateState.Available -> "YuRust ${s.release.version} est disponible." to "Installer"
        is UpdateState.Downloading -> "Téléchargement de YuRust ${s.release.version}… ${s.percent} %" to null
        is UpdateState.NeedsPermission ->
            "Autorise YuRust à installer des applis, puis reviens et appuie sur Continuer." to "Continuer"
        is UpdateState.Failed -> "Mise à jour impossible : ${s.message}" to "Réessayer"
    }
    Surface(
        color = MaterialTheme.colorScheme.primary.copy(alpha = 0.22f),
        contentColor = MaterialTheme.colorScheme.onSurface,
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
            Text(text, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
            val s = state
            if (s is UpdateState.Downloading) {
                LinearProgressIndicator(
                    progress = { s.percent / 100f },
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                )
            }
            if (button != null) {
                Row(
                    Modifier.fillMaxWidth().padding(top = 6.dp),
                    horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextButton(onClick = AppUpdater::dismiss) { Text("Plus tard") }
                    Button(onClick = { scope.launch { AppUpdater.install(context) } }) { Text(button) }
                }
            }
        }
    }
}
