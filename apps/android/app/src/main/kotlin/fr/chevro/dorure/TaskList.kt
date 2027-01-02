package fr.chevro.dorure

import androidx.compose.animation.core.animate
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.getSelectedDate
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import fr.chevro.dorure.core.BoardColumn
import fr.chevro.dorure.core.Client
import fr.chevro.dorure.core.CoreException
import fr.chevro.dorure.core.FilterCounts
import fr.chevro.dorure.core.TaskFilter
import fr.chevro.dorure.core.TaskList
import fr.chevro.dorure.core.TaskPlace
import fr.chevro.dorure.core.TaskRow
import fr.chevro.dorure.core.Undo
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.domain.CloseKind
import fr.chevro.dorure.domain.CloseReason
import fr.chevro.dorure.domain.Status
import fr.chevro.dorure.domain.TodoTask
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.TemporalAdjusters
import kotlin.math.abs
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** One result of a read, so that a row never shows before the names that it needs. */
private class Listed(val list: TaskList, val look: Look, val board: List<BoardColumn>?)

/** The group of the tasks that are late in Today. */
private val overdue: LocalDate = LocalDate.MIN

/** The rows below each header, in order. A subtask stays with its root. Null is no header. */
private fun groups(
    rows: List<TaskRow>,
    place: TaskPlace,
    today: LocalDate
): Map<LocalDate?, List<TaskRow>> {
    var day: LocalDate? = null
    return rows.groupBy { row ->
        if (row.depth == 0u) {
            val due = row.view.task.dueDate?.let(LocalDate::parse)
            day = when (place) {
                TaskPlace.Today -> if (due != null && due < today) overdue else today
                TaskPlace.Upcoming -> due
                else -> null
            }
        }
        day
    }
}

/** A task that someone deleted must not keep the others from their old values. */
private fun Client.restore(old: List<Undo>) {
    val restored = old.map { (id, edit) -> find { editTask(id, listOf(edit)) } }
    if (restored.all { it.isGone }) throw CoreException.NotFound()
}

/** Says the reason, with an Undo. */
fun Account.close(task: TodoTask, status: Status, reason: CloseReason): Deferred<Boolean> =
    edit(closeText(reason), undo = { restore(it) }) { closeTask(task.id, status, reason) }

private fun Account.schedule(ids: List<String>, date: LocalDate?, today: LocalDate) {
    val tasks = if (ids.size == 1) "1 task" else "${ids.size} tasks"
    val message = if (date == null) {
        "Removed the date of $tasks"
    } else {
        "Moved $tasks to ${nearDay(date, today)?.lowercase() ?: dayText(date, today)}"
    }
    edit(message, undo = { restore(it) }) {
        scheduleTasks(ids, date?.toString(), ZoneId.systemDefault().id)
    }
}

