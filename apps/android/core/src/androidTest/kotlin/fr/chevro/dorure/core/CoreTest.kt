package fr.chevro.dorure.core

import android.database.sqlite.SQLiteDatabase
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import fr.chevro.dorure.domain.NewLabel
import java.io.File
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

private const val WORKSPACE = "00000000-0000-0000-0000-000000000001"
private const val ACTOR = "00000000-0000-0000-0000-000000000002"
private val shop = NewLabel(name = "Shop", color = null, prompt = "", scopeProjectIds = listOf())

private fun context(now: String = "2026-03-01T10:00") = QuickAddContext(
    now = now,
    projects = listOf(),
    labels = listOf(),
    people = listOf(),
    plain = listOf()
)

@RunWith(AndroidJUnit4::class)
class CoreTest {
    private lateinit var folder: File
    private lateinit var client: Client

    /** A store in a new folder. Nothing listens on the port of its server. */
    @Before
    fun openClient() {
        val cache = InstrumentationRegistry.getInstrumentation().targetContext.cacheDir
        folder = cache.resolve(UUID.randomUUID().toString()).apply { check(mkdirs()) }
        client = open()
    }

    @After
    fun closeClient() {
        client.close()
        folder.deleteRecursively()
    }

    private val store get() = folder.resolve("dorure.db")

    private fun open() = Client.open(store.path, "http://127.0.0.1:1", "dct_a")

    /**
     * Only a pull adds a workspace, so this writes the row that a pull would write. The client is
     * closed meanwhile, because the SQLite of Android breaks a file that a [Client] has open.
     */
    private fun addWorkspace() {
        client.close()
        SQLiteDatabase.openDatabase(store.path, null, SQLiteDatabase.OPEN_READWRITE).use {
            it.execSQL("INSERT INTO actors VALUES ('$WORKSPACE', '$ACTOR')")
        }
        client = open()
    }

    @Test
    fun parsesALine() {
        val added = parseQuickAdd("Hello Dorure p1 tomorrow", context())
        assertEquals("Hello Dorure", added.title)
        assertEquals(Priority.P1, added.priority)
        assertEquals(Moment(date = "2026-03-02", time = null), added.due)
    }

    @Test
    fun refusesAWrongClock() {
        val error = assertThrows(CoreException.Refused::class.java) {
            parseQuickAdd("Hello", context(now = "tomorrow"))
        }
        assertEquals("invalid", error.code)
    }

    @Test
    fun aListenerCanCallTheClient() {
        addWorkspace()
        var names = listOf<String>()
        val subscription = client.subscribe(object : Listener {
            override fun changed(change: Change) {
                names = client.labels(WORKSPACE).map { it.name }
            }
        })
        client.createLabel(WORKSPACE, shop)
        assertEquals(listOf("Shop"), names)
        assertEquals(1u, client.pendingCount())
        client.unsubscribe(subscription)
    }

    @Test
    fun syncWithoutAServerIsOffline() {
        assertThrows(CoreException.Offline::class.java) {
            runBlocking(Dispatchers.IO) { client.sync() }
        }
    }

    @Test
    fun stopEndsRun() = runBlocking {
        val run = launch(Dispatchers.IO) { client.run() }
        // A stop from before the start of `run` is lost, so this one repeats until `run` ends.
        withTimeout(30_000) {
            while (run.isActive) {
                client.stop()
                delay(10)
            }
        }
    }

    @Test
    fun cancellingTheJobEndsRun() = runBlocking {
        val run = launch(Dispatchers.IO) { client.run() }
        delay(500)
        assertTrue(run.isActive)
        withTimeout(30_000) { run.cancelAndJoin() }
        assertTrue(client.workspaces().isEmpty())
    }

    /** It is not a [CoreException], but an app can catch it. */
    @Test
    fun aWrongIdIsAnException() {
        addWorkspace()
        val scoped = shop.copy(scopeProjectIds = listOf("nope"))
        val calls = listOf<() -> Unit>(
            { client.task("nope") },
            { client.createLabel("", shop) },
            // Inside a record too.
            { client.createLabel(WORKSPACE, scoped) }
        )
        for (call in calls) {
            val error = assertThrows(Exception::class.java) { call() }
            assertFalse("$error", error is CoreException)
        }
        // The client still works.
        client.createLabel(WORKSPACE, shop)
        assertEquals(listOf("Shop"), client.labels(WORKSPACE).map { it.name })
    }
}
