package fr.ytmusicnative.app.ui.login

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.webkit.CookieManager
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewFeature
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.auth.AuthSession
import fr.ytmusicnative.app.auth.LoginParsing
import fr.ytmusicnative.app.ui.nav.AppNavigator

/**
 * Connexion Google dans un WebView, comme `native/src/auth/login.rs` : page de connexion de
 * Google, puis, une fois sur music.youtube.com avec des cookies authentifiés, lecture de
 * `ytcfg` (VISITOR_DATA, DATASYNC_ID) et des cookies `.youtube.com` / `.google.com`. La
 * session est enregistrée chiffrée ([fr.ytmusicnative.app.AppGraph.login]). Aucun cookie
 * n'est journalisé.
 */
@Composable
fun LoginScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    var loading by remember { mutableStateOf(true) }
    var status by remember { mutableStateOf<String?>(null) }
    var finished by remember { mutableStateOf(false) }

    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = nav::back) { Icon(Icons.Filled.Close, "Annuler") }
            Text("Connexion à Google", style = MaterialTheme.typography.titleMedium)
        }
        if (loading) LinearProgressIndicator(Modifier.fillMaxWidth())
        status?.let {
            Text(it, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        AndroidView(
            modifier = Modifier.fillMaxWidth().weight(1f),
            factory = { ctx ->
                WebView(ctx).also { wv ->
                    LoginFlow(
                        webView = wv,
                        onLoading = { loading = it },
                        onReading = { status = "Connexion réussie, lecture de la session…" },
                        onSession = { session ->
                            if (!finished) {
                                finished = true
                                try {
                                    graph.login(session)
                                    nav.back()
                                } catch (e: Exception) {
                                    Log.w("LoginScreen", "session non enregistrée (${e.javaClass.simpleName})")
                                    status = "Impossible d'enregistrer la session. Réessayez."
                                    finished = false
                                }
                            }
                        },
                    ).start()
                }
            },
            onRelease = { wv ->
                wv.stopLoading()
                wv.destroy()
            },
        )
    }
}

/** Pilote le WebView de connexion (thread principal). */
private class LoginFlow(
    private val webView: WebView,
    private val onLoading: (Boolean) -> Unit,
    private val onReading: () -> Unit,
    private val onSession: (AuthSession) -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private val cookies = CookieManager.getInstance()
    private var pending = false
    private var tries = 0
    private var visitorData: String? = null
    private var datasyncId: String? = null
    private var done = false

    @SuppressLint("SetJavaScriptEnabled")
    fun start() {
        cookies.setAcceptCookie(true)
        cookies.setAcceptThirdPartyCookies(webView, true)
        webView.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            // Google refuse les WebView détectés : on se présente comme le Chrome mobile que
            // le moteur est réellement et on retire l'en-tête X-Requested-With si possible.
            userAgentString = LoginParsing.chromeUserAgent(userAgentString)
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.REQUESTED_WITH_HEADER_ALLOW_LIST)) {
            WebSettingsCompat.setRequestedWithHeaderOriginAllowList(webView.settings, emptySet())
        }
        webView.webViewClient = object : WebViewClient() {
            override fun onPageStarted(view: WebView?, url: String?, favicon: Bitmap?) {
                onLoading(true)
            }

            override fun onPageFinished(view: WebView?, url: String?) {
                onLoading(false)
                if (LoginParsing.isMusicUrl(url)) onMusicLoaded()
            }
        }
        webView.loadUrl(LoginParsing.LOGIN_URL)
    }

    private fun youtubeCookies() = LoginParsing.mergeCookies(
        *LoginParsing.YOUTUBE_COOKIE_URLS.map { LoginParsing.parseCookieHeader(cookies.getCookie(it)) }.toTypedArray(),
    )

    private fun googleCookies() = LoginParsing.mergeCookies(
        *LoginParsing.GOOGLE_COOKIE_URLS.map { LoginParsing.parseCookieHeader(cookies.getCookie(it)) }.toTypedArray(),
    )

    private fun onMusicLoaded() {
        if (done || pending) return
        if (!LoginParsing.hasAuth(youtubeCookies())) return
        onReading()
        pending = true
        tries = 0
        evalYtcfg()
    }

    private fun evalYtcfg() {
        if (done) return
        webView.evaluateJavascript(LoginParsing.YTCFG_SCRIPT) { raw ->
            tries++
            val (v, d) = LoginParsing.parseYtcfgResult(raw)
            if (v != null) visitorData = v
            if (d != null) datasyncId = d
            if (visitorData != null || tries >= LoginParsing.MAX_YTCFG_TRIES) {
                finish()
            } else {
                main.postDelayed({ evalYtcfg() }, 500)
            }
        }
    }

    private fun finish() {
        pending = false
        cookies.flush()
        val yt = youtubeCookies()
        if (!LoginParsing.hasAuth(yt)) return
        done = true
        onSession(AuthSession.of(yt, googleCookies(), visitorData, datasyncId))
    }
}