@Composable
fun TaskListScreen(
    account: Account,
    open: Account.Open,
    place: TaskPlace,
    onTask: (String) -> Unit
) {
    val today = today()
    var filter by rememberSaveable { mutableStateOf(TaskFilter.ALL) }
    // The tasks that the schedule sheet is about.
    var scheduling by rememberSaveable { mutableStateOf<List<String>?>(null) }
    val projectId = (place as? TaskPlace.Project)?.v1
    val isBoard = projectId in account.boards
    // Each account has a workspace, so without one the first pull is not here yet.
    val listed by read(account, open, place, filter, today, isBoard) {
        if (workspaces().isEmpty()) {
            null
        } else {
            val board = projectId?.takeIf { isBoard }?.let { board(it, filter) }
            Listed(taskList(place, filter, "$today"), look(), board)
        }
    }
    val project by read(account, open, place) {
        projectId?.let { find { project(it) } }
    }
    if (project.isGone) return Empty("This project is gone.", "project-gone")
    val (title, tag, empty) = when (place) {
        TaskPlace.Inbox -> Triple("Inbox", "empty-inbox", "Your Inbox is empty.")

        TaskPlace.Today -> Triple("Today", "empty-today", "Nothing is due today.")

        TaskPlace.Upcoming ->
            Triple("Upcoming", "empty-upcoming", "Nothing is due in the next days.")

        is TaskPlace.Project ->
            Triple(project?.item?.name.orEmpty(), "empty-project", "This project has no open task.")
    }
    val counts = listed?.list?.counts
    val subtitle = when (place) {
        TaskPlace.Today -> today.format(DateTimeFormatter.ofPattern("EEEE d MMMM"))

        // The line is there before its count, so the rows do not move.
        is TaskPlace.Project -> counts?.let { "${it.all} open" }.orEmpty()

        else -> null
    }
    val haptic = LocalHapticFeedback.current
    val chips = rememberScrollState()
    val titleRow: @Composable () -> Unit = {
        Title(title, subtitle) {
            if (projectId != null) ViewSwitch(isBoard) { account.showBoard(projectId, it) }
        }
    }
    val filters: @Composable () -> Unit = { Filters(filter, counts, chips) { filter = it } }
    val shown = listed
    if (shown == null) {
        // Not in the list, because a list without its rows forgets how far it was scrolled.
        Column(Modifier.fillMaxSize()) {
            titleRow()
            filters()
            Centered { Spinner() }
        }
        return
    }
    if (projectId != null && shown.board != null) {
        return Board(account, open, projectId, shown.board, shown.look, today, onTask) {
            titleRow()
            filters()
        }
    }
    val list = rememberLazyListState()
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val drag = remember(list, density) { Drag(list, density) { listed?.list?.rows.orEmpty() } }
    // The others sort by date.
    val canDrag = place == TaskPlace.Inbox || place is TaskPlace.Project
    val gesture = if (canDrag) {
        Modifier.pointerInput(drag) {
            detectDrag(
                drag,
                onLift = { haptic.performHapticFeedback(HapticFeedbackType.LongPress) },
                onDrop = {
                    haptic.performHapticFeedback(HapticFeedbackType.GestureEnd)
                    // At once, because the end of the gesture drops what is still held.
                    scope.launch(start = CoroutineStart.UNDISPATCHED) { drag.drop(account) }
                }
            )
        }
    } else {
        Modifier
    }
    Box {
        // The last row can scroll above the add button.
        LazyColumn(
            gesture.fillMaxSize(),
            list,
            contentPadding = PaddingValues(bottom = 88.dp + drag.space)
        ) {
            item("title") { titleRow() }
            item("filters") { filters() }
            if (shown.list.rows.isEmpty()) {
                item("empty") {
                    Box(
                        Modifier
                            .fillParentMaxWidth()
                            .fillParentMaxHeight(.6f)
                            .padding(Spacing.screen),
                        contentAlignment = Alignment.Center
                    ) {
                        if (shown.list.counts.all == 0u) {
                            Hint(empty, tag)
                        } else {
                            Hint("No task fits this filter.", "empty-filter")
                        }
                    }
                }
            }
            for ((day, rows) in groups(drag.shown, place, today)) {
                if (day == overdue) {
                    item("overdue") {
                        GroupTitle("Overdue", isLate = true) {
                            // A subtask can have a later date than its parent.
                            scheduling = rows.map { it.view.task }
                                .filter { task ->
                                    task.dueDate?.let(LocalDate::parse)?.let { it < today } == true
                                }
                                .map { it.id }
                        }
                    }
                } else if (day != null) {
                    item("day-$day") { GroupTitle(dayText(day, today)) }
                }
                items(rows, { it.id }) { row ->
                    fun complete(): Deferred<Boolean> {
                        haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                        val reason = CloseReason(CloseKind.COMPLETED, null, null, null)
                        return account.close(row.view.task, Status.DONE, reason)
                    }
                    val id = row.id
                    val schedule = { scheduling = listOf(id) }
                    val isLifted = id == drag.row?.id
                    val isParent by remember(drag, id) { derivedStateOf { drag.parent == id } }
                    val rows = shown.list.rows
                    // The core can need longer than a frame for them.
                    val steps = produceState(emptyList(), rows, row) {
                        if (canDrag) value = withContext(Dispatchers.Default) { rows.steps(row) }
                    }
                    // A lifted row that lands does not fly there from its old place.
                    val item = if (isLifted) {
                        Modifier.animateItem(placementSpec = null).alpha(.4f)
                    } else {
                        Modifier.animateItem()
                    }
                    Column(item) {
                        Swipe({ complete() }, schedule, isParent) {
                            Box(
                                Modifier
                                    .clickable { onTask(id) }
                                    .testTag("task-row-${row.view.task.title}")
                                    .semantics {
                                        customActions = listOf(
                                            CustomAccessibilityAction("Complete") {
                                                complete()
                                                true
                                            },
                                            CustomAccessibilityAction("Schedule") {
                                                schedule()
                                                true
                                            }
                                        ) + steps.value.map { step ->
                                            CustomAccessibilityAction(step.label) {
                                                account.edit {
                                                    rows.move(id, step.after, step.depth)
                                                        ?.let { editTask(id, listOf(it)) }
                                                }
                                                true
                                            }
                                        }
                                    }
                            ) { TaskRowContent(row, shown.look, today, day) { complete() } }
                        }
                        HorizontalDivider()
                    }
                }
            }
        }
        DragOverlay(drag, shown.look, today)
    }
    scheduling?.let { ids ->
        ScheduleSheet(today, onDismiss = { scheduling = null }) { account.schedule(ids, it, today) }
    }
}

