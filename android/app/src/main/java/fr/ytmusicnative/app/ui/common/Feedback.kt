package fr.ytmusicnative.app.ui.common

import android.widget.Toast
import fr.ytmusicnative.app.AppGraph

/** Message bref à l'utilisateur (thread principal), indépendant de l'écran affiché. */
fun AppGraph.toast(text: String) {
    Toast.makeText(app, text, Toast.LENGTH_SHORT).show()
}
