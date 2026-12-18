package fr.ytmusicnative.app.ui.more

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.automirrored.filled.Login
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.foundation.clickable
import fr.ytmusicnative.app.BuildConfig
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.nav.AppNavigator
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.AccountInfo
import uniffi.ytm_mobile.coreVersion

/** Onglet « Plus » : compte (connexion / déconnexion), paramètres. */
@Composable
fun MoreScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val session by graph.session.collectAsStateWithLifecycle()
    val core by graph.core.collectAsStateWithLifecycle()
    var account by remember { mutableStateOf<AccountInfo?>(null) }
    var confirmLogout by remember { mutableStateOf(false) }
    val version = remember { runCatching { coreVersion() }.getOrDefault("?") }

    LaunchedEffect(core, session) {
        account = null
        if (session != null) {
            account = runCatching { withContext(Dispatchers.IO) { core.accountInfo() } }.getOrNull()
        }
    }

    Column(Modifier.fillMaxSize().statusBarsPadding().verticalScroll(rememberScrollState())) {
        Text(
            "Plus",
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(16.dp),
        )
        if (session != null) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Artwork(account?.thumbnails.orEmpty(), 56.dp, shape = CircleShape)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text(account?.name ?: "Compte Google connecté", style = MaterialTheme.typography.titleMedium)
                    account?.handle?.let {
                        Text(it, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            Entry("Se déconnecter", Icons.AutoMirrored.Filled.Logout) { confirmLogout = true }
        } else {
            Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                Text(
                    "Non connecté : l'accueil et la recherche fonctionnent sans compte. Connectez-vous pour " +
                        "votre bibliothèque, vos recommandations et votre historique.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.size(12.dp))
                Button(onClick = nav::openLogin) {
                    Icon(Icons.AutoMirrored.Filled.Login, null)
                    Spacer(Modifier.width(8.dp))
                    Text("Se connecter avec Google")
                }
            }
        }
        HorizontalDivider(Modifier.padding(vertical = 8.dp))
        Entry("Paramètres", Icons.Filled.Settings, nav::openSettings)
        HorizontalDivider(Modifier.padding(vertical = 8.dp))
        Text(
            "YT Music ${BuildConfig.VERSION_NAME} · cœur $version",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(16.dp),
        )
    }

    if (confirmLogout) {
        AlertDialog(
            onDismissRequest = { confirmLogout = false },
            title = { Text("Se déconnecter ?") },
            text = { Text("La session Google est effacée de cet appareil.") },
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
private fun Entry(label: String, icon: ImageVector, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(label) },
        leadingContent = { Icon(icon, null) },
        modifier = Modifier.clickable(onClick = onClick),
    )
}
