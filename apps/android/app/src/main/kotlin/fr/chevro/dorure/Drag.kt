package fr.chevro.dorure

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.structuralEqualityPolicy
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import fr.chevro.dorure.core.DropTarget
import fr.chevro.dorure.core.TaskEdit
import fr.chevro.dorure.core.TaskRow
import fr.chevro.dorure.core.dropTarget
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.Radius
import fr.chevro.dorure.domain.TodoTask
import java.time.LocalDate
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

private val TodoTask.place get() = Triple(projectId, parentTaskId, position)

/** The index after the last row below [index] in the tree. */
private fun List<TaskRow>.end(index: Int): Int =
    (index + 1..lastIndex).firstOrNull { this[it].depth <= this[index].depth } ?: size

/** What a drop of [id] in its own place would write. */
private fun List<TaskRow>.start(id: String): TaskEdit? {
    val from = indexOfFirst { it.id == id }
    if (from < 0) return null
    return dropTarget(this, id, getOrNull(from - 1)?.id, this[from].depth.toInt())?.edit
}

/** What a drop of [id] writes, or null when it changes nothing. */
fun List<TaskRow>.move(
    id: String,
    after: String?,
    depth: Int,
    start: TaskEdit? = start(id)
): TaskEdit? = dropTarget(this, id, after, depth)?.edit?.takeIf { it != start }

/** An action that does the same as a drag below [after]. */
class Step(val label: String, val after: String?, val depth: Int)

/** The actions that do something for [row]. */
fun List<TaskRow>.steps(row: TaskRow): List<Step> {
    val from = indexOfFirst { it.id == row.id }
    if (from < 0) return emptyList()
    val depth = row.depth.toInt()
    val end = end(from)
    val before = subList(0, from)
    val previous = before.indexOfLast { it.depth <= row.depth }
        .takeIf { it >= 0 && this[it].depth == row.depth }
    val next = end.takeIf { it < size && this[it].depth == row.depth }
    val parent = before.indexOfLast { it.depth < row.depth }.takeIf { it >= 0 }

    val start by lazy { start(row.id) }

    // The core reads all the rows for an answer, so ask it only when siblings on the screen can be
    // from two workspaces or below two hidden parents.
    fun step(label: String, beside: TaskRow?, after: String?, depth: Int): Step? {
        val (task, other) = row.view.task to beside?.view?.task
        val isSure = other == null || (
            other.workspaceId == task.workspaceId && other.parentTaskId == task.parentTaskId
            )
        return Step(label, after, depth).takeIf {
            isSure || move(row.id, after, depth, start) != null
        }
    }
    return listOfNotNull(
        previous?.let { step("Move up", this[it], getOrNull(it - 1)?.id, depth) },
        next?.let { step("Move down", this[it], this[end(it) - 1].id, depth) },
        previous?.let { step("Nest", this[it], this[from - 1].id, depth + 1) },
        parent?.let {
            // Below the siblings that follow, because they stay with the parent.
            val last = end(it)
            step("Unnest", null, this[if (last == end) from - 1 else last - 1].id, depth - 1)
        }
    )
}

/** What [detectDrag] moves. */
interface Lift {
    /** A drop waits for its write. */
    val isSaving: Boolean

    /** False when there is nothing to lift at [position]. */
    fun lift(position: Offset): Boolean

    /**
     * [hasMoved] stays true once the finger went further than the touch slop. Before that, the person
     * chose no place, also when a sync or a scroll moves another one under the finger.
     */
    fun move(position: Offset, hasMoved: Boolean)

    fun cancel()
}

