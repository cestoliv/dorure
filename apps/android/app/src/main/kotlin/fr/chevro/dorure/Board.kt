package fr.chevro.dorure

import android.util.Log
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SecondaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import fr.chevro.dorure.core.BoardColumn
import fr.chevro.dorure.core.CoreException
import fr.chevro.dorure.core.TaskEdit
import fr.chevro.dorure.core.TaskPlace
import fr.chevro.dorure.core.TaskRow
import fr.chevro.dorure.core.canBecome
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Radius
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.domain.CloseKind
import fr.chevro.dorure.domain.CloseReason
import fr.chevro.dorure.domain.Status
import java.time.LocalDate
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

private val TaskRow.status get() = view.task.status

private val Status.id get() = name.lowercase()

private val Status.label
    get() = when (this) {
        Status.DRAFT -> "Draft"
        Status.TODO -> "Todo"
        Status.IN_PROGRESS -> "In progress"
        Status.ERROR -> "Error"
        Status.DONE -> "Done"
        Status.CANCELLED -> "Cancelled"
    }

private val Status.isClosed get() = this == Status.DONE || this == Status.CANCELLED

/** Only a bot or a failed delivery sets Error. */
private fun Status.canMoveTo(next: Status) =
    next != this && next != Status.ERROR && canBecome(this, next)

/** The card that the finger holds above the pager. Its own page can leave the screen. */
@Stable
private class CardDrag(
    private val pager: PagerState,
    private val lists: List<LazyListState>,
    private val tabScroll: ScrollState,
    private val density: Density,
    private val columns: () -> List<BoardColumn>
) : Lift {
    var box: LayoutCoordinates? = null
    var pages: LayoutCoordinates? = null
    val tabs = mutableMapOf<Status, LayoutCoordinates>()

    /** The end of the last drag. A mouse keeps its id after it, so the time counts too. */
    var up: PointerInputChange? = null

    fun isUp(change: PointerInputChange) =
        change.id == up?.id && change.uptimeMillis == up?.uptimeMillis

    private var id by mutableStateOf<String?>(null)

    /** The status at the lift. A sync can change it while the finger holds the card. */
    private var from: Status? = null
    private var grip = Offset.Zero
    private var corner = Offset.Zero
    private var top = 0f
    private var finger by mutableStateOf(Offset.Zero)

    private var hasMoved by mutableStateOf(false)

    /** False while the card waits for the write of its drop. */
    private var isHeld by mutableStateOf(false)

    /** The lifted card. Null also when someone deleted its task. */
    val row by derivedStateOf { columns().flatMap { it.rows }.find { it.id == id } }

    override val isSaving get() = id != null && !isHeld

    val width get() = pager.layoutInfo.pageSize

    /** The upper left corner of the lifted card. It stays below the tabs, so that it hides none. */
    val offset get() = (corner + finger - grip).let { it.copy(y = maxOf(it.y, top)) }

    private fun bounds(of: LayoutCoordinates?) =
        of?.takeIf { it.isAttached }?.let { box?.localBoundingBoxOf(it) }

    /** The status that a drop gives: the one of the tab at the finger, or else of the page. */
    val target by derivedStateOf {
        // The tabs move under a finger that stands still.
        tabScroll.value
        val finger = finger
        val page = pager.targetPage
        when {
            !isHeld || !hasMoved || row == null -> null

            else ->
                tabs.entries.find { bounds(it.value)?.contains(finger) == true }?.key
                    ?: columns()[page].status.takeIf { finger.y >= top }
        }
    }

    /**
     * -1 at the left edge of the pages, 1 at the right one, else 0. Not over the tabs, because a turn
     * moves them, and the finger would be on another one.
     */
    val edge by derivedStateOf {
        val zone = with(density) { 32.dp.toPx() }
        val width = box?.size?.width ?: 0
        when {
            !isHeld || !hasMoved || row == null || finger.y < top -> 0

            // A card that was lifted in the zone waits for a move to the edge.
            finger.x > maxOf(width - zone, grip.x + zone / 4) -> 1

            finger.x < minOf(zone, grip.x - zone / 4) -> -1

            else -> 0
        }
    }

    override fun lift(position: Offset): Boolean {
        val bounds = bounds(pages) ?: return false
        if (id != null || position !in bounds) return false
        val info = pager.layoutInfo
        val page = info.visiblePagesInfo.find {
            val left = bounds.left + it.offset - info.viewportStartOffset
            position.x >= left && position.x < left + info.pageSize
        } ?: return false
        val list = lists[page.index].layoutInfo
        val card = list.visibleItemsInfo.find {
            val top = bounds.top + it.offset - list.viewportStartOffset
            position.y >= top && position.y < top + it.size
        } ?: return false
        val row = columns()[page.index].rows.find { it.id == card.key } ?: return false
        corner = Offset(
            bounds.left + page.offset - info.viewportStartOffset,
            bounds.top + card.offset - list.viewportStartOffset
        )
        top = bounds.top
        grip = position
        finger = position
        id = row.id
        from = row.status
        hasMoved = false
        isHeld = true
        return true
    }

    override fun move(position: Offset, hasMoved: Boolean) {
        finger = position
        this.hasMoved = hasMoved
    }

    override fun cancel() {
        if (isHeld) id = null
        isHeld = false
    }

    /** Keeps the card lifted until its column has it, so that the old place does not flash. */
    suspend fun drop(onMove: (TaskRow, Status) -> Deferred<Boolean>?) {
        val (row, status) = row to target
        isHeld = false
        try {
            // In its own place, the card keeps what a sync set.
            if (row == null || status == null || status == from) return
            val isSaved = onMove(row, status) ?: return
            withTimeoutOrNull(2_000) {
                if (!isSaved.await()) return@withTimeoutOrNull
                snapshotFlow { this@CardDrag.row?.status }.first { it == null || it == status }
            }
        } finally {
            id = null
        }
    }
}

