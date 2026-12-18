package fr.ytmusicnative.app.player

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.ytm_mobile.LikeStatus

class LikeStateTest {
    @Test
    fun `un titre des titres aimés du compte est aimé`() {
        val s = LikeState(liked = setOf("a"))
        assertTrue(s.isLiked("a"))
        assertFalse(s.isLiked("b"))
    }

    @Test
    fun `le statut porté par le titre sert en dernier recours`() {
        assertTrue(LikeState().isLiked("a", LikeStatus.LIKE))
        assertFalse(LikeState().isLiked("a", LikeStatus.INDIFFERENT))
    }

    @Test
    fun `un choix fait dans l'app l'emporte, dans les deux sens`() {
        val s = LikeState(liked = setOf("a"))
        assertFalse(s.with("a", false).isLiked("a"))
        assertTrue(s.with("b", true).isLiked("b"))
        assertFalse(LikeState().with("c", false).isLiked("c", LikeStatus.LIKE))
    }
}