@Composable
private fun Filters(
    selected: TaskFilter,
    counts: FilterCounts?,
    scroll: ScrollState,
    onSelect: (TaskFilter) -> Unit
) {
    Row(
        Modifier
            .horizontalScroll(scroll)
            .padding(horizontal = Spacing.xl),
        horizontalArrangement = Arrangement.spacedBy(Spacing.md)
    ) {
        for (filter in TaskFilter.entries) {
            val (label, count) = when (filter) {
                TaskFilter.ALL -> "All" to counts?.all
                TaskFilter.MINE -> "Mine" to counts?.mine
                TaskFilter.BOTS -> "Bots" to counts?.bots
                TaskFilter.WAITING -> "Waiting for you" to counts?.waiting
            }
            FilterChip(
                selected = filter == selected,
                onClick = { onSelect(filter) },
                label = {
                    Row(horizontalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                        Text(label, style = DorureTextStyles.subhead)
                        Count(count?.toString().orEmpty())
                    }
                },
                modifier = Modifier.testTag("filter-${filter.name.lowercase()}"),
                leadingIcon = if (filter == selected) {
                    { DorureIcon(PhosphorIcon.CheckBold, null, size = 16.sp) }
                } else {
                    null
                },
                border = FilterChipDefaults.filterChipBorder(
                    enabled = true,
                    selected = filter == selected,
                    borderColor = DorureTheme.colors.line
                )
            )
        }
    }
}

/** Two digits fit, so the next chip stays in its place. */
@Composable
fun Count(text: String, color: Color = Color.Unspecified) {
    Text(
        text,
        Modifier.widthIn(min = with(LocalDensity.current) { 17.sp.toDp() }),
        color = color,
        textAlign = TextAlign.End,
        style = DorureTextStyles.subhead.tabular
    )
}

@Composable
private fun ViewSwitch(isBoard: Boolean, onSelect: (Boolean) -> Unit) {
    val colors = DorureTheme.colors
    SingleChoiceSegmentedButtonRow {
        for ((index, choice) in listOf(false, true).withIndex()) {
            SegmentedButton(
                choice == isBoard,
                { onSelect(choice) },
                SegmentedButtonDefaults.itemShape(index, 2),
                Modifier.testTag(if (choice) "view-board" else "view-list"),
                colors = SegmentedButtonDefaults.colors(
                    activeContainerColor = colors.accentSoft,
                    activeContentColor = colors.accent,
                    activeBorderColor = colors.lineStrong,
                    inactiveContainerColor = colors.background,
                    inactiveContentColor = colors.textSecondary,
                    inactiveBorderColor = colors.lineStrong
                ),
                icon = {}
            ) {
                DorureIcon(
                    if (choice) PhosphorIcon.Kanban else PhosphorIcon.List,
                    if (choice) "Board" else "List"
                )
            }
        }
    }
}

@Composable
private fun GroupTitle(text: String, isLate: Boolean = false, onReschedule: (() -> Unit)? = null) {
    val colors = DorureTheme.colors
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .padding(start = Spacing.screen, end = Spacing.sm),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text,
            Modifier.semantics { heading() },
            color = if (isLate) colors.error else colors.textSecondary,
            style = DorureTextStyles.subhead
        )
        if (onReschedule != null) {
            TextButton(onReschedule, Modifier.testTag("reschedule")) {
                Text("Reschedule", style = DorureTextStyles.subhead)
            }
        }
    }
}