/** One page for each status of a project. [header] scrolls away first. */
@Composable
fun Board(
    account: Account,
    open: Account.Open,
    projectId: String,
    columns: List<BoardColumn>,
    look: Look,
    today: LocalDate,
    onTask: (String) -> Unit,
    header: @Composable () -> Unit
) {
    val haptic = LocalHapticFeedback.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val latest by rememberUpdatedState(columns)
    val pager =
        rememberPagerState(columns.indexOfFirst { it.status == Status.TODO }) { latest.size }
    val lists = columns.map { rememberLazyListState() }
    val tabScroll = rememberScrollState()
    val drag = remember(density) { CardDrag(pager, lists, tabScroll, density) { latest } }
    // What the two dialogs are about.
    var adding by rememberSaveable { mutableStateOf<Status?>(null) }
    var closing by rememberSaveable { mutableStateOf<Pair<String, Status>?>(null) }

    /** Null when it writes nothing, or not yet. */
    fun move(row: TaskRow, status: Status): Deferred<Boolean>? {
        when {
            status == row.status -> Unit

            !row.status.canMoveTo(status) -> haptic.performHapticFeedback(HapticFeedbackType.Reject)

            else -> {
                haptic.performHapticFeedback(HapticFeedbackType.GestureEnd)
                if (!status.isClosed) {
                    return account.edit { editTask(row.id, listOf(TaskEdit.Status(status, null))) }
                }
                closing = row.id to status
            }
        }
        return null
    }
    LaunchedEffect(drag, drag.edge) {
        while (drag.edge != 0) {
            delay(400)
            val next = pager.targetPage + drag.edge
            if (next !in latest.indices) break
            haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
            // The page also turns to its end when the finger leaves the edge.
            scope.launch { pager.animateScrollToPage(next) }.join()
        }
    }
    val outer = rememberLazyListState()
    val headerFirst = remember(outer) {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource) =
                if (available.y < 0) {
                    Offset(0f, -outer.dispatchRawDelta(-available.y))
                } else {
                    Offset.Zero
                }
        }
    }
    Box(
        Modifier
            .fillMaxSize()
            .onGloballyPositioned { drag.box = it }
            .pointerInput(drag) {
                detectDrag(
                    drag,
                    onLift = {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        // The next page looks out at the edge, and its cards can be lifted too.
                        val page = latest.indexOfFirst { it.status == drag.row?.status }
                        if (page >= 0) scope.launch { pager.animateScrollToPage(page) }
                    },
                    // At once, because the end of the gesture drops what is still held.
                    onDrop = {
                        scope.launch(start = CoroutineStart.UNDISPATCHED) { drag.drop(::move) }
                    },
                    // The pager misses an up that is consumed above it, and then turns the next
                    // swipe the wrong way. The page below it consumes this one.
                    onUp = { drag.up = it }
                )
            }
    ) {
        LazyColumn(Modifier.fillMaxSize(), outer) {
            item("header") { Column { header() } }
            item("pages") {
                Column(Modifier.fillParentMaxSize()) {
                    StatusTabs(columns, pager.targetPage, tabScroll, drag) {
                        scope.launch { pager.animateScrollToPage(it) }
                    }
                    HorizontalPager(
                        pager,
                        Modifier
                            .weight(1f)
                            .onGloballyPositioned { drag.pages = it }
                            .nestedScroll(headerFirst),
                        // 40 dp of the next page look out, and nothing of the last one.
                        contentPadding =
                            PaddingValues(start = Spacing.xl, end = 40.dp + Spacing.xl),
                        pageSpacing = Spacing.xl,
                        key = { latest[it].status }
                    ) { page ->
                        val status = columns[page].status
                        // The last card can scroll above the add button.
                        LazyColumn(
                            Modifier
                                .fillMaxSize()
                                .pointerInput(drag) {
                                    awaitPointerEventScope {
                                        while (true) {
                                            awaitPointerEvent(PointerEventPass.Initial).changes
                                                .find(drag::isUp)
                                                ?.consume()
                                        }
                                    }
                                },
                            lists[page],
                            contentPadding = PaddingValues(top = Spacing.xs, bottom = 88.dp),
                            verticalArrangement = Arrangement.spacedBy(Spacing.md)
                        ) {
                            items(columns[page].rows, { it.id }) { row ->
                                val isLifted = row.id == drag.row?.id
                                TaskCard(
                                    row,
                                    look,
                                    today,
                                    projectId,
                                    Modifier
                                        .animateItem()
                                        .alpha(if (isLifted) .4f else 1f)
                                        .border(
                                            1.dp,
                                            DorureTheme.colors.lineStrong,
                                            RoundedCornerShape(Radius.lg)
                                        )
                                        .clip(RoundedCornerShape(Radius.lg))
                                        .clickable { onTask(row.id) }
                                        .testTag("board-card-${row.view.task.title}")
                                        .semantics {
                                            customActions = latest.moves(row) { move(row, it) }
                                        }
                                )
                            }
                            if (status.canAdd) {
                                item("add") {
                                    AddCard(status) {
                                        account.addError = null
                                        adding = status
                                    }
                                }
                            } else if (columns[page].rows.isEmpty()) {
                                item("empty") {
                                    Box(
                                        Modifier
                                            .fillMaxWidth()
                                            .padding(vertical = Spacing.xxl),
                                        contentAlignment = Alignment.Center
                                    ) { Hint("No task here.", "empty-${status.id}") }
                                }
                            }
                        }
                    }
                }
            }
        }
        LiftedCard(drag, look, today, projectId)
    }
    adding?.let { AddDialog(account, TaskPlace.Project(projectId), it) { adding = null } }
    closing?.let { (id, status) ->
        CloseSheet(account, open, id, status, onDismiss = { closing = null })
    }
}

