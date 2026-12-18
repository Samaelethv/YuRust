package fr.ytmusicnative.app.ui.stats

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.AppGraph
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.components.Artwork
import fr.ytmusicnative.app.ui.library.PageTopBar
import fr.ytmusicnative.app.ui.nav.AppNavigator
import fr.ytmusicnative.app.ui.theme.YtColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.StatsBucket
import uniffi.ytm_mobile.StatsPeriod
import uniffi.ytm_mobile.StatsReport
import uniffi.ytm_mobile.Thumbnail
import java.util.TimeZone

/** Mises en forme pures (testées). */
object StatsFormat {
    /** « 42 min », « 3 h 05 » (même règle que le cœur Rust). */
    fun duration(secs: Long): String {
        val mins = secs / 60
        return if (mins < 60) "$mins min" else "${mins / 60} h ${"%02d".format(mins % 60)}"
    }

    fun plays(plays: Int, secs: Long): String = "$plays écoute${if (plays > 1) "s" else ""} · ${duration(secs)}"

    /** Pas « rond » de l'axe des durées (secondes). */
    fun niceStep(maxSecs: Long): Long {
        val steps = longArrayOf(60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 18_000, 36_000, 72_000)
        val target = maxSecs / 3
        return steps.firstOrNull { it >= target } ?: ((target / 72_000 + 1) * 72_000)
    }
}

sealed interface SyncState {
    data object Idle : SyncState
    data object Running : SyncState
    data class Done(val added: Int) : SyncState
    data object Failed : SyncState
    data object LoggedOut : SyncState
}

class StatsViewModel(private val graph: AppGraph) : ViewModel() {
    private val _period = MutableStateFlow(StatsPeriod.MONTH)
    val period: StateFlow<StatsPeriod> = _period.asStateFlow()
    private val _report = MutableStateFlow<StatsReport?>(null)
    val report: StateFlow<StatsReport?> = _report.asStateFlow()
    private val _sync = MutableStateFlow<SyncState>(SyncState.Idle)
    val sync: StateFlow<SyncState> = _sync.asStateFlow()

    init {
        compute()
        sync()
    }

    private fun now() = System.currentTimeMillis() / 1000
    private fun offset() = TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 1000L

    fun setPeriod(p: StatsPeriod) {
        if (p == _period.value) return
        _period.value = p
        compute()
    }

    fun compute() {
        val p = _period.value
        viewModelScope.launch {
            val r = withContext(Dispatchers.IO) { graph.core.value.listeningStats(p, now(), offset()) }
            if (p == _period.value) _report.value = r
        }
    }

    /** Ajoute ce qui manque depuis l'historique du compte Google, puis recalcule. */
    fun sync() {
        viewModelScope.launch {
            val core = graph.core.value
            _sync.value = SyncState.Running
            if (!core.loggedIn()) {
                _sync.value = SyncState.LoggedOut
                compute()
                return@launch
            }
            _sync.value = try {
                SyncState.Done(withContext(Dispatchers.IO) { core.syncStatsFromAccount(now(), offset()) }.toInt())
            } catch (e: Exception) {
                SyncState.Failed
            }
            compute()
        }
    }
}

