package fr.chevro.dorure

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.test.ext.junit.runners.AndroidJUnit4
import fr.chevro.dorure.core.TaskPlace
import fr.chevro.dorure.domain.CloseKind
import fr.chevro.dorure.domain.Status
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

private val columns = listOf("draft", "todo", "in_progress", "error", "done", "cancelled")

@RunWith(AndroidJUnit4::class)
class BoardTest : AppTest() {
    private val tasks = "tasks" to listOf(
        task(11, "Paint", project = 23),
        task(12, "Door", project = 23),
        task(13, "Plan", project = 23, status = "draft"),
        task(14, "Port", project = 23, status = "in_progress"),
        task(15, "Retry", project = 23, status = "error")
    )

    private fun openBoard(vararg rows: Pair<String, List<String>> = arrayOf(tasks)) {
        signIn("projects" to listOf(project(23, "Mobile"), project(24, "Travel")), *rows)
        openProject("Mobile")
        tap("view-board")
        waitFor(hasTestTag("board-tab-todo") and isSelected())
    }

    private fun openProject(name: String) {
        tap("tab-browse")
        waitFor(hasText(name))
        compose.onNodeWithText(name).performClick()
        waitFor(hasTestTag("view-board"))
    }

    private fun show(column: String) {
        compose.onNodeWithTag("board-tab-$column").performScrollTo().performClick()
        waitFor(hasTestTag("board-tab-$column") and isSelected())
        compose.waitForIdle()
    }

    private fun waitForCard(title: String) = waitFor(hasTestTag("board-card-$title"))

    private fun waitForNoCard(title: String) = compose.waitUntil(15_000) {
        compose.onAllNodes(hasTestTag("board-card-$title")).fetchSemanticsNodes().isEmpty()
    }

    private fun waitForStatus(number: Int, status: Status) =
        compose.waitUntil(15_000) { task(number).status == status }

    /** Presses a card until it lifts. The finger stays down. */
    private fun lift(title: String) {
        waitForCard(title)
        compose.onNodeWithTag("board-card-$title").performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(1_000)
        compose.waitForIdle()
    }

    private fun moveToTab(column: String) {
        val tab = compose.onNodeWithTag("board-tab-$column").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput { moveTo(tab.center) }
        compose.waitForIdle()
    }

    private fun drop(title: String, column: String) {
        waitForCard(title)
        compose.onNodeWithTag("board-tab-$column").performScrollTo()
        lift(title)
        moveToTab(column)
        release()
    }

    private fun isOn(column: String) =
        compose.onAllNodes(hasTestTag("board-tab-$column") and isSelected())
            .fetchSemanticsNodes().isNotEmpty()

    private fun moveToEdge(isRight: Boolean) = compose.onRoot().performTouchInput {
        moveTo(Offset(if (isRight) width - 5f else 5f, height * .6f))
    }

    private fun actions(title: String) = compose.onNodeWithTag("board-card-$title")
        .fetchSemanticsNode().config[SemanticsActions.CustomActions]

    private fun act(title: String, label: String) {
        waitForCard(title)
        val action = actions(title).single { it.label == label }
        compose.runOnUiThread { action.action() }
    }

    @Test
    fun aBoardHasSixColumnsWithCounts() {
        openBoard("tasks" to (11..19).map { task(it, "Task $it", project = 23) })
        val lefts = columns.map { left("board-tab-$it") }
        assertEquals(lefts.sorted(), lefts)
        compose.onNodeWithTag("board-tab-todo").assertTextContains("9").assertIsSelected()
        compose.onNodeWithTag("board-tab-done").assertTextContains("0")
        client.addTask(TaskPlace.Project(uuid(23)), "Tenth", Status.TODO, "$today")
        waitFor(hasTestTag("board-tab-todo") and hasText("10"))
        assertEquals(lefts, columns.map { left("board-tab-$it") })
    }

    @Test
    fun aTabShowsItsPage() {
        openBoard()
        for ((column, title) in listOf("draft" to "Plan", "error" to "Retry", "todo" to "Door")) {
            show(column)
            compose.onNodeWithTag("board-card-$title").assertIsDisplayed()
        }
        show("cancelled")
        compose.onNodeWithTag("board-tab-cancelled").assertIsDisplayed()
        waitFor(hasTestTag("empty-cancelled"))
    }

    @Test
    fun theTitleScrollsAwayAndTheTabsStay() {
        openBoard("tasks" to (11..40).map { task(it, "Task $it", project = 23) })
        waitForCard("Task 14")
        compose.onNodeWithTag("board-card-Task 14").performTouchInput { swipeUp() }
        compose.waitUntil(5_000) {
            compose.onAllNodes(hasTestTag("view-board")).fetchSemanticsNodes()
                .none { it.boundsInRoot.height > 0 }
        }
        compose.onNodeWithTag("board-tab-todo").assertIsDisplayed()
    }