private fun List<BoardColumn>.moves(row: TaskRow, onMove: (Status) -> Unit) =
    map { it.status }.filter { row.status.canMoveTo(it) }.map {
        CustomAccessibilityAction("Move to ${it.label}") {
            onMove(it)
            true
        }
    }

/** A task gets the other statuses only by a move. */
private val Status.canAdd
    get() = this == Status.DRAFT || this == Status.TODO || this == Status.IN_PROGRESS

@Composable
private fun LiftedCard(drag: CardDrag, look: Look, today: LocalDate, projectId: String) {
    val row = drag.row ?: return
    val shape = RoundedCornerShape(Radius.lg)
    TaskCard(
        row,
        look,
        today,
        projectId,
        Modifier
            .width(with(LocalDensity.current) { drag.width.toDp() })
            .graphicsLayer {
                translationX = drag.offset.x
                translationY = drag.offset.y
                rotationZ = -2f
                shadowElevation = 8.dp.toPx()
                this.shape = shape
            }
            .background(DorureTheme.colors.surface, shape)
            .border(1.5.dp, DorureTheme.colors.accent, shape)
            // The card in the page speaks for it.
            .clearAndSetSemantics {}
    )
}

@Composable
private fun TaskCard(
    row: TaskRow,
    look: Look,
    today: LocalDate,
    projectId: String,
    modifier: Modifier
) {
    val task = row.view.task
    val colors = DorureTheme.colors
    Column(
        modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .padding(Spacing.lg),
        verticalArrangement = Arrangement.spacedBy(Spacing.sm)
    ) {
        Text(
            task.title,
            color = if (row.status == Status.DONE) colors.textSecondary else colors.text,
            textDecoration = TextDecoration.LineThrough.takeIf { row.status == Status.DONE },
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            style = DorureTextStyles.body
        )
        Facts(row, look, today)
        // The name of the board itself is in its title.
        val project = look.projects[task.projectId]?.takeIf { it.id != projectId }
        val hasAvatar = task.assigneeId !in look.me || task.delegateId != null
        if (project != null || hasAvatar) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { project?.let { ProjectName(it) } }
                Avatars(task, look)
            }
        }
    }
}

