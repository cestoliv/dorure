package fr.chevro.dorure.design

import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class EmojiTest {
    /** Android 10 draws the emoji up to version 12, which are more than 1500. */
    @Test
    fun keepsTheEmojiThatTheDeviceDraws() {
        assertTrue("${Emoji.all.size}", Emoji.all.size > 1500)
        assertTrue(Emoji.all.any { it.id == "🚀" })
    }
}