    @Test
    fun aCardShowsItsSubProject() {
        openBoard(
            "projects" to listOf(project(23, "Mobile"), project(25, "Widgets", parent = 23)),
            "tasks" to listOf(task(11, "Paint", project = 23), task(12, "Door", project = 25))
        )
        waitForCard("Door")
        compose.onNodeWithTag("board-card-Door").assertTextContains("Widgets")
        compose.onNode(hasTestTag("board-card-Paint") and hasText("Mobile")).assertDoesNotExist()
        compose.onNodeWithTag("board-card-Door").performClick()
        waitForNoCard("Door")
    }

    @Test
    fun aFilterAppliesToTheBoard() {
        openBoard(
            "bots" to listOf(bot(21, "Forge")),
            "tasks" to listOf(
                task(11, "Paint", project = 23),
                task(12, "Sign", project = 23, delegate = 21)
            )
        )
        waitForCard("Paint")
        tap("filter-bots")
        waitForNoCard("Paint")
        waitForCard("Sign")
        compose.onNodeWithTag("board-tab-todo").assertTextContains("1")
    }

    @Test
    fun aDropOnATabSetsTheStatus() {
        openBoard()
        drop("Paint", "in_progress")
        waitForStatus(11, Status.IN_PROGRESS)
        show("in_progress")
        waitForCard("Paint")
        assertEquals(1u, writes())
    }

    @Test
    fun aDropThatChangesNothingWritesNothing() {
        openBoard()
        drop("Paint", "error")
        drop("Paint", "todo")
        lift("Paint")
        release()
        // The next page looks out at the edge. Its card keeps its own status.
        waitForCard("Port")
        compose.onNodeWithTag("board-card-Port").performTouchInput {
            down(centerLeft + Offset(9f, 0f))
        }
        compose.mainClock.advanceTimeBy(600)
        release()
        lift("Port")
        compose.onRoot().performTouchInput { cancel() }
        compose.waitForIdle()
        assertEquals(0u, writes())
        // No task opened.
        compose.onNodeWithTag("board-tab-todo").assertExists()
    }

    /** Brings the next page in, and lets go without speed, a little left of the center. */
    private fun swipeGently() {
        compose.onRoot().performTouchInput {
            down(Offset(width * .95f, height * .7f))
            for (step in 1..40) {
                // It slows down to the end.
                val rest = 1f - step / 40f
                moveTo(Offset(width * (.25f + .7f * rest * rest), height * .7f), 16)
            }
            advanceEventTime(200)
            up()
        }
        compose.waitForIdle()
    }

    private fun checkSwipeAfter(gesture: () -> Unit) {
        openBoard()
        waitForCard("Paint")
        gesture()
        compose.waitForIdle()
        compose.onNodeWithTag("board-tab-todo").assertIsSelected()
        swipeGently()
        compose.onNodeWithTag("board-tab-in_progress").assertIsSelected()
        assertEquals(0u, writes())
    }

    @Test
    fun aGentleSwipeTurnsThePage() = checkSwipeAfter {}

    @Test
    fun aGentleSwipeAfterALiftTurnsThePage() = checkSwipeAfter {
        lift("Paint")
        release()
    }

    @Test
    fun aGentleSwipeAfterAMoveTurnsThePage() = checkSwipeAfter {
        lift("Paint")
        compose.onRoot().performTouchInput { moveBy(Offset(0f, 300f)) }
        release()
    }

    @Test
    fun aGentleSwipeAfterARefusedDropTurnsThePage() = checkSwipeAfter {
        compose.onNodeWithTag("board-tab-error").performScrollTo()
        lift("Paint")
        moveToTab("error")
        release()
    }

    /** A mouse is the same pointer after its button goes up. */
    @Test
    fun aMouseStillClicksAfterALift() {
        openBoard()
        waitForCard("Paint")
        val card = compose.onNodeWithTag("board-card-Paint")
        card.performMouseInput {
            moveTo(center)
            press()
        }
        compose.mainClock.advanceTimeBy(1_000)
        compose.waitForIdle()
        card.performMouseInput { release() }
        compose.waitForIdle()
        compose.onNodeWithTag("board-tab-todo").assertIsSelected()
        card.performMouseInput { click() }
        waitForNoCard("Paint")
    }