@Composable
private fun AddCard(status: Status, onClick: () -> Unit) {
    val colors = DorureTheme.colors
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Radius.lg))
            .drawBehind {
                val dash = 3.dp.toPx()
                drawRoundRect(
                    colors.lineStrong,
                    cornerRadius = CornerRadius(Radius.lg.toPx()),
                    style = Stroke(
                        1.dp.toPx(),
                        pathEffect = PathEffect.dashPathEffect(floatArrayOf(dash, dash))
                    )
                )
            }
            .clickable(onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = Spacing.lg)
            .testTag("add-to-${status.id}"),
        horizontalArrangement = Arrangement.spacedBy(Spacing.md),
        verticalAlignment = Alignment.CenterVertically
    ) {
        DorureIcon(PhosphorIcon.Plus, null, size = 16.sp, tint = colors.textSecondary)
        Text(
            "Add to ${status.label}",
            color = colors.textSecondary,
            style = DorureTextStyles.subhead
        )
    }
}

/** The current one scrolls into view. While a card is lifted, the one that would take it is lit. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun StatusTabs(
    columns: List<BoardColumn>,
    current: Int,
    scroll: ScrollState,
    drag: CardDrag,
    onSelect: (Int) -> Unit
) {
    val colors = DorureTheme.colors
    val lifted = drag.row?.status
    val lit = drag.target ?: columns[current].status
    SecondaryScrollableTabRow(
        current,
        scrollState = scroll,
        containerColor = colors.background,
        edgePadding = Spacing.xl - Spacing.xs,
        indicator = {},
        divider = {},
        minTabWidth = 0.dp
    ) {
        columns.forEachIndexed { index, column ->
            val status = column.status
            val canDrop = lifted == null || lifted == status || lifted.canMoveTo(status)
            val isLit = status == lit && canDrop
            val color = when {
                isLit -> colors.accent
                status == Status.ERROR -> colors.error
                else -> colors.textSecondary
            }
            val (icon, tint) = when (status) {
                Status.DRAFT -> PhosphorIcon.CircleDashed to color
                Status.TODO -> PhosphorIcon.Circle to color
                Status.IN_PROGRESS -> PhosphorIcon.CircleNotchBold to colors.statusInProgress
                Status.ERROR -> PhosphorIcon.WarningCircle to color
                Status.DONE -> PhosphorIcon.CheckCircle to colors.statusDone
                Status.CANCELLED -> PhosphorIcon.Prohibit to color
            }
            Tab(
                index == current,
                { onSelect(index) },
                Modifier
                    .onGloballyPositioned { drag.tabs[status] = it }
                    .testTag("board-tab-${status.id}")
            ) {
                Row(
                    Modifier
                        .padding(horizontal = Spacing.xs, vertical = Spacing.md)
                        .alpha(if (canDrop) 1f else .4f)
                        .background(
                            if (isLit) colors.accentSoft else colors.background,
                            CircleShape
                        )
                        .border(1.dp, if (isLit) colors.accent else colors.lineStrong, CircleShape)
                        .heightIn(min = 32.dp)
                        .padding(horizontal = Spacing.lg),
                    horizontalArrangement = Arrangement.spacedBy(Spacing.sm),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    DorureIcon(icon, null, size = 14.sp, tint = tint)
                    Text(
                        status.label,
                        color = color,
                        maxLines = 1,
                        style = DorureTextStyles.subhead
                    )
                    Count("${column.rows.size}", if (isLit) color else colors.text)
                }
            }
        }
    }
}

/** Goes away by itself when the task can no longer close, because a sync can change it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CloseSheet(
    account: Account,
    open: Account.Open,
    id: String,
    status: Status,
    onDismiss: () -> Unit
) {
    val kinds = if (status == Status.DONE) {
        listOf(CloseKind.COMPLETED, CloseKind.MERGED_PR)
    } else {
        listOf(CloseKind.WONT_DO, CloseKind.FAILED)
    }
    var kind by rememberSaveable { mutableStateOf(kinds.first()) }
    var url by rememberSaveable { mutableStateOf("") }
    val found by read(account, open, id) {
        try {
            find { task(id).task }
        } catch (error: CoreException) {
            // Without a task there is no sheet, so it must not stay open unseen.
            Log.w("Dorure", "The task to close cannot be read", error)
            Found(null)
        }
    }
    val task = (found ?: return).item
    if (task == null || !task.status.canMoveTo(status)) {
        LaunchedEffect(Unit) { onDismiss() }
        return
    }
    val colors = DorureTheme.colors
    ModalBottomSheet(
        onDismiss,
        // It is a window of its own, so the flag of the app does not reach it.
        Modifier.semantics { testTagsAsResourceId = true },
        rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ) {
        Column(
            Modifier
                .verticalScroll(rememberScrollState())
                .padding(start = Spacing.xxl, end = Spacing.xxl, bottom = Spacing.xl)
        ) {
            Text(
                "Close as ${status.label}",
                Modifier.semantics { heading() },
                color = colors.text,
                style = DorureTextStyles.title
            )
            Text(
                task.title,
                Modifier.padding(top = Spacing.xs, bottom = Spacing.md),
                color = colors.textSecondary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                style = DorureTextStyles.callout
            )
            Column(Modifier.selectableGroup()) {
                for (choice in kinds) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .selectable(choice == kind, role = Role.RadioButton) { kind = choice }
                            .heightIn(min = 48.dp)
                            .testTag("close-reason-${choice.name.lowercase()}"),
                        horizontalArrangement = Arrangement.spacedBy(Spacing.lg),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        RadioButton(choice == kind, null)
                        Text(
                            closeText(CloseReason(choice, null, null, null)),
                            color = colors.text,
                            style = DorureTextStyles.body
                        )
                    }
                }
            }
            OutlinedTextField(
                url,
                { url = it },
                Modifier
                    .fillMaxWidth()
                    .padding(vertical = Spacing.md)
                    .testTag("close-url"),
                label = { Text("Link (optional)") },
                leadingIcon = { DorureIcon(PhosphorIcon.Link, null) },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                singleLine = true
            )
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(Spacing.md, Alignment.End)
            ) {
                TextButton(onDismiss) { Text("Cancel") }
                Button(
                    {
                        onDismiss()
                        val link = url.trim().ifEmpty { null }
                        account.close(task, status, CloseReason(kind, link, null, null))
                    },
                    Modifier.testTag("close-submit")
                ) { Text("Close task") }
            }
        }
    }
}
