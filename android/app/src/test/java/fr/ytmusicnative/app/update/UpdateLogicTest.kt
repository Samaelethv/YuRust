package fr.ytmusicnative.app.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateLogicTest {
    private val url = "https://github.com/Samaelethv/YuRust/releases/download/v0.9.5/yurust.apk"
    private val assets = listOf(
        ReleaseAsset("YuRust-Setup-0.9.5.exe", "https://github.com/Samaelethv/YuRust/releases/download/v0.9.5/YuRust-Setup-0.9.5.exe", 9),
        ReleaseAsset("yurust.apk", url, 1234),
    )

    @Test
    fun `versions comparées numériquement`() {
        assertEquals(listOf(0L, 9L, 10L), UpdateLogic.parseVersion("v0.9.10"))
        assertEquals(listOf(1L, 2L, 0L), UpdateLogic.parseVersion("1.2"))
        assertNull(UpdateLogic.parseVersion("abc"))
        assertNull(UpdateLogic.parseVersion("1.2.3.4"))
        assertTrue(UpdateLogic.isNewer("v0.9.10", "0.9.9"))
        assertTrue(UpdateLogic.isNewer("1.0.0", "0.9.4"))
        assertFalse(UpdateLogic.isNewer("v0.9.4", "0.9.4"))
        assertFalse(UpdateLogic.isNewer("v0.9.3", "0.9.4"))
    }

    @Test
    fun `une release plus récente avec l'APK est proposée`() {
        assertEquals(AppRelease("0.9.5", url, 1234), UpdateLogic.pick("v0.9.5", false, false, assets, "0.9.4"))
    }

    @Test
    fun `même version, brouillon, autre adresse ou APK absent ignorés`() {
        assertNull(UpdateLogic.pick("v0.9.4", false, false, assets, "0.9.4"))
        assertNull(UpdateLogic.pick("v0.9.5", true, false, assets, "0.9.4"))
        assertNull(UpdateLogic.pick("v0.9.5", false, true, assets, "0.9.4"))
        assertNull(UpdateLogic.pick("v0.9.5", false, false, listOf(ReleaseAsset("yurust.apk", "https://exemple.com/yurust.apk", 1)), "0.9.4"))
        assertNull(UpdateLogic.pick("v0.9.5", false, false, assets.take(1), "0.9.4"))
    }
}