    @Test
    fun aTrembleOntoATabIsNoDrop() {
        openBoard()
        waitForCard("Paint")
        val tab = compose.onNodeWithTag("board-tab-in_progress").fetchSemanticsNode().boundsInRoot
        val card = compose.onNodeWithTag("board-card-Paint").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput { down(Offset(tab.center.x, card.top + 1)) }
        compose.mainClock.advanceTimeBy(1_000)
        compose.waitForIdle()
        // Less than the touch slop, and already on the tab.
        compose.onRoot().performTouchInput {
            val end = Offset(tab.center.x, tab.bottom - 1)
            assertTrue(card.top + 1 - end.y < viewConfiguration.touchSlop)
            moveTo(end)
        }
        compose.waitForIdle()
        compose.onNodeWithTag("board-tab-todo").assertIsSelected()
        release()
        assertEquals(0u, writes())
    }

    @Test
    fun aDropOnDoneAsksForTheReason() {
        openBoard()
        drop("Paint", "done")
        waitFor(hasTestTag("close-reason-completed") and isSelected())
        compose.onNodeWithTag("close-reason-wont_do").assertDoesNotExist()
        compose.onNodeWithText("Cancel").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("close-submit").assertDoesNotExist()
        assertEquals(0u, writes())
        drop("Paint", "done")
        tap("close-reason-merged_pr")
        compose.onNodeWithTag("close-url").performTextInput(" https://example.com/pull/408 ")
        screen.emulateSavedInstanceStateRestore()
        tap("close-submit")
        waitForStatus(11, Status.DONE)
        val reason = checkNotNull(task(11).closeReason)
        assertEquals(CloseKind.MERGED_PR, reason.kind)
        assertEquals("https://example.com/pull/408", reason.url)
        show("done")
        waitFor(hasTestTag("board-card-Paint") and hasText("Merged #408"))
        tap("undo")
        waitForStatus(11, Status.TODO)
    }

    @Test
    fun aCancelledTaskNeedsNoUrl() {
        openBoard()
        act("Paint", "Move to Cancelled")
        waitFor(hasTestTag("close-reason-wont_do") and isSelected())
        tap("close-reason-failed")
        tap("close-submit")
        waitForStatus(11, Status.CANCELLED)
        assertEquals(CloseKind.FAILED, task(11).closeReason?.kind)
        assertEquals(null, task(11).closeReason?.url)
    }

    @Test
    fun theEdgeTurnsThePage() {
        openBoard()
        lift("Paint")
        compose.mainClock.autoAdvance = false
        moveToEdge(isRight = true)
        compose.mainClock.advanceTimeBy(350)
        compose.onNodeWithTag("board-tab-todo").assertIsSelected()
        compose.mainClock.advanceTimeBy(100)
        compose.onNodeWithTag("board-tab-in_progress").assertIsSelected()
        // Again, after the page stands still.
        var waited = 0
        while (!isOn("error") && waited < 3_000) {
            compose.mainClock.advanceTimeBy(50)
            waited += 50
        }
        assertTrue("$waited ms", waited in 350..<1_500)
        moveToEdge(isRight = false)
        compose.mainClock.advanceTimeBy(450)
        compose.onNodeWithTag("board-tab-in_progress").assertIsSelected()
        compose.onRoot().performTouchInput { moveTo(center) }
        compose.mainClock.autoAdvance = true
        release()
        waitForStatus(11, Status.IN_PROGRESS)
        compose.onNodeWithTag("board-card-Paint").assertIsDisplayed()
        assertEquals(1u, writes())
    }

    @Test
    fun aDropOnTheErrorPageWritesNothing() {
        openBoard()
        show("in_progress")
        lift("Port")
        compose.mainClock.autoAdvance = false
        moveToEdge(isRight = true)
        compose.mainClock.advanceTimeBy(450)
        compose.onRoot().performTouchInput { moveTo(center) }
        compose.mainClock.autoAdvance = true
        compose.waitForIdle()
        compose.onNodeWithTag("board-tab-error").assertIsSelected()
        release()
        assertEquals(0u, writes())
    }

    @Test
    fun theBoardIsKeptForItsProject() {
        openBoard()
        openProject("Travel")
        compose.onNodeWithTag("view-list").assertIsSelected()
        restart()
        openProject("Mobile")
        waitFor(hasTestTag("board-tab-todo"))
        compose.onNodeWithTag("view-board").assertIsSelected()
        tap("view-list")
        waitFor(hasTestTag("task-row-Paint"))
        restart()
        openProject("Mobile")
        waitFor(hasTestTag("task-row-Paint"))
    }

