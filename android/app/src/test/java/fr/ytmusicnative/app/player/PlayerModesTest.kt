package fr.ytmusicnative.app.player

import androidx.media3.common.Player
import fr.ytmusicnative.app.ui.settings.LockScreenCheck
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerModesTest {
    @Test
    fun repeatCyclesOffAllOne() {
        assertEquals(Player.REPEAT_MODE_ALL, nextRepeatMode(Player.REPEAT_MODE_OFF))
        assertEquals(Player.REPEAT_MODE_ONE, nextRepeatMode(Player.REPEAT_MODE_ALL))
        assertEquals(Player.REPEAT_MODE_OFF, nextRepeatMode(Player.REPEAT_MODE_ONE))
    }

    @Test
    fun lockScreenProblems() {
        assertTrue(LockScreenCheck(true, true, null, null).problems().isEmpty())
        assertTrue(LockScreenCheck(true, true, true, true).problems().isEmpty())
        assertEquals(1, LockScreenCheck(true, true, true, false).problems().size)
        assertEquals(4, LockScreenCheck(false, false, false, false).problems().size)
    }
}
