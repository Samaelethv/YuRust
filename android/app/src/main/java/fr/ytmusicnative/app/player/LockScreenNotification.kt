package fr.ytmusicnative.app.player

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaNotification
import androidx.media3.session.MediaSession
import com.google.common.collect.ImmutableList
import fr.ytmusicnative.app.R

/**
 * Notification média visible sur l'écran verrouillé.
 *
 * Media3 crée par défaut un canal « silencieux » (`IMPORTANCE_LOW`) : beaucoup de téléphones
 * (option « masquer les notifications silencieuses » de l'écran verrouillé) ne l'y affichent
 * pas. On crée donc notre propre canal d'importance normale mais sans son ni vibration, visible
 * en entier sur l'écran verrouillé, et chaque notification est marquée `VISIBILITY_PUBLIC`
 * (titre, pochette et boutons affichés même avec un écran verrouillé sécurisé).
 */
@OptIn(UnstableApi::class)
class LockScreenNotificationProvider(context: Context) : MediaNotification.Provider {
    private val delegate: DefaultMediaNotificationProvider =
        DefaultMediaNotificationProvider.Builder(context)
            .setChannelId(CHANNEL_ID)
            .setChannelName(R.string.notification_channel)
            .build()
            .apply { setSmallIcon(R.drawable.ic_notification) }

    init {
        ensureChannel(context)
    }

    override fun createNotification(
        mediaSession: MediaSession,
        mediaButtonPreferences: ImmutableList<CommandButton>,
        actionFactory: MediaNotification.ActionFactory,
        onNotificationChangedCallback: MediaNotification.Provider.Callback,
    ): MediaNotification {
        val n = delegate.createNotification(mediaSession, mediaButtonPreferences, actionFactory) { changed ->
            onNotificationChangedCallback.onNotificationChanged(public(changed))
        }
        return public(n)
    }

    override fun handleCustomCommand(session: MediaSession, action: String, extras: Bundle): Boolean =
        delegate.handleCustomCommand(session, action, extras)

    companion object {
        /** Nouveau canal (l'importance d'un canal existant ne peut plus être changée). */
        const val CHANNEL_ID = "playback_lockscreen"

        private fun public(n: MediaNotification): MediaNotification {
            n.notification.visibility = Notification.VISIBILITY_PUBLIC
            return n
        }

        private fun ensureChannel(context: Context) {
            val nm = context.getSystemService(NotificationManager::class.java) ?: return
            if (nm.getNotificationChannel(CHANNEL_ID) != null) return
            val channel = NotificationChannel(
                CHANNEL_ID,
                context.getString(R.string.notification_channel),
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                setSound(null, null)
                enableVibration(false)
                enableLights(false)
                setShowBadge(false)
                lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            }
            nm.createNotificationChannel(channel)
            // L'ancien canal silencieux de Media3 ne sert plus.
            nm.deleteNotificationChannel(DefaultMediaNotificationProvider.DEFAULT_CHANNEL_ID)
        }
    }
}