/** The row that the finger holds, and the place where it would go. */
@Stable
class Drag(
    private val list: LazyListState,
    private val density: Density,
    private val rows: () -> List<TaskRow>
) : Lift {
    private var id by mutableStateOf<String?>(null)
    private var grip = Offset.Zero
    private var rowTop = 0f
    private var finger by mutableStateOf(Offset.Zero)

    private var hasMoved by mutableStateOf(false)

    /** The height of the folded rows that were on the screen. */
    private var folded by mutableIntStateOf(0)

    /** False while the row waits for the write of its drop. */
    private var isHeld by mutableStateOf(false)

    /** The lifted row. Null also when someone deleted its task. */
    val row by derivedStateOf { rows().find { it.id == id } }

    /**
     * Goes below the list. Without it, a list near its end would scroll back into the place of the
     * folded rows, and move all rows under the finger. Rows below the screen need no space, because
     * without them the list only ends at the lower edge.
     */
    val space get() = with(density) { (if (row == null) 0 else folded).toDp() }

    override val isSaving get() = id != null && !isHeld

    /** How far the finger moved the row. */
    val offset get() = Offset(finger.x - grip.x, rowTop + finger.y - grip.y)

    /** The rows of the list. The subtasks of the lifted row are folded into it. */
    val shown by derivedStateOf {
        val all = rows()
        val from = all.indexOfFirst { it.id == id }
        if (from < 0) all else all.take(from + 1) + all.drop(all.end(from))
    }

    private fun items(): Map<Any?, LazyListItemInfo> =
        list.layoutInfo.visibleItemsInfo.associateBy { it.key }

    /** The id of the row above the gap at the finger. */
    private val above by derivedStateOf(structuralEqualityPolicy()) {
        val items = items()
        val others = shown.filter { it.id != id }

        fun isAbove(item: LazyListItemInfo) = item.offset + item.size / 2 <= finger.y
        val last = others.indexOfLast { row -> items[row.id]?.let(::isAbove) == true }
        val first = others.indexOfFirst { it.id in items }
        val gap = when {
            last >= 0 -> last + 1

            first >= 0 -> first

            // The lifted row fills the screen.
            else -> shown.indexOfFirst { it.id == id }
        }
        others.getOrNull(gap - 1)?.id
    }

    private val depth by derivedStateOf(structuralEqualityPolicy()) {
        val levels = (finger.x - grip.x) / with(density) { indent(1).toPx() }
        (row?.depth?.toInt() ?: 0) + levels.roundToInt()
    }

    private var found by mutableStateOf<DropTarget?>(null)

    /** Null without a lifted row, before a move, and where it cannot go. */
    val target get() = found.takeIf { isHeld }

    /**
     * Keeps [target] up to date. With hundreds of rows, the core needs longer than a frame, so it
     * works off the main thread. The places that the finger passed in that time are left out.
     */
    suspend fun follow(onChange: () -> Unit) = snapshotFlow {
        if (isHeld && hasMoved) Triple(rows(), above, depth) else null
    }.collect { place ->
        val id = id
        val last = found
        found = if (place == null || id == null) {
            null
        } else {
            val (rows, above, depth) = place
            withContext(Dispatchers.Default) { dropTarget(rows, id, above, depth) }
        }
        if (isHeld && last != null && found != null && found != last) onChange()
    }

    /** The id of the row that the lifted one would go below. Null also when it is not on screen. */
    val parent get() = (target?.edit as? TaskEdit.Move)?.parentTaskId

    /** The lower edge of the row above the gap, or the upper edge of the next one. */
    val lineTop: Float
        get() {
            val items = items()
            items[above]?.let { return (it.offset + it.size).toFloat() }
            val next = shown.drop(shown.indexOfFirst { it.id == above } + 1)
            return next.firstNotNullOfOrNull { items[it.id] }?.offset?.toFloat() ?: 0f
        }

    override fun lift(position: Offset): Boolean {
        if (id != null) return false
        val item = list.layoutInfo.visibleItemsInfo
            .find { position.y >= it.offset && position.y < it.offset + it.size } ?: return false
        val rows = rows()
        val from = rows.indexOfFirst { it.id == item.key }
        if (from < 0) return false
        val items = items()
        folded = rows.subList(from + 1, rows.end(from)).sumOf { items[it.id]?.size ?: 0 }
        grip = position
        finger = position
        rowTop = item.offset.toFloat()
        id = rows[from].id
        found = null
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

    /** Keeps the row lifted until the list has its new place, so that the old one does not flash. */
    suspend fun drop(account: Account) {
        val id = id ?: return
        val (rows, above, depth) = Triple(rows(), above, depth)
        isHeld = false
        try {
            withTimeoutOrNull(2_000) {
                var place: Any? = null
                val isSaved = account.edit {
                    val edit = rows.move(id, above, depth)
                    if (edit != null) {
                        editTask(id, listOf(edit))
                        place = task(id).task.place
                    }
                }
                if (!isSaved.await() || place == null) return@withTimeoutOrNull
                // A sync can bring other rows before the ones with this write.
                snapshotFlow { this@Drag.rows().find { it.id == id }?.view?.task?.place }
                    .first { it == null || it == place }
                // The list follows its first row by key, also when that is the one that moved away.
                if (list.layoutInfo.visibleItemsInfo.firstOrNull()?.key == id) {
                    list.requestScrollToItem(
                        list.firstVisibleItemIndex,
                        list.firstVisibleItemScrollOffset
                    )
                }
                // The row is still the lifted one in this frame, so it does not fly to its place.
                withFrameNanos {}
            }
        } finally {
            this.id = null
        }
    }

    /** Pixels in a second. It grows from the start of the edge zone to the edge. */
    private val speed: Float
        get() {
            val zone = with(density) { 72.dp.toPx() }
            val height = list.layoutInfo.viewportSize.height
            return 12 * when {
                // A row that was lifted in the zone waits for a move to the edge.
                finger.y > maxOf(height - zone, grip.y + zone / 8) ->
                    minOf(finger.y - height + zone, zone)

                finger.y < minOf(zone, grip.y - zone / 8) -> maxOf(finger.y - zone, -zone)

                else -> 0f
            }
        }

    val isScrolling by derivedStateOf {
        val speed = speed
        val canScroll = if (speed > 0) list.canScrollForward else list.canScrollBackward
        isHeld && hasMoved && row != null && speed != 0f && canScroll
    }

    suspend fun scroll() = list.scroll {
        var last = withFrameNanos { it }
        while (isScrolling) {
            val now = withFrameNanos { it }
            scrollBy(speed * (now - last) / 1e9f)
            last = now
        }
    }
}

/**
 * Runs [drag] from a long press to the end of the touch. Without a move, there is no drop. [onUp] gets
 * the end of the touch before the children, and something must consume it before their main pass.
 */
suspend fun PointerInputScope.detectDrag(
    drag: Lift,
    onLift: () -> Unit,
    onDrop: () -> Unit,
    onUp: (PointerInputChange) -> Unit = { it.consume() }
) = awaitEachGesture {
    val down = awaitFirstDown(requireUnconsumed = false)
    // Another finger can go on with the press when the first one leaves.
    val press = awaitLongPressOrCancellation(down.id) ?: return@awaitEachGesture
    val isLifted = drag.lift(press.position)
    // While a drop is saved, a long press does nothing, and its end must not open the task.
    if (!isLifted && !drag.isSaving) return@awaitEachGesture
    if (isLifted) onLift()
    var hasMoved = false
    try {
        while (true) {
            // Before the rows and the list, so that there is no tap, no swipe and no scroll.
            val event = awaitPointerEvent(PointerEventPass.Initial)
            val change = event.changes.find { it.id == press.id } ?: break
            val isUp = change.changedToUp()
            // Without an up, the system took the touch away.
            if (!isUp && !change.pressed) break
            event.changes.forEach { if (isUp && it == change) onUp(it) else it.consume() }
            if (isLifted && hasMoved && isUp) onDrop()
            if (isUp) break
            val distance = (change.position - press.position).getDistance()
            if (distance > viewConfiguration.touchSlop) hasMoved = true
            if (isLifted) drag.move(change.position, hasMoved)
        }
    } finally {
        if (isLifted) drag.cancel()
    }
}

/** The lifted row at the finger and the line at its target, above the list. */
@Composable
fun DragOverlay(drag: Drag, look: Look, today: LocalDate) {
    val colors = DorureTheme.colors
    val haptic = LocalHapticFeedback.current
    LaunchedEffect(drag, drag.isScrolling) { if (drag.isScrolling) drag.scroll() }
    LaunchedEffect(drag) {
        drag.follow { haptic.performHapticFeedback(HapticFeedbackType.SegmentTick) }
    }
    val row = drag.row ?: return
    val shape = RoundedCornerShape(Radius.md)
    Box(
        Modifier
            .fillMaxWidth()
            .graphicsLayer {
                translationX = drag.offset.x
                translationY = drag.offset.y
                shadowElevation = 8.dp.toPx()
                this.shape = shape
            }
            .background(colors.surface, shape)
            .border(1.5.dp, colors.accent, shape)
            // The row in the list speaks for it.
            .clearAndSetSemantics {}
    ) { TaskRowContent(row, look, today) {} }
    // Above the lifted row, which covers the gap most of the time.
    Box(
        Modifier
            .fillMaxSize()
            .drawBehind {
                val depth = drag.target?.depth?.toInt() ?: return@drawBehind
                val radius = 4.dp.toPx()
                val width = 2.5.dp.toPx()
                // Rows stop at the last indent. The line goes on in small steps, so that each level
                // has its own place.
                val deeper = 6.dp * (depth - MAX_INDENT).coerceIn(0, 12)
                val x = (indent(depth) + deeper + 18.dp).toPx()
                val y = drag.lineTop.coerceIn(radius, size.height - radius)
                drawCircle(colors.accent, radius, Offset(x, y))
                drawLine(colors.accent, Offset(x, y), Offset(size.width, y), width)
            }
    )
}