/**
 * A swipe to the right completes, and one to the left schedules. Both arm at 30% of the width. It
 * is not the swipe of Material, because that one also takes a fast swipe under the threshold.
 */
@Composable
private fun Swipe(
    onComplete: () -> Deferred<Boolean>,
    onSchedule: () -> Unit,
    isHighlighted: Boolean,
    content: @Composable () -> Unit
) {
    val colors = DorureTheme.colors
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val complete by rememberUpdatedState(onComplete)
    val schedule by rememberUpdatedState(onSchedule)
    var offset by remember { mutableFloatStateOf(0f) }
    var settling by remember { mutableStateOf<Job?>(null) }
    var width by remember { mutableIntStateOf(0) }

    fun isArmed() = width > 0 && abs(offset) >= width * .3f

    /** The row goes back to its place. After a completion it slides out, unless the core refuses. */
    fun settle(isDone: Deferred<Boolean>? = null) {
        settling = scope.launch {
            if (isDone != null) {
                animate(offset, width.toFloat()) { value, _ -> offset = value }
                if (isDone.await()) return@launch
            }
            animate(offset, 0f) { value, _ -> offset = value }
        }
    }
    Box(
        Modifier
            .onSizeChanged { width = it.width }
            // Not `draggable`, because that one does not tell a cancelled drag from a finished one.
            .pointerInput(Unit) {
                detectHorizontalDragGestures(
                    onDragStart = { settling?.cancel() },
                    onDragEnd = {
                        when {
                            !isArmed() -> settle()

                            // The write comes first, because a scroll can take the row away.
                            offset > 0 -> settle(complete())

                            else -> {
                                schedule()
                                settle()
                            }
                        }
                    },
                    onDragCancel = { settle() }
                ) { _, delta ->
                    val wasArmed = isArmed()
                    offset += delta
                    if (isArmed() && !wasArmed) {
                        haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
                    }
                }
            }
    ) {
        // Only a change of these composes again, not each step of the finger.
        val side by remember { derivedStateOf { offset.compareTo(0f) } }
        val armed by remember { derivedStateOf { isArmed() } }
        if (side != 0) {
            val (background, foreground) = when {
                !armed -> colors.tile to colors.textSecondary
                side > 0 -> colors.ok to colors.background
                else -> colors.accent to colors.onAccent
            }
            Row(
                Modifier
                    .matchParentSize()
                    .background(background)
                    .padding(horizontal = 22.dp),
                horizontalArrangement = Arrangement.spacedBy(
                    Spacing.md,
                    if (side > 0) Alignment.Start else Alignment.End
                ),
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (side > 0) DorureIcon(PhosphorIcon.CheckBold, null, tint = foreground)
                Text(
                    if (side > 0) "Complete" else "Schedule",
                    color = foreground,
                    style = DorureTextStyles.subhead
                )
                if (side < 0) DorureIcon(PhosphorIcon.CalendarBlank, null, tint = foreground)
            }
        }
        Box(
            Modifier
                .graphicsLayer { translationX = offset }
                .background(if (isHighlighted) colors.accentSoft else colors.background)
        ) { content() }
    }
}

