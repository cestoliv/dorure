package fr.chevro.dorure

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.test.platform.app.InstrumentationRegistry
import fr.chevro.dorure.design.DorureTheme
import java.io.File
import java.time.LocalDate
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Before
import org.junit.Rule

/**
 * The app without the keyboard of the system. That one comes at any time after a text field gets the
 * focus, and the tests do not wait for it. It moves the buttons, so a click could miss.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun TestApp(account: Account) {
    InterceptPlatformTextInput({ _, _ -> awaitCancellation() }) {
        DorureTheme { Dorure(account) }
    }
}

/** The app with a fake server, and what the tests of its lists share. */
abstract class AppTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    protected val context: Context =
        InstrumentationRegistry.getInstrumentation().targetContext.applicationContext
    protected val name = "test-${UUID.randomUUID()}"
    protected val screen = StateRestorationTester(compose)
    protected val server = FakeServer()
    protected var account by mutableStateOf(Account(context, name))
        private set
    protected val client get() = checkNotNull(account.open).client
    protected val today = LocalDate.now()

    @Before
    fun show() {
        screen.setContent { TestApp(account) }
    }

    /** What a new start of the app reads. */
    protected fun restart() = compose.runOnUiThread { account = Account(context, name) }

    @After
    fun clean() {
        server.close()
        context.deleteSharedPreferences(name)
        File(context.filesDir, name).deleteRecursively()
    }

    protected fun signIn(vararg rows: Pair<String, List<String>>) {
        server.rows = mapOf(*rows)
        compose.runOnUiThread { account.signIn(server.url, "olive@example.com", PASSWORD) }
        waitFor(hasTestTag("filter-all"))
    }

    protected fun waitFor(matcher: SemanticsMatcher) = compose.waitUntil(15_000) {
        compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()
    }

    protected fun tap(tag: String) {
        waitFor(hasTestTag(tag))
        compose.onNodeWithTag(tag).performClick()
    }

    /** The changes of this device. The edits wait for each other, so all earlier ones are done. */
    protected fun writes(): UInt {
        runBlocking(Dispatchers.Main) { account.edit {}.await() }
        return client.pendingCount()
    }

    protected fun task(number: Int) = client.task(uuid(number)).task

    protected fun left(tag: String) = compose.onNodeWithTag(tag).getUnclippedBoundsInRoot().left

    protected fun release() {
        compose.onRoot().performTouchInput { up() }
        compose.waitForIdle()
    }
}
