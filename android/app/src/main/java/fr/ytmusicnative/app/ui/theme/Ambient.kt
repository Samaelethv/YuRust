package fr.ytmusicnative.app.ui.theme

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.material3.LocalContentColor
import android.content.Context
import android.graphics.Bitmap
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import coil3.SingletonImageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.toBitmap
import fr.ytmusicnative.app.player.TrackMedia
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Thumbnail

/**
 * Teinte d'ambiance de l'app (comme sur PC) : la pochette de la page ouverte (playlist, album,
 * artiste), sinon celle du titre en cours, colore le fond de toute l'app en un seul dégradé.
 */
class AmbientState {
    private data class Entry(val token: Any, val url: String?)
    private val pages = mutableStateListOf<Entry>()
    private val strong = mutableStateListOf<Any>()

    /** Pochette de la page au premier plan (la dernière ouverte). */
    val pageUrl: String? get() = pages.lastOrNull()?.url

    /** Un écran plein écran (lecteur, paroles) demande une teinte plus marquée. */
    val intense: Boolean get() = strong.isNotEmpty()

    internal fun push(token: Any, url: String?) = pages.add(Entry(token, url))
    internal fun pop(token: Any) = pages.removeAll { it.token == token }
    internal fun pushStrong(token: Any) = strong.add(token)
    internal fun popStrong(token: Any) = strong.remove(token)
}

val LocalAmbient = staticCompositionLocalOf { AmbientState() }

/** À appeler par une page de détail : sa pochette donne la teinte tant qu'elle est affichée. */
@Composable
fun AmbientPage(thumbnails: List<Thumbnail>) {
    val ambient = LocalAmbient.current
    val url = remember(thumbnails) { TrackMedia.bestThumbnailUrl(thumbnails, 120) }
    DisposableEffect(url) {
        val token = Any()
        ambient.push(token, url)
        onDispose { ambient.pop(token) }
    }
}

/** À appeler par un écran plein écran (lecteur, paroles) : teinte plus intense. */
@Composable
fun AmbientIntense() {
    val ambient = LocalAmbient.current
    DisposableEffect(Unit) {
        val token = Any()
        ambient.pushStrong(token)
        onDispose { ambient.popStrong(token) }
    }
}

/**
 * Fond de l'app : couleur de base, puis la teinte en fondu depuis le haut (barre d'état
 * comprise, l'app dessinant derrière). Les changements de teinte sont animés.
 */
@Composable
fun AmbientBackground(trackThumbnails: List<Thumbnail>?, content: @Composable () -> Unit) {
    val ambient = LocalAmbient.current
    val context = LocalContext.current
    val trackUrl = remember(trackThumbnails) { trackThumbnails?.let { TrackMedia.bestThumbnailUrl(it, 120) } }
    val url = ambient.pageUrl ?: trackUrl
    var target by remember { mutableStateOf<Color?>(null) }
    LaunchedEffect(url) { target = url?.let { AmbientColors.colorOf(context, it) } }
    val base = YtColors.Background
    val color by animateColorAsState(target ?: base, tween(700), label = "ambient")
    val strength by animateFloatAsState(if (ambient.intense) 0.62f else 0.45f, tween(500), label = "ambientStrength")
    val brush = Brush.verticalGradient(
        0f to lerp(base, color, strength),
        0.3f to lerp(base, color, strength * 0.55f),
        if (ambient.intense) 1f to lerp(base, color, 0.18f) else 0.72f to base,
    )
    Box(Modifier.fillMaxSize().background(base).background(brush)) {
        // Texte clair par défaut sur ce fond sombre (écrans sans Surface opaque).
        CompositionLocalProvider(LocalContentColor provides Color.White) { content() }
    }
}

/** Couleur d'ambiance d'une image (même règle que le client PC, `images.rs`). */
object AmbientColors {
    private val cache = object : LinkedHashMap<String, Color>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Color>?) = size > 64
    }

    suspend fun colorOf(context: Context, url: String): Color? {
        synchronized(cache) { cache[url] }?.let { return it }
        val color = withContext(Dispatchers.IO) {
            runCatching {
                val request = ImageRequest.Builder(context).data(url).size(64).allowHardware(false).build()
                val result = SingletonImageLoader.get(context).execute(request) as? SuccessResult ?: return@runCatching null
                ambientColor(result.image.toBitmap())
            }.getOrNull()
        } ?: return null
        synchronized(cache) { cache[url] = color }
        return color
    }

    private fun ambientColor(bmp: Bitmap): Color {
        val w = bmp.width
        val h = bmp.height
        val px = IntArray(w * h)
        bmp.getPixels(px, 0, w, 0, 0, w, h)
        val rgb = IntArray(px.size * 3)
        for (i in px.indices) {
            rgb[i * 3] = (px[i] shr 16) and 0xFF
            rgb[i * 3 + 1] = (px[i] shr 8) and 0xFF
            rgb[i * 3 + 2] = px[i] and 0xFF
        }
        val (r, g, b) = AmbientLogic.ambient(rgb)
        return Color(r, g, b)
    }
}

/** Calcul pur (testé) : moyenne pondérée par la saturation, ramenée à une teinte sombre. */
object AmbientLogic {
    /** `rgb` : triplets 0..255 à la suite. Renvoie (r, g, b). */
    fun ambient(rgb: IntArray): Triple<Int, Int, Int> {
        var r = 0f
        var g = 0f
        var b = 0f
        var w = 0f
        var satSum = 0f
        var n = 0
        var i = 0
        while (i + 2 < rgb.size) {
            val pr = rgb[i].toFloat()
            val pg = rgb[i + 1].toFloat()
            val pb = rgb[i + 2].toFloat()
            val max = maxOf(pr, pg, pb)
            val min = minOf(pr, pg, pb)
            val sat = if (max > 0f) (max - min) / max else 0f
            val k = 0.05f + sat * sat * (max / 255f)
            r += pr * k
            g += pg * k
            b += pb * k
            w += k
            satSum += sat
            n++
            i += 3
        }
        if (w <= 0f) return Triple(40, 40, 40)
        r /= w
        g /= w
        b /= w
        val max = maxOf(r, g, b, 1f)
        val colorful = minOf(1f, satSum / maxOf(n, 1) * 2.5f)
        val f = (60f + 65f * colorful) / max
        return Triple(minOf(255f, r * f).toInt(), minOf(255f, g * f).toInt(), minOf(255f, b * f).toInt())
    }
}
