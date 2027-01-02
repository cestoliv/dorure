package fr.chevro.dorure

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.core.content.edit
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.domain.NewTask
import fr.chevro.dorure.domain.Status
import java.io.File
import java.time.LocalDate
import java.util.UUID
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ShellTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val context: Context =
        InstrumentationRegistry.getInstrumentation().targetContext.applicationContext

    /** Not the account of the app on this device. */
    private val name = "test-${UUID.randomUUID()}"
    private val screen = StateRestorationTester(compose)
    private val server = FakeServer()
    private var account by mutableStateOf(Account(context, name))

    @Before
    fun show() {
        screen.setContent { DorureTheme { Dorure(account) } }
    }

    private fun start() = compose.runOnUiThread { account = Account(context, name) }

    @After
    fun clean() {
        server.close()
        context.deleteSharedPreferences(name)
        File(context.filesDir, name).deleteRecursively()
    }

    private fun waitFor(matcher: SemanticsMatcher) = compose.waitUntil(15_000) {
        compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()
    }

    private fun tap(tag: String) = compose.onNodeWithTag(tag).performClick()

    private fun type(tag: String, text: String) =
        compose.onNodeWithTag(tag).performScrollTo().performTextReplacement(text)

    private fun signIn(password: String = PASSWORD) {
        type("login-server", server.url)
        type("login-email", "olive@example.com")
        type("login-password", password)
        compose.onNodeWithTag("login-submit").performScrollTo().performClick()
    }

    private fun back() {
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    @Test
    fun aWrongPasswordKeepsTheFields() {
        compose.onNodeWithTag("login-submit").assertIsNotEnabled()
        signIn("wrong")
        waitFor(hasTestTag("login-error"))
        compose.onNodeWithTag("login-error")
            .assertTextContains("The email or the password is wrong.")
        compose.onNodeWithTag("login-email").assertTextContains("olive@example.com")
        signIn()
        waitFor(hasTestTag("empty-today"))
    }

    @Test
    fun eachTabOpensAndBackReturnsToToday() {
        signIn()
        waitFor(hasTestTag("empty-today"))
        compose.onNodeWithTag("tab-today").assertIsSelected()
        for ((tab, content) in listOf(
            "tab-inbox" to "empty-inbox",
            "tab-upcoming" to "empty-upcoming",
            "tab-search" to "search-text",
            "tab-browse" to "browse-licences"
        )) {
            tap(tab)
            waitFor(hasTestTag(content))
            compose.onNodeWithTag(tab).assertIsSelected()
        }
        tap("tab-today")
        compose.onNodeWithTag("tab-today").assertIsSelected()
        tap("tab-browse")
        waitFor(hasTestTag("browse-licences"))
        tap("browse-licences")
        waitFor(hasTestTag("licences-text"))
        back()
        compose.onNodeWithTag("tab-browse").assertIsSelected()
        back()
        compose.onNodeWithTag("tab-today").assertIsSelected()
    }

    @Test
    fun aListIsNotEmptyBeforeTheFirstPull() {
        server.answersPulls = false
        signIn()
        waitFor(hasTestTag("loading"))
        // The server refuses the sync, so the app says so.
        waitFor(hasTestTag("offline-banner"))
        compose.onNodeWithTag("loading").assertIsDisplayed()
        server.answersPulls = true
        waitFor(hasTestTag("empty-today"))
        compose.onNodeWithTag("offline-banner").assertDoesNotExist()
    }

    @Test
    fun aTaskShowsInItsPlaces() {
        signIn()
        waitFor(hasTestTag("empty-today"))
        addTask("Paint the door", LocalDate.now())
        waitFor(hasText("Paint the door"))
        tap("tab-upcoming")
        waitFor(hasTestTag("empty-upcoming"))
        tap("tab-search")
        compose.onNodeWithTag("search-text").performTextInput("doo")
        waitFor(hasText("Paint the door"))
    }

    @Test
    fun anEndedSessionKeepsTheStore() {
        signIn()
        waitFor(hasTestTag("empty-today"))
        server.isSessionLive = false
        addTask("Paint the door", LocalDate.now())
        waitFor(hasTestTag("login-error"))
        compose.onNodeWithTag("login-email").assertTextContains("olive@example.com")
        server.isSessionLive = true
        signIn()
        waitFor(hasText("Paint the door"))
    }

    @Test
    fun signOutTellsWhatIsLostAndDeletesTheStore() {
        signIn()
        waitFor(hasTestTag("empty-today"))
        addTask("Paint the door", LocalDate.now())
        tap("tab-browse")
        waitFor(hasTestTag("browse-sign-out"))
        tap("browse-sign-out")
        waitFor(hasText("The server does not have 1 change yet. It will be lost."))
        tap("sign-out-confirm")
        waitFor(hasTestTag("login-server"))
        compose.waitUntil(15_000) { !account.isBusy }
        assertTrue("/v1/auth/sign-out" in server.calls)
        assertEquals(listOf<File>(), File(context.filesDir, name).listFiles()?.toList())
        // A new start does not find the session either.
        compose.runOnUiThread { assertEquals(null, Account(context, name).open) }
    }

    @Test
    fun anInvitationMakesAnAccount() {
        tap("login-invitation")
        waitFor(hasTestTag("invitation-link"))
        type("invitation-link", "https://example.com/")
        tap("invitation-continue")
        waitFor(hasTestTag("invitation-error"))
        type("invitation-link", "${server.url}/invitation#secret")
        tap("invitation-continue")
        waitFor(hasTestTag("invitation-name"))
        type("invitation-name", "Olive")
        type("invitation-new-password", "short")
        compose.onNodeWithTag("invitation-sign-up").assertIsNotEnabled()
        type("invitation-new-password", PASSWORD)
        compose.onNodeWithTag("invitation-sign-up").performScrollTo().performClick()
        waitFor(hasTestTag("empty-today"))
    }

    @Test
    fun aNewStartOpensTheAccount() {
        signIn()
        waitFor(hasTestTag("empty-today"))
        compose.runOnUiThread {
            val open = checkNotNull(Account(context, name).open)
            assertEquals("olive@example.com", open.email)
            assertEquals("Personal", open.client.workspaces().single().name)
        }
    }

    @Test
    fun aRotationKeepsTheInvitationAndItsError() {
        tap("login-invitation")
        waitFor(hasTestTag("invitation-link"))
        type("invitation-link", "${server.url}/invitation#secret")
        tap("invitation-continue")
        waitFor(hasTestTag("invitation-email"))
        type("invitation-email", "olive@example.com")
        type("invitation-password", "wrong")
        compose.onNodeWithTag("invitation-join").performScrollTo().performClick()
        waitFor(hasTestTag("invitation-error"))
        compose.onNodeWithTag("invitation-error").assertIsDisplayed()
        screen.emulateSavedInstanceStateRestore()
        compose.onNodeWithTag("invitation-error").assertIsDisplayed()
        compose.onNodeWithTag("invitation-email").assertTextContains("olive@example.com")
        // The error is not about the login.
        back()
        waitFor(hasTestTag("login-submit"))
        compose.onNodeWithTag("login-error").assertDoesNotExist()
    }

    @Test
    fun aNewAccountThatCannotSignInGoesToTheLogin() {
        tap("login-invitation")
        waitFor(hasTestTag("invitation-link"))
        type("invitation-link", "${server.url}/invitation#secret")
        tap("invitation-continue")
        waitFor(hasTestTag("invitation-name"))
        type("invitation-name", "Olive")
        // The fake server makes the account, and refuses to sign in with this one.
        type("invitation-new-password", "another long password")
        compose.onNodeWithTag("invitation-sign-up").performScrollTo().performClick()
        waitFor(hasTestTag("login-error"))
        compose.onNodeWithTag("login-email").assertTextContains("olive@example.com")
        assertFalse(account.needsSignIn)
    }

    @Test
    fun aForgottenPasswordAsksForAMail() {
        type("login-server", "http://127.0.0.1:1")
        type("login-email", "old@example.com")
        compose.onNodeWithTag("login-forgot").performScrollTo().performClick()
        waitFor(hasTestTag("forgot-submit"))
        tap("forgot-submit")
        waitFor(hasTestTag("forgot-error"))
        type("forgot-server", server.url)
        type("forgot-email", "olive@example.com")
        compose.onNodeWithTag("forgot-submit").performScrollTo().performClick()
        waitFor(hasTestTag("forgot-sent"))
        assertTrue("/v1/auth/forgot-password" in server.calls)
        compose.onNodeWithTag("forgot-submit").assertDoesNotExist()
        back()
        waitFor(hasTestTag("login-email"))
        compose.onNodeWithTag("login-email").assertTextContains("olive@example.com")
        compose.onNodeWithTag("login-server").assertTextContains(server.url)
    }

    private val store get() =
        File(context.filesDir, "$name/00000000-0000-0000-0000-000000000003/dorure.db")

    private fun damageTheStore() {
        store.parentFile!!.mkdirs()
        store.writeText("This is not a database. ".repeat(100))
    }

    private fun deleteTheStore() {
        // It comes last, when the button is enabled.
        waitFor(hasTestTag("login-error"))
        compose.onNodeWithTag("login-delete-data").performScrollTo().performClick()
        waitFor(hasTestTag("delete-data-confirm"))
        tap("delete-data-confirm")
        compose.waitUntil(15_000) { !store.exists() && !account.isBusy }
        compose.onNodeWithTag("login-delete-data").assertDoesNotExist()
    }

    @Test
    fun aDamagedStoreCanBeDeleted() {
        damageTheStore()
        signIn()
        waitFor(hasTestTag("login-delete-data"))
        // The app does not use the new session.
        compose.waitUntil(15_000) { "/v1/auth/sign-out" in server.calls }
        deleteTheStore()
        signIn()
        waitFor(hasTestTag("empty-today"))
    }

    @Test
    fun aStartWithADamagedStoreForgetsTheSessionAfterTheDeletion() {
        damageTheStore()
        // What an earlier sign-in left.
        context.getSharedPreferences(name, Context.MODE_PRIVATE).edit(commit = true) {
            putString("server", server.url)
            putString("email", "olive@example.com")
            putString("token", "dst_test")
            putString("user", "00000000-0000-0000-0000-000000000003")
        }
        start()
        deleteTheStore()
        start()
        compose.runOnUiThread { assertEquals(null, account.open) }
    }

    @Test
    fun aFailedSignInDropsTheSessionOfAnotherServer() {
        damageTheStore()
        context.getSharedPreferences(name, Context.MODE_PRIVATE).edit(commit = true) {
            putString("server", "http://127.0.0.1:1")
            putString("email", "olive@example.com")
            putString("token", "dst_other")
            putString("user", "00000000-0000-0000-0000-000000000003")
        }
        start()
        signIn()
        compose.waitUntil(15_000) { "/v1/auth/sign-out" in server.calls && !account.isBusy }
        val saved = context.getSharedPreferences(name, Context.MODE_PRIVATE)
        assertEquals(server.url, saved.getString("server", null))
        assertEquals(null, saved.getString("token", null))
    }

    @Test
    fun aJoinWithADamagedStoreGoesToTheLogin() {
        damageTheStore()
        tap("login-invitation")
        waitFor(hasTestTag("invitation-link"))
        type("invitation-link", "${server.url}/invitation#secret")
        tap("invitation-continue")
        waitFor(hasTestTag("invitation-email"))
        type("invitation-email", "olive@example.com")
        type("invitation-password", PASSWORD)
        compose.onNodeWithTag("invitation-join").performScrollTo().performClick()
        deleteTheStore()
        compose.onNodeWithTag("login-email").assertTextContains("olive@example.com")
    }

    @Test
    fun aDeletedTaskSaysSo() {
        signIn()
        waitFor(hasTestTag("empty-today"))
        addTask("Paint the door", LocalDate.now())
        waitFor(hasText("Paint the door"))
        compose.onNodeWithText("Paint the door").performClick()
        compose.onNodeWithTag("tab-today").assertDoesNotExist()
        val client = checkNotNull(account.open).client
        client.deleteTask(client.search("door", 1u).single().task.task.id)
        waitFor(hasTestTag("task-gone"))
    }

    private fun addTask(title: String, due: LocalDate) {
        val client = checkNotNull(account.open).client
        val task = NewTask(
            title = title,
            projectId = null,
            parentTaskId = null,
            descriptionMd = null,
            priority = 4,
            startDate = null,
            startTime = null,
            dueDate = "$due",
            dueTime = null,
            recurrence = null,
            reminders = null,
            status = Status.TODO,
            closeReason = null,
            assigneeId = null,
            delegateId = null,
            labelIds = listOf(),
            position = null
        )
        client.createTask(client.workspaces().single().id, task)
    }
}
