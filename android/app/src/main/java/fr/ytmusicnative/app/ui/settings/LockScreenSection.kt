package fr.ytmusicnative.app.ui.settings

import android.app.Notification
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import fr.ytmusicnative.app.player.LockScreenNotificationProvider

/**
 * État des réglages du téléphone qui décident si le lecteur s'affiche sur l'écran verrouillé.
 * `null` : réglage illisible sur ce téléphone (Android en restreint certains).
 */
data class LockScreenCheck(
    val notificationsEnabled: Boolean,
    val channelVisible: Boolean,
    val lockNotifications: Boolean?,
    val lockMedia: Boolean?,
) {
    /** Problèmes à corriger, en clair (vide : rien de bloquant détecté). */
    fun problems(): List<String> = buildList {
        if (!notificationsEnabled) add("Les notifications de YT Music sont désactivées.")
        if (!channelVisible) add("La notification de lecture est masquée ou silencieuse.")
        if (lockNotifications == false) add("Le téléphone n'affiche aucune notification sur l'écran verrouillé.")
        if (lockMedia == false) add("« Afficher les médias sur l'écran de verrouillage » est désactivé.")
    }

    companion object {
        fun read(context: Context): LockScreenCheck {
            val nm = context.getSystemService(NotificationManager::class.java)
            val channel = nm?.getNotificationChannel(LockScreenNotificationProvider.CHANNEL_ID)
            val channelVisible = channel == null ||
                (channel.importance >= NotificationManager.IMPORTANCE_DEFAULT && channel.lockscreenVisibility != Notification.VISIBILITY_SECRET)
            return LockScreenCheck(
                notificationsEnabled = nm?.areNotificationsEnabled() ?: true,
                channelVisible = channelVisible,
                lockNotifications = secureFlag(context, "lock_screen_show_notifications"),
                lockMedia = secureFlag(context, "media_controls_lock_screen"),
            )
        }

        private fun secureFlag(context: Context, key: String): Boolean? = try {
            val v = Settings.Secure.getInt(context.contentResolver, key, -1)
            if (v < 0) null else v != 0
        } catch (_: Exception) {
            null
        }
    }
}

/** Section « Écran verrouillé » des paramètres : diagnostic et accès direct aux réglages. */
@Composable
fun LockScreenSection() {
    val context = LocalContext.current
    var tick by remember { mutableIntStateOf(0) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) tick++ }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    val check = remember(tick) { LockScreenCheck.read(context) }
    val problems = check.problems()

    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (problems.isEmpty()) {
            Text(
                "L'application publie son lecteur pour l'écran verrouillé. S'il n'y apparaît pas, activez " +
                    "« Afficher les médias sur l'écran de verrouillage » (Réglages › Son › Médias, selon le téléphone) " +
                    "et vérifiez que le déverrouillage par visage ne saute pas l'écran verrouillé.",
                style = MaterialTheme.typography.bodyMedium,
            )
        } else {
            problems.forEach { Text("• $it", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error) }
        }
        OutlinedButton(onClick = { openMediaSettings(context) }) { Text("Réglages des médias") }
        OutlinedButton(onClick = { openChannelSettings(context) }) { Text("Notification de lecture") }
    }
}

private fun openMediaSettings(context: Context) {
    val tries = listOf(
        Intent("android.settings.MEDIA_CONTROLS_SETTINGS"),
        Intent(Settings.ACTION_SOUND_SETTINGS),
        Intent(Settings.ACTION_SETTINGS),
    )
    start(context, tries)
}

private fun openChannelSettings(context: Context) {
    val tries = listOf(
        Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
            .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
            .putExtra(Settings.EXTRA_CHANNEL_ID, LockScreenNotificationProvider.CHANNEL_ID),
        Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName),
    )
    start(context, tries)
}

private fun start(context: Context, tries: List<Intent>) {
    for (i in tries) {
        try {
            context.startActivity(i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return
        } catch (_: ActivityNotFoundException) {
        } catch (_: SecurityException) {
        }
    }
}
