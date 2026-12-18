package fr.ytmusicnative.app.ui.common

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import fr.ytmusicnative.app.ui.components.formatDuration
import fr.ytmusicnative.app.ui.nav.AppNavigator
import uniffi.ytm_mobile.ArtistRef
import uniffi.ytm_mobile.Track

/** Morceau d'une ligne de texte, avec action facultative (nom d'artiste, album…). */
data class LinkPart(val text: String, val onClick: (() -> Unit)? = null)

private val linkStyles = TextLinkStyles(
    style = SpanStyle(),
    pressedStyle = SpanStyle(textDecoration = TextDecoration.Underline),
)

/** Texte où les morceaux avec action sont cliquables ; `separator` entre les morceaux. */
fun linkedText(parts: List<LinkPart>, separator: String = " • "): AnnotatedString = buildAnnotatedString {
    parts.forEachIndexed { i, part ->
        if (i > 0) append(separator)
        val action = part.onClick
        if (action == null) {
            append(part.text)
        } else {
            withLink(LinkAnnotation.Clickable(tag = "link$i", styles = linkStyles) { action() }) { append(part.text) }
        }
    }
}

/** Noms d'artistes, cliquables quand l'artiste a une page (`browseId`), séparés par « , ». */
fun artistLinks(artists: List<ArtistRef>, nav: AppNavigator): AnnotatedString =
    linkedText(artists.map { a -> LinkPart(a.name, a.browseId?.let { id -> { nav.openArtist(id) } }) }, ", ")

/**
 * Sous-titre d'un titre : artistes (cliquables), album (cliquable si `showAlbum`), durée.
 */
fun trackSubtitle(track: Track, nav: AppNavigator, showAlbum: Boolean = true): AnnotatedString = buildAnnotatedString {
    var first = true
    fun sep() {
        if (!first) append(" • ")
        first = false
    }
    if (track.artists.isNotEmpty()) {
        sep()
        append(artistLinks(track.artists, nav))
    }
    val album = track.album
    if (showAlbum && album != null && album.name.isNotBlank()) {
        sep()
        append(linkedText(listOf(LinkPart(album.name, album.browseId?.let { id -> { nav.openAlbum(id) } }))))
    }
    track.durationSecs?.let {
        sep()
        append(formatDuration(it * 1000L))
    }
}

/** Ligne de texte avec liens (une ligne par défaut). */
@Composable
fun LinkedText(
    text: AnnotatedString,
    modifier: Modifier = Modifier,
    style: TextStyle = MaterialTheme.typography.bodyMedium,
    color: Color = MaterialTheme.colorScheme.onSurfaceVariant,
    maxLines: Int = 1,
) {
    Text(text, modifier = modifier, style = style, color = color, maxLines = maxLines, overflow = TextOverflow.Ellipsis)
}
