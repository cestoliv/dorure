package fr.chevro.dorure

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertContentDescriptionContains
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import fr.chevro.dorure.core.Change
import fr.chevro.dorure.core.Listener
import fr.chevro.dorure.core.TaskEdit
import fr.chevro.dorure.core.TaskFilter
import fr.chevro.dorure.core.TaskPlace
import fr.chevro.dorure.domain.CloseKind
import fr.chevro.dorure.domain.Status
import java.time.DayOfWeek
import java.time.temporal.TemporalAdjusters
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ListTest : AppTest() {
    private fun waitForRow(title: String) = waitFor(hasTestTag("task-row-$title"))

    private fun waitForNoRow(title: String) = compose.waitUntil(15_000) {
        compose.onAllNodes(hasTestTag("task-row-$title")).fetchSemanticsNodes().isEmpty()
    }

    private fun swipe(title: String, from: Float, to: Float) =
        compose.onNodeWithTag("task-row-$title").performTouchInput {
            swipe(center.copy(x = width * from), center.copy(x = width * to), 400)
        }

    /** Some actions come a moment after the row. */
    private fun act(title: String, label: String) {
        fun action() = compose.onNodeWithTag("task-row-$title").fetchSemanticsNode()
            .config.getOrNull(SemanticsActions.CustomActions).orEmpty()
            .singleOrNull { it.label == label }
        compose.waitUntil(5_000) { action() != null }
        val found = checkNotNull(action())
        compose.runOnUiThread { found.action() }
    }

    @Test
    fun aSubtaskIsIndentedBelowItsParent() {
        signIn(
            "tasks" to listOf(
                task(11, "Paint"),
                task(12, "Door", parent = 11),
                task(13, "Handle", parent = 12),
                task(14, "Primer", parent = 11, status = "draft")
            ),
            "comments" to listOf(comment(31, 11), comment(32, 11))
        )
        tap("tab-inbox")
        waitForRow("Handle")
        val root = left("task-check-Paint")
        assertEquals((root + 22.dp).value, left("task-check-Door").value, 0.5f)
        assertEquals((root + 44.dp).value, left("task-check-Handle").value, 0.5f)
        compose.onNodeWithTag("task-row-Paint")
            .assertContentDescriptionContains("0 of 2 subtasks done")
            .assertContentDescriptionContains("2 comments")
        compose.onNodeWithTag("task-row-Primer").assertTextContains("Draft")
    }

    @Test
    fun aRowShowsWhoWorksOnIt() {
        signIn(
            "bots" to listOf(bot(21, "Forge")),
            "members" to listOf(member(22, "Hugo Blanc")),
            "projects" to listOf(project(23, "Mobile")),
            "labels" to listOf(label(24, "security"), label(25, "android", scope = 23)),
            "tasks" to listOf(
                task(
                    11,
                    "Sign",
                    today,
                    project = 23,
                    status = "in_progress",
                    delegate = 21,
                    assignee = 22,
                    label = 24
                ),
                task(12, "Retry", today, status = "error", delegate = 21),
                task(13, "Ask", today, status = "in_progress", delegate = 21),
                task(14, "Port", today, label = 25, start = today.plusDays(1))
            ),
            "comments" to listOf(comment(31, 13, author = 21)),
            "runs" to listOf(run(41, task = 13, bot = 21, question = 31))
        )
        waitForRow("Sign")
        compose.onNodeWithTag("task-row-Sign")
            .assertTextContains("In progress")
            .assertTextContains("@security")
            .assertTextContains("Mobile")
            .assertContentDescriptionContains("Delegated to Forge")
            .assertContentDescriptionContains("Assigned to Hugo Blanc")
        compose.onNodeWithTag("task-row-Retry").assertTextContains("Error")
        // It replaces the status.
        compose.onNodeWithTag("task-row-Ask").assertTextContains("Waiting for you")
        compose.onNode(hasText("In progress") and hasTestTag("task-row-Ask")).assertDoesNotExist()
        compose.onNodeWithTag("task-row-Port")
            .assertContentDescriptionContains("android, out of scope")
            .assertTextContains("Starts tomorrow")
        compose.onNode(hasContentDescription("1 waiting for you"), useUnmergedTree = true)
            .assertIsDisplayed()
    }

    @Test
    fun aFilterShowsItsRowsAndTheCountsStay() {
        signIn(
            "bots" to listOf(bot(21, "Forge")),
            "tasks" to listOf(
                task(11, "Mine", today),
                task(12, "Sign", today, delegate = 21),
                task(13, "Ask", today, status = "in_progress", delegate = 21)
            ),
            "comments" to listOf(comment(31, 13, author = 21)),
            "runs" to listOf(run(41, task = 13, bot = 21, question = 31))
        )
        waitForRow("Mine")
        for ((filter, rows) in listOf(
            "mine" to setOf("Mine"),
            "bots" to setOf("Sign", "Ask"),
            "waiting" to setOf("Ask"),
            "all" to setOf("Mine", "Sign", "Ask")
        )) {
            compose.onNodeWithTag("filter-$filter").performScrollTo().performClick()
            for (title in listOf("Mine", "Sign", "Ask")) {
                if (title in rows) waitForRow(title) else waitForNoRow(title)
            }
            compose.onNodeWithTag("filter-$filter").assertIsSelected()
            for ((chip, count) in listOf("all" to 3, "mine" to 1, "bots" to 2, "waiting" to 1)) {
                compose.onNodeWithTag("filter-$chip").assertTextContains("$count")
            }
        }
        compose.onNodeWithTag("filter-mine").performScrollTo().performClick()
        waitForNoRow("Ask")
        tap("task-check-Mine")
        waitFor(hasTestTag("empty-filter"))
    }

    @Test
    fun aLongerCountMovesNothing() {
        signIn("tasks" to (11..19).map { task(it, "Task $it", today) })
        waitForRow("Task 11")
        val before = left("filter-mine")
        client.addTask(TaskPlace.Today, "Tenth", Status.TODO, "$today")
        waitFor(hasTestTag("filter-all") and hasText("10"))
        assertEquals(before, left("filter-mine"))
    }

    @Test
    fun aSwipeRightCompletesAndUndoBringsBack() {
        signIn(
            "bots" to listOf(bot(21, "Forge")),
            "tasks" to listOf(
                task(11, "Paint", today),
                task(12, "Plan", today, status = "draft"),
                task(13, "Sand", today, status = "in_progress", delegate = 21),
                task(14, "Sell", today, status = "error")
            )
        )
        waitForRow("Sell")
        // Under 30% of the width, nothing happens.
        swipe("Paint", 0.3f, 0.5f)
        assertEquals(0u, writes())
        for ((number, title, status) in listOf(
            Triple(11, "Paint", Status.TODO),
            Triple(12, "Plan", Status.DRAFT),
            Triple(13, "Sand", Status.IN_PROGRESS),
            Triple(14, "Sell", Status.ERROR)
        )) {
            swipe(title, 0.2f, 0.8f)
            waitForNoRow(title)
            assertEquals(Status.DONE, task(number).status)
            assertEquals(CloseKind.COMPLETED, task(number).closeReason?.kind)
            tap("undo")
            waitForRow(title)
            assertEquals(status, task(number).status)
            assertEquals(null, task(number).closeReason)
            // The row is back in its place, not where the finger left it.
            assertEquals(0f, left("task-row-$title").value, 0.5f)
        }
    }

    @Test
    fun aSwipeLeftSchedules() {
        signIn("tasks" to listOf(task(11, "Paint", today)))
        waitForRow("Paint")
        val monday = today.with(TemporalAdjusters.next(DayOfWeek.MONDAY))
        for ((choice, date) in listOf(
            "tomorrow" to today.plusDays(1),
            "next-week" to monday,
            "none" to null
        )) {
            swipe("Paint", 0.8f, 0.2f)
            tap("schedule-$choice")
            waitForNoRow("Paint")
            assertEquals(date?.toString(), task(11).dueDate)
            tap("undo")
            waitForRow("Paint")
            assertEquals("$today", task(11).dueDate)
        }
        swipe("Paint", 0.8f, 0.2f)
        tap("schedule-pick")
        tap("schedule-submit")
        waitFor(hasText("Moved 1 task to today"))
    }

    @Test
    fun overdueTasksMoveTogether() {
        signIn(
            "tasks" to listOf(
                task(11, "Renew", today.minusDays(1)),
                task(12, "Call", today.minusDays(3)),
                task(13, "Paint", today)
            )
        )
        waitForRow("Renew")
        compose.onNodeWithText("Overdue").assertIsDisplayed()
        compose.onNodeWithTag("task-row-Renew").assertTextContains("Yesterday")
        tap("reschedule")
        tap("schedule-tomorrow")
        waitFor(hasText("Moved 2 tasks to tomorrow"))
        waitForNoRow("Renew")
        compose.onNodeWithText("Overdue").assertDoesNotExist()
        compose.onNodeWithTag("task-row-Paint").assertIsDisplayed()
        tap("undo")
        waitForRow("Call")
        assertEquals("${today.minusDays(3)}", task(12).dueDate)
        // A task that goes away before the Undo does not stop it. This one is the first.
        tap("reschedule")
        tap("schedule-tomorrow")
        waitForNoRow("Renew")
        client.deleteTask(uuid(12))
        tap("undo")
        waitForRow("Renew")
        assertEquals("${today.minusDays(1)}", task(11).dueDate)
    }

    @Test
    fun theListStaysWhereItWas() {
        signIn("tasks" to (11..50).map { task(it, "Task $it", today) })
        waitForRow("Task 11")
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(20)
        waitForNoRow("Task 11")

        fun top() = (11..50).firstOrNull { number ->
            compose.onAllNodes(hasTestTag("task-row-Task $number")).fetchSemanticsNodes()
                .any { it.boundsInRoot.top > 0 }
        }
        val before = top()
        compose.onNodeWithTag("task-row-Task $before").performClick()
        waitForNoRow("Task $before")
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitForSomeRow()
        assertEquals(before, top())
        tap("tab-inbox")
        waitFor(hasTestTag("tab-inbox") and isSelected())
        tap("tab-today")
        waitForSomeRow()
        assertEquals(before, top())
        screen.emulateSavedInstanceStateRestore()
        waitForSomeRow()
        assertEquals(before, top())
    }

    private fun waitForSomeRow() {
        waitFor(
            SemanticsMatcher("is a row") { node ->
                node.config.getOrNull(SemanticsProperties.TestTag).orEmpty().startsWith("task-row-")
            }
        )
        compose.waitForIdle()
    }

    @Test
    fun aCancelledSwipeDoesNothing() {
        signIn("tasks" to listOf(task(11, "Paint", today)))
        waitForRow("Paint")
        compose.onNodeWithTag("task-row-Paint").performTouchInput {
            down(centerLeft)
            repeat(10) { moveBy(Offset(width * .06f, 0f)) }
            cancel()
        }
        compose.waitForIdle()
        assertEquals(Status.TODO, task(11).status)
        assertEquals(0f, left("task-row-Paint").value, 0.5f)
    }

    @Test
    fun aRotationDuringASaveAddsOneTask() {
        signIn()
        tap("add-task")
        waitFor(hasTestTag("add-task-title"))
        compose.onNodeWithTag("add-task-title").performTextInput("Paint")
        // It comes on the thread of the write, so the write does not end before the rotation.
        val isRotated = CountDownLatch(1)
        client.subscribe(object : Listener {
            override fun changed(change: Change) {
                isRotated.await(10, TimeUnit.SECONDS)
            }
        })
        tap("add-task-submit")
        screen.emulateSavedInstanceStateRestore()
        compose.onNodeWithTag("add-task-submit").assertIsNotEnabled()
        isRotated.countDown()
        waitForRow("Paint")
        compose.waitForIdle()
        compose.onNodeWithTag("add-task-title").assertDoesNotExist()
        assertEquals(1, client.search("Paint", 9u).size)
    }

    @Test
    fun theNewestMessageStays() {
        signIn()
        compose.runOnUiThread { account.edit("Before") {} }
        waitFor(hasText("Before"))
        compose.runOnUiThread {
            // The slow one is not the last.
            account.edit("First") { Thread.sleep(200) }
            account.edit("Second") {}
        }
        // A message that leaves is still on the screen for a moment.
        compose.waitUntil(15_000) {
            account.snackbars.currentSnackbarData?.visuals?.message == "Second"
        }
        Thread.sleep(500)
        assertEquals("Second", account.snackbars.currentSnackbarData?.visuals?.message)
    }

    @Test
    fun moreCommentsMoveNothing() {
        signIn(
            "labels" to listOf(label(24, "security")),
            "tasks" to listOf(task(11, "Paint", today, label = 24)),
            "comments" to (31..39).map { comment(it, 11) }
        )
        waitForRow("Paint")

        fun label() = compose.onNodeWithText("@security", useUnmergedTree = true)
            .getUnclippedBoundsInRoot().left
        val before = label()
        client.createComment(uuid(11), "Hello")
        waitFor(hasContentDescription("10 comments"))
        assertEquals(before, label())
    }

    @Test
    fun upcomingHasAHeaderForEachDay() {
        signIn(
            "tasks" to listOf(
                task(11, "Paint", today.plusDays(1)),
                task(12, "Door", today.plusDays(9), parent = 11),
                task(13, "Call", today.plusDays(5))
            )
        )
        tap("tab-upcoming")
        waitForRow("Call")
        compose.onNodeWithText("Tomorrow").assertIsDisplayed()
        compose.onNodeWithText(dayText(today.plusDays(5), today)).assertIsDisplayed()
        // A subtask is below its parent, with its own date.
        compose.onNodeWithTag("task-row-Door")
            .assertTextContains(dayText(today.plusDays(9), today))
    }

    @Test
    fun aNewTaskGoesWhereTheListIs() {
        signIn("projects" to listOf(project(23, "Mobile")))
        for ((tab, due) in listOf(
            "today" to today,
            "inbox" to null,
            "upcoming" to today.plusDays(1)
        )) {
            tap("tab-$tab")
            waitFor(hasTestTag("tab-$tab") and isSelected())
            tap("add-task")
            waitFor(hasTestTag("add-task-title"))
            compose.onNodeWithTag("add-task-title").performTextInput("For $tab")
            screen.emulateSavedInstanceStateRestore()
            tap("add-task-submit")
            waitForRow("For $tab")
            compose.onNodeWithTag("add-task-title").assertDoesNotExist()
            val added = client.search("For $tab", 1u).single().task.task
            assertEquals(due?.toString(), added.dueDate)
            assertEquals(Status.TODO, added.status)
        }
        tap("tab-browse")
        waitFor(hasText("Mobile"))
        compose.onNodeWithTag("add-task").assertDoesNotExist()
        compose.onNodeWithText("Mobile").performClick()
        waitFor(hasText("0 open"))
        tap("add-task")
        waitFor(hasTestTag("add-task-title"))
        compose.onNodeWithTag("add-task-title").performTextInput("For a project")
        tap("add-task-submit")
        waitFor(hasText("1 open"))
        waitForRow("For a project")
    }

    @Test
    fun aRefusedEditSaysWhy() {
        signIn("tasks" to listOf(task(11, "Paint", today)))
        waitForRow("Paint")
        compose.runOnUiThread {
            account.edit("Renamed") { editTask(uuid(11), listOf(TaskEdit.Title(""))) }
        }
        waitFor(hasTestTag("toast") and hasAnyDescendant(hasText("A task needs a title.")))
        compose.onNodeWithTag("undo").assertDoesNotExist()
        // Someone deletes the task while the sheet is open.
        swipe("Paint", 0.8f, 0.2f)
        waitFor(hasTestTag("schedule-tomorrow"))
        client.deleteTask(uuid(11))
        tap("schedule-tomorrow")
        waitFor(hasText("This is gone. Someone deleted it."))
    }

    @Test
    fun aRefusedAddSaysWhyInTheDialog() {
        signIn("projects" to listOf(project(23, "Mobile")))
        tap("tab-browse")
        waitFor(hasText("Mobile"))
        compose.onNodeWithText("Mobile").performClick()
        tap("add-task")
        waitFor(hasTestTag("add-task-title"))
        compose.onNodeWithTag("add-task-title").performTextInput("Paint")
        // Someone deletes the project while the dialog is open.
        server.rows = mapOf()
        runBlocking { client.sync() }
        tap("add-task-submit")
        waitFor(hasTestTag("add-task-error") and hasText("This is gone. Someone deleted it."))
        compose.onNodeWithTag("toast").assertDoesNotExist()
        screen.emulateSavedInstanceStateRestore()
        compose.onNodeWithTag("add-task-error").assertIsDisplayed()
        compose.onNodeWithTag("add-task-title").assertTextContains("Paint")
        compose.onNodeWithTag("add-task-title").performTextInput("er")
        compose.onNodeWithTag("add-task-error").assertDoesNotExist()
        // A new dialog starts without the old message.
        tap("add-task-submit")
        waitFor(hasTestTag("add-task-error"))
        compose.onNodeWithText("Cancel").performClick()
        tap("add-task")
        waitFor(hasTestTag("add-task-title"))
        compose.onNodeWithTag("add-task-error").assertDoesNotExist()
    }

    @Test
    fun theGesturesAreActionsToo() {
        signIn("tasks" to listOf(task(11, "Paint", today)))
        waitForRow("Paint")
        act("Paint", "Schedule")
        waitFor(hasTestTag("schedule-none"))
        tap("schedule-today")
        waitFor(hasText("Moved 1 task to today"))
        act("Paint", "Complete")
        waitForNoRow("Paint")
        assertEquals(Status.DONE, task(11).status)
    }

    /** The rows of a list, each with its depth. */
    private fun tree(
        place: TaskPlace = TaskPlace.Inbox,
        filter: TaskFilter = TaskFilter.ALL
    ): List<String> = client.taskList(place, filter, "$today").rows
        .map { "${it.depth} ${it.view.task.title}" }

    private fun waitForTree(vararg rows: String) {
        try {
            compose.waitUntil(5_000) { tree() == rows.toList() }
        } catch (_: ComposeTimeoutException) {
            assertEquals(rows.toList(), tree())
        }
        // The list on the screen must follow.
        compose.waitUntil(5_000) {
            val tops = rows.map { compose.onNodeWithTag("task-row-${it.drop(2)}") }
                .map { it.fetchSemanticsNode().positionInRoot.y }
            tops == tops.sorted()
        }
    }

    private fun openInbox(vararg rows: Pair<String, List<String>>) {
        signIn(*rows)
        tap("tab-inbox")
        waitFor(hasTestTag("tab-inbox") and isSelected())
        waitFor(hasScrollToIndexAction())
    }

    /** Presses a row until it lifts. The finger stays down. */
    private fun lift(title: String) {
        waitForRow(title)
        compose.onNodeWithTag("task-row-$title").performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(1_000)
        compose.waitForIdle()
    }

    private fun moveBy(x: Dp = 0.dp, y: Dp = 0.dp) {
        compose.onRoot().performTouchInput { moveBy(Offset(x.toPx(), y.toPx())) }
        compose.waitForIdle()
    }

    /** Moves the finger to just above the lower edge of a row, or to its upper edge. */
    private fun moveTo(title: String, isBelow: Boolean = true) {
        val row = compose.onNodeWithTag("task-row-$title").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput {
            moveTo(Offset(row.center.x, if (isBelow) row.bottom - 2 else row.top + 2))
        }
        compose.waitForIdle()
    }

    private val forest = "tasks" to listOf(
        task(11, "Paint"),
        task(12, "Door"),
        task(13, "Handle", parent = 12),
        task(14, "Call")
    )

    @Test
    fun aDragReordersATaskWithItsSubtasks() {
        openInbox(forest)
        lift("Door")
        // The subtask folds into its parent.
        waitForNoRow("Handle")
        moveTo("Call")
        release()
        waitForTree("0 Paint", "0 Call", "0 Door", "1 Handle")
        lift("Door")
        moveTo("Paint", isBelow = false)
        release()
        waitForTree("0 Door", "1 Handle", "0 Paint", "0 Call")
    }

    @Test
    fun aDragToTheSideNests() {
        openInbox(forest)
        lift("Call")
        moveBy(x = 22.dp)
        release()
        waitForTree("0 Paint", "0 Door", "1 Handle", "1 Call")
        lift("Call")
        // Further than it can go.
        moveBy(x = 110.dp)
        release()
        waitForTree("0 Paint", "0 Door", "1 Handle", "2 Call")
        lift("Call")
        moveBy(x = (-44).dp)
        release()
        waitForTree("0 Paint", "0 Door", "1 Handle", "0 Call")
    }

    @Test
    fun aDragReachesLevelsBelowTheLastIndent() {
        openInbox(
            "tasks" to (11..18).map { task(it, "L$it", parent = (it - 1).takeIf { it > 10 }) } +
                task(19, "Extra")
        )
        lift("Extra")
        moveBy(x = (22 * 8).dp)
        release()
        assertEquals("8 Extra", tree().last())
        lift("Extra")
        moveBy(x = (-22).dp)
        release()
        assertEquals("7 Extra", tree().last())
    }

    @Test
    fun aDropInPlaceWritesNothing() {
        openInbox(forest)
        for (title in listOf("Paint", "Door", "Handle", "Call")) {
            lift(title)
            release()
            lift(title)
            moveTo("Paint")
            moveTo(title)
            release()
        }
        // No task opened, and none moved.
        waitForTree("0 Paint", "0 Door", "1 Handle", "0 Call")
        assertEquals(0u, writes())
    }

    @Test
    fun aCancelledDragWritesNothing() {
        openInbox(forest)
        lift("Door")
        moveTo("Call")
        compose.onRoot().performTouchInput { cancel() }
        waitForRow("Handle")
        assertEquals(0u, writes())
    }

    @Test
    fun aLiftedRowDoesNotSwipe() {
        openInbox(forest)
        lift("Paint")
        repeat(10) { moveBy(x = 30.dp) }
        release()
        compose.waitForIdle()
        assertEquals(Status.TODO, task(11).status)
        assertEquals(0u, writes())
    }

    @Test
    fun todayHasNoDrag() {
        signIn("tasks" to listOf(task(11, "Paint", today), task(12, "Door", today)))
        lift("Paint")
        moveTo("Door")
        release()
        assertEquals(0u, writes())
        val actions = compose.onNodeWithTag("task-row-Door").fetchSemanticsNode()
            .config[SemanticsActions.CustomActions].map { it.label }
        assertEquals(listOf("Complete", "Schedule"), actions)
    }

    @Test
    fun aTaskThatGoesAwayEndsItsDrag() {
        openInbox(forest)
        lift("Door")
        moveTo("Call")
        server.rows = mapOf("tasks" to listOf(task(11, "Paint"), task(14, "Call")))
        runBlocking { client.sync() }
        waitForNoRow("Door")
        release()
        waitForTree("0 Paint", "0 Call")
        assertEquals(0u, writes())
    }

    @Test
    fun aDropCountsWithTheRowsOfASync() {
        openInbox(forest)
        lift("Paint")
        moveTo("Call")
        // The row above the gap goes away under the finger, and a new one comes.
        server.rows =
            mapOf("tasks" to listOf(task(11, "Paint"), task(12, "Door"), task(15, "New")))
        runBlocking { client.sync() }
        waitForRow("New")
        release()
        waitForTree("0 Door", "0 New", "0 Paint")
    }

    @Test
    fun aDropWithoutAMoveKeepsTheOrderOfASync() {
        val (name, tasks) = forest
        openInbox(name to tasks + task(15, "Extra"))
        lift("Door")
        // Another device moves the lifted task to the end, so the next one is under the finger.
        val moved = task(12, "Door", position = 20)
        server.rows = mapOf(name to tasks - tasks[1] + moved + task(15, "Extra"))
        runBlocking { client.sync() }
        compose.waitUntil(5_000) { top("Door") > top("Extra") }
        release()
        assertEquals(0u, writes())
        waitForTree("0 Paint", "0 Call", "0 Extra", "0 Door", "1 Handle")
    }

    @Test
    fun aMoveAndBackDropsInPlace() {
        openInbox(forest)
        lift("Call")
        moveBy(x = 22.dp)
        moveBy(x = (-22).dp)
        release()
        assertEquals(0u, writes())
        // The finger did move, so a new place still counts.
        lift("Call")
        moveBy(x = 22.dp)
        moveBy(x = (-22).dp)
        moveTo("Paint", isBelow = false)
        release()
        waitForTree("0 Call", "0 Paint", "0 Door", "1 Handle")
    }

    @Test
    fun aRefusedDropShowsTheOldOrder() {
        // The filter hides the task between the two.
        openInbox(
            "bots" to listOf(bot(21, "Forge")),
            "tasks" to listOf(
                task(11, "Paint"),
                task(12, "Hidden", parent = 11, delegate = 21),
                task(13, "Handle", parent = 12)
            )
        )
        tap("filter-mine")
        waitForNoRow("Hidden")
        lift("Paint")
        moveTo("Handle")
        moveBy(x = 22.dp)
        release()
        compose.waitUntil(5_000) { account.snackbars.currentSnackbarData != null }
        compose.waitForIdle()
        assertEquals(listOf("0 Paint", "0 Handle"), tree(filter = TaskFilter.MINE))
        assertTrue(top("Paint") < top("Handle"))
        assertEquals(0u, writes())
    }

    private fun top(title: String) =
        compose.onNodeWithTag("task-row-$title").getUnclippedBoundsInRoot().top

    @Test
    fun theListScrollsNearItsEdge() {
        openInbox("tasks" to (11..50).map { task(it, "Task $it") })
        lift("Task 12")
        val list = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput { moveTo(list.bottomCenter - Offset(0f, 20f)) }
        // The finger does not move.
        waitForRow("Task 50")
        compose.waitForIdle()
        release()
        compose.waitUntil(5_000) { tree().last() == "0 Task 12" }
        waitForRow("Task 12")
    }

    @Test
    fun aLiftNearTheEndMovesNoRow() {
        // The subtasks of Big go on below the screen. Those of Small are all on it at the end.
        openInbox(
            "tasks" to (11..40).map { task(it, "Task $it") } +
                task(41, "Big") + (42..71).map { task(it, "Task $it", parent = 41) } +
                task(72, "Small") + (73..77).map { task(it, "Task $it", parent = 72) }
        )
        for ((title, subtask, index) in listOf(
            Triple("Big", "Task 42", 30),
            Triple("Small", "Task 77", 68)
        )) {
            waitFor(hasScrollToIndexAction())
            compose.onNode(hasScrollToIndexAction()).performScrollToIndex(index)
            waitForRow(subtask)
            val before = top(title)
            lift(title)
            waitForNoRow(subtask)
            compose.waitForIdle()
            assertEquals(title, before.value, top(title).value, 0.5f)
            release()
            waitForRow(subtask)
            assertEquals(title, before.value, top(title).value, 0.5f)
            assertEquals(title, 0u, writes())
        }
    }

    @Test
    fun theSecondFingerCanGoOnWithTheDrag() {
        openInbox(forest)
        waitForRow("Call")
        compose.onNodeWithTag("task-row-Paint").performTouchInput {
            down(0, center)
            down(1, center + Offset(40f, 0f))
            up(0)
        }
        compose.mainClock.advanceTimeBy(1_000)
        val call = compose.onNodeWithTag("task-row-Call").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput { moveTo(1, Offset(call.center.x, call.bottom - 2)) }
        compose.waitForIdle()
        compose.onRoot().performTouchInput { up(1) }
        waitForTree("0 Door", "1 Handle", "0 Call", "0 Paint")
    }

    @Test
    fun aLongPressWhileADropIsSavedOpensNothing() {
        openInbox(forest)
        lift("Paint")
        moveTo("Call")
        // The drop waits for this edit.
        val isSaved = CountDownLatch(1)
        compose.runOnUiThread { account.edit { isSaved.await(10, TimeUnit.SECONDS) } }
        compose.onRoot().performTouchInput { up() }
        compose.onNodeWithTag("task-row-Call").performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(800)
        compose.onRoot().performTouchInput { up() }
        isSaved.countDown()
        waitForTree("0 Door", "1 Handle", "0 Call", "0 Paint")
    }

    @Test
    fun aCancelStopsTheScroll() {
        openInbox("tasks" to (11..90).map { task(it, "Task $it") })
        lift("Task 12")
        val list = compose.onNode(hasScrollToIndexAction()).fetchSemanticsNode().boundsInRoot
        compose.mainClock.autoAdvance = false
        compose.onRoot().performTouchInput { moveTo(list.bottomCenter - Offset(0f, 20f)) }
        val before = top("Task 16")
        compose.mainClock.advanceTimeBy(300)
        assertTrue(top("Task 16") < before)
        compose.onRoot().performTouchInput { cancel() }
        compose.mainClock.advanceTimeBy(100)
        val stopped = top("Task 16")
        compose.mainClock.advanceTimeBy(500)
        assertEquals(stopped, top("Task 16"))
        assertEquals(0u, writes())
        compose.mainClock.autoAdvance = true
    }

    @Test
    fun theDragIsInActionsToo() {
        openInbox(forest)
        waitForRow("Call")

        fun actions(title: String) = compose.onNodeWithTag("task-row-$title").fetchSemanticsNode()
            .config[SemanticsActions.CustomActions].map { it.label } - "Complete" - "Schedule"
        for ((title, labels) in listOf(
            "Paint" to listOf("Move down"),
            "Door" to listOf("Move up", "Move down", "Nest"),
            "Handle" to listOf("Unnest"),
            "Call" to listOf("Move up", "Nest")
        )) {
            compose.waitUntil(5_000) { actions(title) == labels }
        }
        act("Paint", "Move down")
        waitForTree("0 Door", "1 Handle", "0 Paint", "0 Call")
        act("Call", "Move up")
        waitForTree("0 Door", "1 Handle", "0 Call", "0 Paint")
        act("Call", "Nest")
        waitForTree("0 Door", "1 Handle", "1 Call", "0 Paint")
        // Past the sibling below it.
        act("Handle", "Unnest")
        waitForTree("0 Door", "1 Call", "0 Handle", "0 Paint")
    }

    @Test
    fun theUndoSurvivesARotation() {
        signIn("tasks" to listOf(task(11, "Paint", today)))
        waitForRow("Paint")
        tap("task-check-Paint")
        waitForNoRow("Paint")
        screen.emulateSavedInstanceStateRestore()
        tap("undo")
        waitForRow("Paint")
    }

    @Test
    fun theAddButtonShrinksOnAScroll() {
        signIn("tasks" to (11..50).map { task(it, "Task $it", today) })
        waitForRow("Task 11")

        fun width() = compose.onNodeWithTag("add-task").getUnclippedBoundsInRoot()
            .let { it.right - it.left }
        val wide = width()
        compose.onNodeWithTag("task-row-Task 14").performTouchInput { swipeUp() }
        compose.waitUntil(15_000) { width() < wide }
        compose.onNodeWithTag("add-task").assertContentDescriptionContains("Add task")
    }

    @Test
    fun aSearchFindsAClosedTask() {
        signIn("tasks" to listOf(task(11, "Paint", today)))
        waitForRow("Paint")
        tap("task-check-Paint")
        waitForNoRow("Paint")
        tap("tab-search")
        waitFor(hasTestTag("search-text"))
        compose.onNodeWithTag("search-text").performTextInput("pai")
        waitFor(hasTestTag("task-row-Paint") and hasText("Completed"))
        // A closed task has nothing to complete.
        compose.onNodeWithTag("task-check-Paint").assertDoesNotExist()
        assertTrue(client.taskList(TaskPlace.Today, TaskFilter.ALL, "$today").rows.isEmpty())
    }
}
