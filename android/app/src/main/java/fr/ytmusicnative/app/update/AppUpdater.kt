package fr.ytmusicnative.app.update

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import fr.ytmusicnative.app.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/** État de la bannière de mise à jour. */
sealed interface UpdateState {
    data object Hidden : UpdateState
    data class Available(val release: AppRelease) : UpdateState
    data class Downloading(val release: AppRelease, val percent: Int) : UpdateState
    /** APK prêt : l'installation attend l'autorisation « Installer des applis inconnues ». */
    data class NeedsPermission(val release: AppRelease, val file: File) : UpdateState
    data class Failed(val release: AppRelease, val message: String) : UpdateState
}

/**
 * Mise à jour de l'app : au lancement, la dernière release GitHub est comparée à la
 * version installée ; si elle est plus récente, une bannière la propose. Un appui
 * télécharge `yurust.apk` puis ouvre l'installeur d'Android (signature identique :
 * l'app est mise à jour sur place et garde sa connexion).
 */
object AppUpdater {
    private const val LATEST_URL = "https://api.github.com/repos/Samaelethv/YuRust/releases/latest"

    private val _state = MutableStateFlow<UpdateState>(UpdateState.Hidden)
    val state: StateFlow<UpdateState> = _state.asStateFlow()
    private var checked = false

    /** Une seule vérification par lancement ; silencieuse en cas d'échec. */
    suspend fun checkOnce() {
        if (checked) return
        checked = true
        val release = runCatching { withContext(Dispatchers.IO) { fetchLatest() } }.getOrNull() ?: return
        if (_state.value == UpdateState.Hidden) _state.value = UpdateState.Available(release)
    }

    fun dismiss() {
        _state.value = UpdateState.Hidden
    }

    /** Télécharge l'APK puis lance l'installation. */
    suspend fun install(context: Context) {
        val release = when (val s = _state.value) {
            is UpdateState.Available -> s.release
            is UpdateState.Failed -> s.release
            is UpdateState.NeedsPermission -> {
                launchInstaller(context, s.release, s.file)
                return
            }
            else -> return
        }
        _state.value = UpdateState.Downloading(release, 0)
        try {
            val file = withContext(Dispatchers.IO) { download(context, release) }
            launchInstaller(context, release, file)
        } catch (e: Exception) {
            _state.value = UpdateState.Failed(release, e.message ?: "téléchargement impossible")
        }
    }

    private fun launchInstaller(context: Context, release: AppRelease, file: File) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !context.packageManager.canRequestPackageInstalls()) {
            // Première fois : Android demande d'autoriser YuRust à installer des applis.
            _state.value = UpdateState.NeedsPermission(release, file)
            context.startActivity(
                Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            return
        }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.updates", file)
        context.startActivity(
            Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
        )
        _state.value = UpdateState.Available(release)
    }

    private fun open(url: String): HttpURLConnection =
        (URL(url).openConnection() as HttpURLConnection).apply {
            connectTimeout = 10_000
            readTimeout = 30_000
            setRequestProperty("User-Agent", "yurust-android/${BuildConfig.VERSION_NAME}")
        }

    private fun fetchLatest(): AppRelease? {
        val conn = open(LATEST_URL)
        conn.setRequestProperty("Accept", "application/vnd.github+json")
        try {
            if (conn.responseCode != 200) return null
            val json = JSONObject(conn.inputStream.bufferedReader().use { it.readText() })
            val arr = json.optJSONArray("assets")
            val assets = (0 until (arr?.length() ?: 0)).map { i ->
                val a = arr!!.getJSONObject(i)
                ReleaseAsset(a.optString("name"), a.optString("browser_download_url"), a.optLong("size"))
            }
            return UpdateLogic.pick(
                json.optString("tag_name"),
                json.optBoolean("draft"),
                json.optBoolean("prerelease"),
                assets,
                BuildConfig.VERSION_NAME,
            )
        } finally {
            conn.disconnect()
        }
    }

    private fun download(context: Context, release: AppRelease): File {
        require(release.url.startsWith(UpdateLogic.ALLOWED_PREFIX)) { "adresse inattendue" }
        val dir = File(context.cacheDir, "updates").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() } // anciennes versions
        val dest = File(dir, "yurust-${release.version}.apk")
        val part = File(dir, dest.name + ".part")
        val conn = open(release.url)
        try {
            if (conn.responseCode != 200) error("HTTP ${conn.responseCode}")
            var total = 0L
            conn.inputStream.use { input ->
                part.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n)
                        total += n
                        if (release.size > 0) {
                            _state.value = UpdateState.Downloading(release, (total * 100 / release.size).toInt().coerceIn(0, 100))
                        }
                    }
                }
            }
            if (release.size > 0 && total != release.size) error("téléchargement incomplet")
            if (!part.renameTo(dest)) error("enregistrement impossible")
            return dest
        } finally {
            conn.disconnect()
        }
    }
}
