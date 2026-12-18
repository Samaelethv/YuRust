package fr.ytmusicnative.app.offline

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.pm.ServiceInfo
import android.os.Build
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.work.CoroutineWorker
import androidx.work.ForegroundInfo
import androidx.work.WorkerParameters
import fr.ytmusicnative.app.R

/**
 * Exécute la file des téléchargements ([DownloadManager.runQueue]). Passe au premier plan
 * (notification « Téléchargement… », type `dataSync`) pour continuer écran éteint au-delà
 * des 10 minutes d'un travail ordinaire. Réseau perdu : `retry`, WorkManager relance quand
 * il revient (contrainte « connecté »).
 */
class DownloadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {

    override suspend fun doWork(): Result {
        val manager = OfflineModule.downloadsOrNull() ?: return Result.retry()
        if (manager.pendingCount() == 0) return Result.success()
        try {
            setForeground(foregroundInfo(manager.pendingCount()))
        } catch (e: Exception) {
            // Démarrage au premier plan refusé (Android 12+, application en arrière-plan) : le
            // travail continue comme travail ordinaire.
            Log.i(TAG, "téléchargements sans premier plan (${e.javaClass.simpleName})")
        }
        val complete = manager.runQueue { remaining ->
            if (remaining > 0) {
                runCatching { notificationManager().notify(NOTIFICATION_ID, notification(remaining)) }
            }
        }
        return if (complete) Result.success() else Result.retry()
    }

    override suspend fun getForegroundInfo(): ForegroundInfo =
        foregroundInfo(OfflineModule.downloadsOrNull()?.pendingCount() ?: 0)

    private fun foregroundInfo(remaining: Int): ForegroundInfo {
        val n = notification(remaining)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ForegroundInfo(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            ForegroundInfo(NOTIFICATION_ID, n)
        }
    }

    private fun notificationManager() =
        applicationContext.getSystemService(NotificationManager::class.java)

    private fun notification(remaining: Int): android.app.Notification {
        ensureChannel()
        val text = when (remaining) {
            0 -> "Téléchargements terminés"
            1 -> "1 titre restant"
            else -> "$remaining titres restants"
        }
        return NotificationCompat.Builder(applicationContext, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("Téléchargement des titres")
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setProgress(0, 0, true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    private fun ensureChannel() {
        val nm = notificationManager() ?: return
        if (nm.getNotificationChannel(CHANNEL_ID) == null) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "Téléchargements", NotificationManager.IMPORTANCE_LOW),
            )
        }
    }

    private companion object {
        const val TAG = "DownloadWorker"
        const val CHANNEL_ID = "downloads"
        const val NOTIFICATION_ID = 4201
    }
}
