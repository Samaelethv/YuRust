package fr.ytmusicnative.app.library

import fr.ytmusicnative.app.ui.library.PlaylistEdit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PlaylistEditTest {
    @Test
    fun onlyRealNameChangesAreSent() {
        assertNull(PlaylistEdit.newName("Ma liste", "Ma liste"))
        assertNull(PlaylistEdit.newName("  Ma liste  ", "Ma liste"))
        assertNull(PlaylistEdit.newName("   ", "Ma liste"))
        assertEquals("Nouveau", PlaylistEdit.newName(" Nouveau ", "Ma liste"))
    }
}
