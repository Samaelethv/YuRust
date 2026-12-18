package fr.ytmusicnative.app.ui.library

import android.graphics.BitmapFactory
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesomeMosaic
import androidx.compose.material.icons.filled.Image
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import fr.ytmusicnative.app.ui.components.Artwork
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.ytm_mobile.Thumbnail

/** Taille maximale d'une photo lue depuis la galerie. */
private const val MAX_PHOTO_BYTES = 30 * 1024 * 1024

/**
 * Fenêtre « Modifier la playlist » : nom et photo (galerie). [onSave] reçoit le nouveau nom
 * (`null` s'il est inchangé), les octets de la nouvelle photo (`null` : inchangée) et `reset`
 * (revenir à la mosaïque automatique de YouTube).
 */
@Composable
fun EditPlaylistDialog(
    title: String,
    thumbnails: List<Thumbnail>,
    busy: Boolean,
    error: String?,
    onSave: (name: String?, photo: ByteArray?, reset: Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf(title) }
    var photo by remember { mutableStateOf<ByteArray?>(null) }
    var preview by remember { mutableStateOf<ImageBitmap?>(null) }
    var reset by remember { mutableStateOf(false) }
    var pickError by remember { mutableStateOf<String?>(null) }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val loaded = withContext(Dispatchers.IO) {
                runCatching {
                    val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                        ?: error("photo illisible")
                    require(bytes.size <= MAX_PHOTO_BYTES) { "photo trop lourde (30 Mo maximum)" }
                    val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: error("format d'image non reconnu")
                    require(minOf(bmp.width, bmp.height) >= 200) { "photo trop petite (200 px minimum de côté)" }
                    bytes to bmp.asImageBitmap()
                }
            }
            loaded.onSuccess { (bytes, bmp) ->
                photo = bytes
                preview = bmp
                reset = false
                pickError = null
            }.onFailure { pickError = it.message ?: "photo illisible" }
        }
    }

    val newName = PlaylistEdit.newName(name, title)
    val canSave = !busy && name.isNotBlank() && (newName != null || photo != null || reset)
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Modifier la playlist") },
        text = {
            Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                val shape = RoundedCornerShape(12.dp)
                Box(Modifier.size(160.dp).clip(shape), contentAlignment = Alignment.Center) {
                    val bmp = preview
                    when {
                        bmp != null -> Image(bmp, null, Modifier.size(160.dp), contentScale = ContentScale.Crop)
                        reset -> Artwork(emptyList(), 160.dp, shape = shape)
                        else -> Artwork(thumbnails, 160.dp, shape = shape, minWidthPx = 400)
                    }
                }
                if (reset) {
                    Text("Mosaïque automatique", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Spacer(Modifier.height(12.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
                        enabled = !busy,
                    ) {
                        Icon(Icons.Filled.Image, null, Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Photo")
                    }
                    OutlinedButton(
                        onClick = {
                            photo = null
                            preview = null
                            reset = true
                        },
                        enabled = !busy && !reset,
                    ) {
                        Icon(Icons.Filled.AutoAwesomeMosaic, null, Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Automatique")
                    }
                }
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(
                    value = name,
                    onValueChange = { if (it.length <= 150) name = it },
                    label = { Text("Nom") },
                    singleLine = true,
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                Text(
                    "La photo est recadrée en carré. YouTube peut demander un numéro de téléphone validé sur le compte.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                (pickError ?: error)?.let {
                    Spacer(Modifier.height(8.dp))
                    Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
                }
            }
        },
        confirmButton = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                TextButton(onClick = { onSave(newName, photo, reset) }, enabled = canSave) { Text("Enregistrer") }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Annuler") } },
    )
}

/** Règles de la fenêtre de modification (testées sans interface). */
object PlaylistEdit {
    /** Nouveau nom à envoyer, `null` s'il est vide ou identique (espaces ignorés). */
    fun newName(input: String, current: String): String? {
        val n = input.trim()
        return if (n.isEmpty() || n == current.trim()) null else n
    }
}