    @Test
    fun aNewTaskGetsTheStatusOfItsColumn() {
        openBoard()
        for ((column, status) in listOf(
            "draft" to Status.DRAFT,
            "in_progress" to Status.IN_PROGRESS
        )) {
            show(column)
            tap("add-to-$column")
            waitFor(hasTestTag("add-task-title"))
            compose.onNodeWithTag("add-task-title").performTextInput("For $column")
            screen.emulateSavedInstanceStateRestore()
            tap("add-task-submit")
            waitForCard("For $column")
            val added = client.search("For $column", 1u).single().task.task
            assertEquals(status, added.status)
            assertEquals(uuid(23), added.projectId)
        }
        show("error")
        compose.onNodeWithTag("add-to-error").assertDoesNotExist()
    }

    @Test
    fun theMovesAreActionsToo() {
        openBoard()
        waitForCard("Paint")
        assertEquals(
            listOf("Move to Draft", "Move to In progress", "Move to Done", "Move to Cancelled"),
            actions("Paint").map { it.label }
        )
        act("Paint", "Move to Draft")
        waitForStatus(11, Status.DRAFT)
        act("Door", "Move to Done")
        tap("close-submit")
        waitForStatus(12, Status.DONE)
        show("done")
        // A closed task can only open again.
        waitForCard("Door")
        assertEquals(
            listOf("Move to Draft", "Move to Todo", "Move to In progress"),
            actions("Door").map { it.label }
        )
        drop("Door", "cancelled")
        compose.onNodeWithTag("close-submit").assertDoesNotExist()
        act("Door", "Move to Todo")
        waitForStatus(12, Status.TODO)
        assertEquals(null, task(12).closeReason)
    }

    @Test
    fun aCardThatGoesAwayEndsItsDragAndItsSheet() {
        openBoard()
        lift("Paint")
        moveToTab("in_progress")
        client.deleteTask(uuid(11))
        waitForNoCard("Paint")
        release()
        act("Door", "Move to Done")
        waitFor(hasTestTag("close-submit"))
        client.deleteTask(uuid(12))
        compose.waitUntil(5_000) {
            compose.onAllNodes(hasTestTag("close-submit")).fetchSemanticsNodes().isEmpty()
        }
        assertEquals(2u, writes())
    }

    @Test
    fun aDropInPlaceKeepsTheStatusOfASync() {
        openBoard()
        lift("Paint")
        server.rows = server.rows +
            ("tasks" to listOf(task(11, "Paint", project = 23, status = "in_progress")))
        runBlocking { client.sync() }
        waitForNoCard("Door")
        release()
        assertEquals(0u, writes())
        assertEquals(Status.IN_PROGRESS, task(11).status)
    }

    @Test
    fun aFingerThatWaitsOnATabTurnsNoPage() {
        openBoard()
        lift("Paint")
        val tabs = compose.onNodeWithTag("board-tab-todo").fetchSemanticsNode().boundsInRoot
        compose.mainClock.autoAdvance = false
        compose.onRoot().performTouchInput { moveTo(Offset(width - 5f, tabs.center.y)) }
        compose.mainClock.advanceTimeBy(1_500)
        compose.onNodeWithTag("board-tab-todo").assertIsSelected()
        compose.onRoot().performTouchInput { cancel() }
        compose.mainClock.autoAdvance = true
        assertEquals(0u, writes())
    }

    @Test
    fun aFilterKeepsThePage() {
        openBoard(
            "bots" to listOf(bot(21, "Forge")),
            "tasks" to listOf(
                task(11, "Paint", project = 23, status = "in_progress"),
                task(12, "Sign", project = 23, status = "in_progress", delegate = 21)
            )
        )
        show("in_progress")
        waitForCard("Paint")
        tap("filter-bots")
        waitForNoCard("Paint")
        compose.onNodeWithTag("board-card-Sign").assertIsDisplayed()
        compose.onNodeWithTag("board-tab-in_progress").assertIsSelected().assertTextContains("1")
    }

    @Test
    fun aScreenThatGoesAwayEndsTheDrag() {
        openBoard()
        lift("Paint")
        moveToTab("in_progress")
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitForNoCard("Paint")
        release()
        assertEquals(0u, writes())
        openProject("Mobile")
        drop("Paint", "in_progress")
        waitForStatus(11, Status.IN_PROGRESS)
    }

    @Test
    fun aCardThatASyncMovesKeepsItsNewStatus() {
        openBoard()
        lift("Paint")
        server.rows = server.rows +
            ("tasks" to listOf(task(11, "Paint", project = 23, status = "draft")))
        runBlocking { client.sync() }
        waitForNoCard("Door")
        moveToTab("draft")
        release()
        assertEquals(0u, writes())
        assertEquals(Status.DRAFT, task(11).status)
    }
}
