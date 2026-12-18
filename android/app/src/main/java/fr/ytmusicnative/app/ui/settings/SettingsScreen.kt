package fr.ytmusicnative.app.ui.settings

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import fr.ytmusicnative.app.BuildConfig
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.offline.OfflineModule
import fr.ytmusicnative.app.offline.formatBytes
import fr.ytmusicnative.app.ui.lastfm.LastfmAccountSection
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.coreVersion

/**
 * Route `settings` : Last.fm, remontée à l'historique YouTube, compte Google, téléchargements,
 * optimisation de batterie, version de l'application.
 */
@Composable
fun SettingsScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val context = LocalContext.current
    val session by graph.session.collectAsStateWithLifecycle()
    val downloads by OfflineModule.downloads.store.items.collectAsStateWithLifecycle()
    val settings = OfflineModule.settings
    var report by remember { mutableStateOf(settings.reportListensToYoutube) }
    var confirmLogout by remember { mutableStateOf(false) }
    var batteryExempt by remember { mutableStateOf(isIgnoringBatteryOptimizations(context)) }
    val coreVer = remember { runCatching { coreVersion() }.getOrDefault("?") }

    // Retour du réglage système : l'état de l'exemption a pu changer.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val obs = LifecycleEventObserver { _, e ->
            if (e == Lifecycle.Event.ON_RESUME) batteryExempt = isIgnoringBatteryOptimizations(context)
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }

    Column(Modifier.fillMaxSize().statusBarsPadding().verticalScroll(rememberScrollState())) {
        Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = nav::back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Retour") }
            Text("Paramètres", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
        }

        Section("Last.fm")
        LastfmAccountSection()

        Divider()
        Section("Compte Google")
        Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (session != null) {
                Text("Connecté à YouTube Music.", style = MaterialTheme.typography.bodyMedium)
                OutlinedButton(onClick = { confirmLogout = true }) { Text("Se déconnecter du compte Google") }
            } else {
                Text("Non connecté.", style = MaterialTheme.typography.bodyMedium)
                Button(onClick = nav::openLogin) { Text("Se connecter avec Google") }
            }
        }
        Row(
            Modifier.fillMaxWidth().clickable(enabled = session != null) {
                report = !report
                settings.reportListensToYoutube = report
                graph.reportListensToYoutube = report
            }.padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Checkbox(
                checked = report,
                enabled = session != null,
                onCheckedChange = {
                    report = it
                    settings.reportListensToYoutube = it
                    graph.reportListensToYoutube = it
                },
            )
            Column(Modifier.weight(1f)) {
                Text("Remonter mes écoutes à l'historique YouTube")
                Text(
                    "Les titres écoutés plus de 10 s apparaissent dans l'historique du compte et nourrissent les recommandations.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        Divider()
        Section("Téléchargements")
        Text(
            "${downloads.size} titre(s) · ${formatBytes(downloads.sumOf { it.sizeBytes })} dans le stockage de l'application. " +
                "Ils se téléchargent en Wi-Fi comme en données mobiles, même écran éteint.",
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.padding(horizontal = 16.dp),
        )

        Divider()
        Section("Lecture en arrière-plan")
        Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (batteryExempt) {
                Text(
                    "L'optimisation de batterie est désactivée pour YT Music : la lecture et les téléchargements ne devraient pas être coupés.",
                    style = MaterialTheme.typography.bodyMedium,
                )
            } else {
                Text(
                    "Si la musique ou les téléchargements s'arrêtent écran éteint, désactivez l'optimisation de batterie pour " +
                        "YT Music (« Non optimisée » / « Sans restriction ») dans les réglages du téléphone.",
                    style = MaterialTheme.typography.bodyMedium,
                )
                OutlinedButton(onClick = { openBatterySettings(context) }) { Text("Ouvrir le réglage de batterie") }
            }
        }

        Divider()
        Section("Écran verrouillé")
        LockScreenSection()

        Divider()
        Section("À propos")
        Text(
            "YT Music ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}) · cœur $coreVer",
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.padding(horizontal = 16.dp),
        )
        Spacer(Modifier.height(24.dp))
    }

    if (confirmLogout) {
        AlertDialog(
            onDismissRequest = { confirmLogout = false },
            title = { Text("Se déconnecter ?") },
            text = { Text("La session Google est effacée de cet appareil. Les titres téléchargés restent disponibles.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmLogout = false
                    graph.logout()
                }) { Text("Se déconnecter") }
            },
            dismissButton = { TextButton(onClick = { confirmLogout = false }) { Text("Annuler") } },
        )
    }
}

@Composable
private fun Section(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.titleMedium,
        fontWeight = FontWeight.Bold,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 8.dp),
    )
}

@Composable
private fun Divider() = HorizontalDivider(Modifier.padding(top = 12.dp))

private fun isIgnoringBatteryOptimizations(context: Context): Boolean =
    context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName) == true

/**
 * Liste « Optimisation de la batterie » du système (aucune permission requise) ; à défaut, la
 * fiche de l'application.
 */
private fun openBatterySettings(context: Context) {
    val intents = listOf(
        Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)),
    )
    for (i in intents) {
        try {
            context.startActivity(i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return
        } catch (_: ActivityNotFoundException) {
        }
    }
}