/** [onPick] gets null for no date. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ScheduleSheet(today: LocalDate, onDismiss: () -> Unit, onPick: (LocalDate?) -> Unit) {
    var isPicking by rememberSaveable { mutableStateOf(false) }
    val pick = { date: LocalDate? ->
        onDismiss()
        onPick(date)
    }
    // Each is a window of its own, so the flag of the app does not reach it.
    val window = Modifier.semantics { testTagsAsResourceId = true }
    if (isPicking) {
        val state = rememberDatePickerState(initialSelectedDate = today)
        DatePickerDialog(
            onDismiss,
            confirmButton = {
                TextButton(
                    { state.getSelectedDate()?.let(pick) },
                    Modifier.testTag("schedule-submit"),
                    enabled = state.selectedDateMillis != null
                ) { Text("Schedule") }
            },
            modifier = window,
            dismissButton = { TextButton(onDismiss) { Text("Cancel") } }
        ) { DatePicker(state, Modifier.verticalScroll(rememberScrollState())) }
        return
    }
    ModalBottomSheet(
        onDismiss,
        window,
        rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ) {
        val tomorrow = today.plusDays(1)
        val monday = today.with(TemporalAdjusters.next(DayOfWeek.MONDAY))
        Column(
            Modifier
                .verticalScroll(rememberScrollState())
                .padding(bottom = Spacing.md)
        ) {
            Choice("Today", "today", PhosphorIcon.CalendarCheck, today) { pick(today) }
            Choice("Tomorrow", "tomorrow", PhosphorIcon.SunHorizon, tomorrow) { pick(tomorrow) }
            Choice("Next week", "next-week", PhosphorIcon.CalendarDots, monday) { pick(monday) }
            Choice("Pick a date", "pick", PhosphorIcon.CalendarBlank) { isPicking = true }
            Choice("No date", "none", PhosphorIcon.Prohibit) { pick(null) }
        }
    }
}

@Composable
private fun Choice(
    text: String,
    id: String,
    icon: PhosphorIcon,
    date: LocalDate? = null,
    onClick: () -> Unit
) {
    val colors = DorureTheme.colors
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .heightIn(min = 52.dp)
            .padding(horizontal = Spacing.xxl)
            .testTag("schedule-$id"),
        horizontalArrangement = Arrangement.spacedBy(Spacing.xl),
        verticalAlignment = Alignment.CenterVertically
    ) {
        DorureIcon(icon, null, tint = colors.textSecondary)
        Text(text, Modifier.weight(1f), color = colors.text, style = DorureTextStyles.body)
        if (date != null) {
            Text(
                date.format(DateTimeFormatter.ofPattern("EEE d MMM")),
                color = colors.textSecondary,
                style = DorureTextStyles.callout.tabular
            )
        }
    }
}

/** Quick add replaces the dialog later. */
@Composable
fun AddButton(account: Account, place: TaskPlace, isExpanded: Boolean) {
    var isAdding by rememberSaveable { mutableStateOf(false) }
    ExtendedFloatingActionButton(
        text = { Text("Add task", style = DorureTextStyles.bodyStrong) },
        // Material hides the text from TalkBack.
        icon = { DorureIcon(PhosphorIcon.Plus, "Add task", size = 24.sp) },
        onClick = {
            account.addError = null
            isAdding = true
        },
        modifier = Modifier.testTag("add-task"),
        expanded = isExpanded,
        containerColor = DorureTheme.colors.accent,
        contentColor = DorureTheme.colors.onAccent
    )
    if (isAdding) AddDialog(account, place, Status.TODO) { isAdding = false }
}

@Composable
fun AddDialog(account: Account, place: TaskPlace, status: Status, onDismiss: () -> Unit) {
    var title by rememberSaveable { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    val saving = account.adding
    val canSave = title.isNotBlank() && saving == null

    fun close() {
        account.adding = null
        onDismiss()
    }

    fun save() {
        account.add { addTask(place, title.trim(), status, "${LocalDate.now()}") }
    }
    LaunchedEffect(saving) {
        // A refused title stays, so that the person can change it.
        if (saving?.await() == true) close() else account.adding = null
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        ::close,
        modifier = Modifier.semantics { testTagsAsResourceId = true },
        title = {
            Text(
                when (place) {
                    TaskPlace.Inbox -> "Add to the Inbox"
                    TaskPlace.Today -> "Add for today"
                    TaskPlace.Upcoming -> "Add for tomorrow"
                    is TaskPlace.Project -> "Add to this project"
                }
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(Spacing.xs)) {
                OutlinedTextField(
                    title,
                    {
                        account.addError = null
                        title = it
                    },
                    Modifier
                        .fillMaxWidth()
                        .focusRequester(focus)
                        .testTag("add-task-title"),
                    placeholder = { Text("What needs to be done?") },
                    isError = account.addError != null,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.Sentences,
                        imeAction = ImeAction.Done
                    ),
                    keyboardActions = KeyboardActions { if (canSave) save() },
                    maxLines = 4
                )
                // Not in the field, because that one merges what is in it and hides the id.
                account.addError?.let {
                    Text(
                        it,
                        Modifier
                            .testTag("add-task-error")
                            .semantics { liveRegion = LiveRegionMode.Polite },
                        color = DorureTheme.colors.error,
                        style = DorureTextStyles.caption
                    )
                }
            }
        },
        confirmButton = {
            TextButton({ save() }, Modifier.testTag("add-task-submit"), canSave) { Text("Add") }
        },
        dismissButton = { TextButton(::close) { Text("Cancel") } }
    )
}
