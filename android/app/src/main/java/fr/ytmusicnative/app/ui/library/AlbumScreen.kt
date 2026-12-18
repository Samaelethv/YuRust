package fr.ytmusicnative.app.ui.library

import fr.ytmusicnative.app.ui.theme.AmbientPage
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import fr.ytmusicnative.app.LocalAppGraph
import fr.ytmusicnative.app.ui.common.TrackListRow
import fr.ytmusicnative.app.ui.common.artistLinks
import fr.ytmusicnative.app.ui.components.EmptyBox
import fr.ytmusicnative.app.ui.components.ErrorBox
import fr.ytmusicnative.app.ui.components.LoadState
import fr.ytmusicnative.app.ui.components.LoadingBox
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.Album
import uniffi.ytm_mobile.AlbumRef
import uniffi.ytm_mobile.Track

/**
 * Titres d'un album complétés par l'album lui-même : sa pochette (les titres d'un album n'en
 * ont souvent pas : notification et mini-lecteur en ont besoin) et la référence à l'album.
 */
private fun albumTracks(album: Album): List<Track> = album.tracks.map { t ->
    t.copy(
        thumbnails = t.thumbnails.ifEmpty { album.thumbnails },
        album = t.album ?: AlbumRef(album.title, album.id),
        artists = t.artists.ifEmpty { album.artists },
    )
}

/** Route `album/{id}` ; `browseId` de l'album (`MPRE…`). */
@Composable
fun AlbumScreen(browseId: String, nav: AppNavigator) {
    val graph = LocalAppGraph.current
    val vm: CoreLoadViewModel<Album> = viewModel(key = "album:$browseId") {
        CoreLoadViewModel(graph, "Album indisponible") { it.album(browseId) }
    }
    val state by vm.state.collectAsStateWithLifecycle()
    val playerState by graph.player.state.collectAsStateWithLifecycle()

    Column(Modifier.fillMaxSize()) {
        PageTopBar(nav, (state as? LoadState.Ready)?.value?.title)
        Box(Modifier.weight(1f)) {
            when (val s = state) {
                LoadState.Idle, LoadState.Loading -> LoadingBox()
                is LoadState.Error -> ErrorBox(s.message, onRetry = { vm.reload(spinner = true) })
                is LoadState.Ready -> {
                    val album = s.value
                    AmbientPage(album.thumbnails)
                    val tracks = remember(album) { albumTracks(album) }
                    val currentId = playerState.current?.videoId
                    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
                        item(key = "header") {
                            PageHeader(
                                thumbnails = album.thumbnails,
                                title = album.title,
                                subtitle = buildAnnotatedString {
                                    append(artistLinks(album.artists, nav))
                                    album.year?.let { y ->
                                        if (album.artists.isNotEmpty()) append(" • ")
                                        append(y)
                                    }
                                },
                                info = LibraryLogic.tracksSummary(tracks.size, tracks.map { it.durationSecs }),
                                canPlay = tracks.isNotEmpty(),
                                onPlayAll = { graph.player.playList(tracks) },
                                onShuffle = { graph.player.playList(tracks.shuffled()) },
                            )
                            DownloadAllButton(tracks)
                        }
                        if (tracks.isEmpty()) item { EmptyBox("Aucun titre.") }
                        itemsIndexed(tracks) { i, t ->
                            TrackListRow(
                                track = t,
                                nav = nav,
                                onClick = { graph.player.playList(tracks, i) },
                                playing = t.videoId == currentId,
                                number = i + 1,
                                showAlbum = false,
                            )
                        }
                    }
                }
            }
        }
    }
}