/** Route `stats` : statistiques d'écoute (cet appareil + historique du compte Google). */
@Composable
fun StatsScreen(nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: StatsViewModel = viewModel { StatsViewModel(graph) }
    val period by vm.period.collectAsStateWithLifecycle()
    val report by vm.report.collectAsStateWithLifecycle()
    val sync by vm.sync.collectAsStateWithLifecycle()

    Column(Modifier.fillMaxSize()) {
        PageTopBar(nav, "Statistiques") {
            if (sync != SyncState.Running) {
                TextButton(onClick = vm::sync) { Text("Synchroniser") }
            }
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
            item(key = "sync") {
                Text(
                    when (val s = sync) {
                        SyncState.LoggedOut -> "Connecte-toi pour ajouter les écoutes de ton compte Google."
                        SyncState.Running -> "Synchronisation…"
                        is SyncState.Done -> if (s.added > 0) "Synchronisé avec ton compte Google · ${s.added} écoute${if (s.added > 1) "s" else ""} ajoutée${if (s.added > 1) "s" else ""}" else "Synchronisé avec ton compte Google"
                        SyncState.Failed -> "Compte Google injoignable : écoutes de cet appareil seulement."
                        SyncState.Idle -> "Cet appareil et ton compte Google"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(10.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(StatsPeriod.WEEK to "7 jours", StatsPeriod.MONTH to "30 jours", StatsPeriod.YEAR to "12 mois", StatsPeriod.ALL to "Tout")
                        .forEach { (p, label) -> FilterChip(selected = period == p, onClick = { vm.setPeriod(p) }, label = { Text(label) }) }
                }
                Spacer(Modifier.height(14.dp))
            }
            val r = report
            if (r == null) {
                item(key = "loading") { CircularProgressIndicator(Modifier.padding(24.dp)) }
                return@LazyColumn
            }
            if (r.plays.toInt() == 0) {
                item(key = "empty") {
                    Text(
                        if (!r.hasHistory) "Pas encore d'écoutes. Chaque titre écouté au moins 10 secondes compte ; une fois connecté, ton historique YouTube Music s'ajoute aussi."
                        else "Aucune écoute sur cette période.",
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                return@LazyColumn
            }
            item(key = "tiles") {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Tile(StatsFormat.duration(r.totalSecs.toLong()), "Temps d'écoute", Modifier.weight(1f))
                        Tile(r.plays.toString(), "Écoutes", Modifier.weight(1f))
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Tile(r.uniqueTracks.toString(), "Titres différents", Modifier.weight(1f))
                        Tile(r.uniqueArtists.toString(), "Artistes différents", Modifier.weight(1f))
                    }
                }
                Spacer(Modifier.height(22.dp))
            }
            item(key = "timeline") {
                Section(if (period == StatsPeriod.WEEK || period == StatsPeriod.MONTH) "Temps d'écoute par jour" else "Temps d'écoute par mois")
                BarChart(r.timeline, 180.dp)
                if (r.accountShare > 0f) {
                    Text(
                        "${Math.round(r.accountShare * 100)} % des écoutes viennent de l'historique de ton compte Google (autres appareils, appli officielle) : date approximative, durée du titre.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(top = 6.dp),
                    )
                }
                Spacer(Modifier.height(22.dp))
            }
            if (r.topArtists.isNotEmpty()) {
                item(key = "artists-title") { Section("Top artistes") }
                itemsIndexed(r.topArtists, key = { i, _ -> "artist$i" }) { i, a ->
                    RankRow(i + 1, a.thumbnails, true, a.artist.name, StatsFormat.plays(a.plays.toInt(), a.secs.toLong())) {
                        a.artist.browseId?.let(nav::openArtist)
                    }
                }
                item(key = "artists-gap") { Spacer(Modifier.height(18.dp)) }
            }
            if (r.topTracks.isNotEmpty()) {
                item(key = "tracks-title") { Section("Top titres") }
                val queue = r.topTracks.map { it.track }
                itemsIndexed(r.topTracks, key = { i, _ -> "track$i" }) { i, t ->
                    val artists = t.track.artists.joinToString(", ") { it.name }
                    RankRow(i + 1, t.track.thumbnails, false, t.track.title, "$artists · ${StatsFormat.plays(t.plays.toInt(), t.secs.toLong())}") {
                        graph.player.playList(queue, i)
                    }
                }
                item(key = "tracks-gap") { Spacer(Modifier.height(18.dp)) }
            }
            if (r.topAlbums.isNotEmpty()) {
                item(key = "albums-title") { Section("Top albums") }
                itemsIndexed(r.topAlbums, key = { i, _ -> "album$i" }) { i, a ->
                    RankRow(i + 1, a.thumbnails, false, a.album.name, "${a.artist} · ${StatsFormat.plays(a.plays.toInt(), a.secs.toLong())}") {
                        a.album.browseId?.let(nav::openAlbum)
                    }
                }
                item(key = "albums-gap") { Spacer(Modifier.height(18.dp)) }
            }
            if (r.byHour.any { it.toLong() > 0 }) {
                item(key = "hours") {
                    Section("Moments d'écoute")
                    val hours = r.byHour.mapIndexed { h, s -> StatsBucket("$h", "$h h – ${(h + 1) % 24} h", s, 0u) }
                    BarChart(hours, 140.dp)
                    Text(
                        "Écoutes de cet appareil, selon l'heure de la journée.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(top = 6.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun Section(title: String) {
    Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold, modifier = Modifier.padding(bottom = 10.dp))
}

@Composable
private fun Tile(value: String, label: String, modifier: Modifier) {
    Surface(shape = RoundedCornerShape(14.dp), color = Color.White.copy(alpha = 0.07f), modifier = modifier) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 14.dp)) {
            Text(value, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
            Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun RankRow(rank: Int, thumbs: List<Thumbnail>, round: Boolean, title: String, sub: String, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("$rank", color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.width(26.dp))
        Artwork(thumbs, 44.dp, shape = if (round) CircleShape else RoundedCornerShape(6.dp))
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            Text(sub, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Histogramme à une série ; un appui sur une barre affiche son détail au-dessus du graphique. */
@Composable
private fun BarChart(buckets: List<StatsBucket>, height: Dp) {
    var selected by remember(buckets) { mutableStateOf<Int?>(null) }
    val accent = YtColors.Accent
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val grid = Color.White.copy(alpha = 0.08f)
    val max = (buckets.maxOfOrNull { it.secs.toLong() } ?: 0L).coerceAtLeast(60L)
    val step = StatsFormat.niceStep(max)
    val top = ((max + step - 1) / step) * step
    Column {
        val sel = selected?.let { buckets.getOrNull(it) }
        Text(
            sel?.let { b ->
                buildString {
                    append(b.detail).append(" : ").append(StatsFormat.duration(b.secs.toLong()))
                    if (b.plays.toInt() > 0) append(" · ${b.plays} écoute${if (b.plays.toInt() > 1) "s" else ""}")
                }
            } ?: "Touche une barre pour le détail. Échelle : jusqu'à ${StatsFormat.duration(top)}.",
            style = MaterialTheme.typography.bodySmall,
            color = if (sel != null) MaterialTheme.colorScheme.onSurface else dim,
            modifier = Modifier.padding(bottom = 6.dp),
        )
        Canvas(
            Modifier.fillMaxWidth().height(height).pointerInput(buckets) {
                detectTapGestures { pos ->
                    val slot = size.width / buckets.size.coerceAtLeast(1)
                    val i = (pos.x / slot).toInt().coerceIn(0, buckets.lastIndex)
                    selected = if (selected == i) null else i
                }
            },
        ) {
            val labelH = 16.dp.toPx()
            val plotH = size.height - labelH
            var v = 0L
            while (v <= top) {
                val y = plotH - plotH * (v.toFloat() / top)
                drawLine(grid, Offset(0f, y), Offset(size.width, y), strokeWidth = 1f)
                v += step
            }
            val n = buckets.size.coerceAtLeast(1)
            val slot = size.width / n
            val barW = (slot - 2.dp.toPx()).coerceIn(2f, 26.dp.toPx()).coerceAtMost(slot * 0.72f).coerceAtLeast(minOf(slot - 2f, 3.dp.toPx()))
            val every = Math.ceil((n * 30.dp.toPx() / size.width).toDouble()).toInt().coerceAtLeast(1)
            val paint = android.graphics.Paint().apply {
                isAntiAlias = true
                textSize = 10.dp.toPx()
                textAlign = android.graphics.Paint.Align.CENTER
            }
            buckets.forEachIndexed { i, b ->
                val cx = slot * (i + 0.5f)
                val secs = b.secs.toLong()
                if (secs > 0) {
                    val h = (plotH * (secs.toFloat() / top)).coerceAtLeast(2f)
                    val r = (barW / 2).coerceAtMost(4.dp.toPx())
                    val path = Path().apply {
                        addRoundRect(
                            RoundRect(
                                left = cx - barW / 2, top = plotH - h, right = cx + barW / 2, bottom = plotH,
                                topLeftCornerRadius = CornerRadius(r), topRightCornerRadius = CornerRadius(r),
                                bottomLeftCornerRadius = CornerRadius.Zero, bottomRightCornerRadius = CornerRadius.Zero,
                            ),
                        )
                    }
                    drawPath(path, if (selected == null || selected == i) accent else accent.copy(alpha = 0.45f))
                }
                if (i % every == 0 || selected == i) {
                    paint.color = (if (selected == i) Color.White else dim).toArgbInt()
                    drawContext.canvas.nativeCanvas.drawText(b.label, cx, size.height - 3.dp.toPx(), paint)
                }
            }
        }
    }
}

private fun Color.toArgbInt(): Int = android.graphics.Color.argb(
    (alpha * 255).toInt(), (red * 255).toInt(), (green * 255).toInt(), (blue * 255).toInt(),
)
