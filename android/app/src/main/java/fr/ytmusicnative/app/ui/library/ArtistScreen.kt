package fr.ytmusicnative.app.ui.library

import fr.ytmusicnative.app.ui.theme.AmbientPage
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.common.TrackListRow
import fr.ytmusicnative.app.ui.components.ErrorBox
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.components.LoadingBox
import fr.ytmusicnative.app.ui.components.MediaCard
import fr.ytmusicnative.app.ui.components.SectionTitle
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.AlbumSummary
import uniffi.ytm_mobile.ArtistPage

/** Route `artist/{id}` ; `browseId` de l'artiste (`UC…`). */
@Composable
fun ArtistScreen(browseId: String, nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: CoreLoadViewModel<ArtistPage> = viewModel(key = "artist:$browseId") {
        CoreLoadViewModel(graph, "Artiste indisponible") { it.artist(browseId) }
    }
    val state by vm.state.collectAsStateWithLifecycle()
    val playerState by graph.player.state.collectAsStateWithLifecycle()

    Column(Modifier.fillMaxSize()) {
        PageTopBar(nav, (state as? LoadState.Ready)?.value?.name)
        Box(Modifier.weight(1f)) {
            when (val s = state) {
                LoadState.Idle, LoadState.Loading -> LoadingBox()
                is LoadState.Error -> ErrorBox(s.message, onRetry = { vm.reload(spinner = true) })
                is LoadState.Ready -> {
                    AmbientPage(s.value.thumbnails)
                    ArtistContent(s.value, playerState.current?.videoId, nav)
                }
            }
        }
    }
}

@Composable
private fun ArtistContent(a: ArtistPage, currentId: String?, nav: AppNavigator) {
    val player = LocalAppGraph.current.player
    val top = a.topTracks
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
        item(key = "header") {
            PageHeader(
                thumbnails = a.thumbnails,
                title = a.name,
                subtitle = null,
                info = null,
                canPlay = top.isNotEmpty(),
                onPlayAll = { player.playList(top) },
                onShuffle = { player.playList(top.shuffled()) },
                circle = true,
            )
        }
        a.description?.takeIf { it.isNotBlank() }?.let { d ->
            item(key = "description") { Description(d) }
        }
        if (top.isNotEmpty()) {
            item(key = "topTitle") { SectionTitle("Titres populaires", Modifier.padding(top = 8.dp)) }
            itemsIndexed(top) { i, t ->
                TrackListRow(
                    track = t,
                    nav = nav,
                    onClick = { player.playList(top, i) },
                    playing = t.videoId == currentId,
                )
            }
        }
        if (a.albums.isNotEmpty()) item(key = "albums") { AlbumShelf("Albums", a.albums, nav) }
        if (a.singles.isNotEmpty()) item(key = "singles") { AlbumShelf("Singles et EP", a.singles, nav) }
        if (a.related.isNotEmpty()) {
            item(key = "related") {
                SectionTitle("Artistes similaires", Modifier.padding(top = 8.dp))
                LazyRow(contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    items(a.related, key = { it.id }) { r ->
                        MediaCard(
                            title = r.name,
                            subtitle = r.subscribers,
                            thumbnails = r.thumbnails,
                            onClick = { nav.openArtist(r.id) },
                            circle = true,
                        )
                    }
                }
            }
        }
    }
}

/** Description repliée sur 3 lignes ; appui : dépliée. */
@Composable
private fun Description(text: String) {
    var open by rememberSaveable { mutableStateOf(false) }
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = if (open) Int.MAX_VALUE else 3,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .fillMaxWidth()
            .clickable { open = !open }
            .animateContentSize()
            .padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

@Composable
private fun AlbumShelf(title: String, list: List<AlbumSummary>, nav: AppNavigator) {
    SectionTitle(title, Modifier.padding(top = 8.dp))
    LazyRow(contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        items(list, key = { it.id }) { al ->
            MediaCard(
                title = al.title,
                subtitle = al.year,
                thumbnails = al.thumbnails,
                onClick = { nav.openAlbum(al.id) },
            )
        }
    }
}
