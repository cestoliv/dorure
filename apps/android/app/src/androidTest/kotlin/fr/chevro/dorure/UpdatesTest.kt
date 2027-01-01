package fr.chevro.dorure

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import fr.chevro.dorure.design.DorureTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class UpdatesTest {
    @get:Rule
    val compose = createComposeRule()

    private fun answer(tag: String, vararg files: String): String {
        val assets = files.joinToString { """{"browser_download_url":"https://x/$it"}""" }
        return """{"tag_name":"$tag","assets":[$assets]}"""
    }

    @Test
    fun onlyANewerReleaseWithAnApkCounts() {
        val files = arrayOf("appcast.xml", "Dorure.apk", "Dorure.dmg")
        val release = Release("0.1.10", "https://x/Dorure.apk")
        assertEquals(release, newerRelease(answer("v0.1.10", *files), "0.1.9"))
        assertNull(newerRelease(answer("v0.1.10", *files), "0.1.10"))
        assertNull(newerRelease(answer("v0.1.10", *files), "0.2.0"))
        assertNull(newerRelease(answer("v0.1.10", "Dorure.dmg"), "0.1.9"))
        assertNull(newerRelease(answer("nightly", *files), "0.1.9"))
    }

    @Test
    fun theDialogWaitsForTheDownloadAndOffersToTryAgain() {
        var isInstalling by mutableStateOf(false)
        var hasFailed by mutableStateOf(false)
        var isDismissed = false
        compose.setContent {
            DorureTheme {
                UpdateDialog("0.1.1", isInstalling, hasFailed, { isDismissed = true }) {
                    isInstalling = true
                }
            }
        }
        val install = compose.onNodeWithTag("update-install")
        install.assertTextEquals("Update").performClick()
        install.assertIsNotEnabled()
        isInstalling = false
        hasFailed = true
        install.assertTextEquals("Try again").assertIsEnabled()
        compose.onNodeWithTag("update-later").performClick()
        compose.runOnIdle { assertTrue(isDismissed) }
    }
}
