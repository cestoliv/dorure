package fr.chevro.dorure

import android.text.format.DateFormat
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import fr.chevro.dorure.core.Client
import fr.chevro.dorure.core.TaskRow
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Radius
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.design.SwatchColor
import fr.chevro.dorure.design.color
import fr.chevro.dorure.domain.Bot
import fr.chevro.dorure.domain.CloseKind
import fr.chevro.dorure.domain.CloseReason
import fr.chevro.dorure.domain.Member
import fr.chevro.dorure.domain.Project
import fr.chevro.dorure.domain.Status
import fr.chevro.dorure.domain.TaskLabel
import fr.chevro.dorure.domain.TodoTask
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter

internal val TaskRow.id get() = view.task.id

/** What a task names by its id. */
class Look(
    val projects: Map<String, Project>,
    val labels: Map<String, TaskLabel>,
    val bots: Map<String, Bot>,
    val members: Map<String, Member>,
    /** The user, who has one id in each workspace. */
    val me: Set<String>
)

fun Client.look(): Look {
    val workspaces = workspaces().map { it.id }
    return Look(
        workspaces.flatMap(::projects).associateBy { it.id },
        workspaces.flatMap(::labels).associateBy { it.id },
        workspaces.flatMap(::bots).associateBy { it.id },
        workspaces.flatMap(::members).associateBy { it.id },
        workspaces.mapNotNull(::me).toSet()
    )
}

/** All digits have the same width, so a new number moves nothing. */
val TextStyle.tabular get() = copy(fontFeatureSettings = "tnum")

fun nearDay(date: LocalDate, today: LocalDate): String? = when (date) {
    today.minusDays(1) -> "Yesterday"
    today -> "Today"
    today.plusDays(1) -> "Tomorrow"
    else -> null
}

fun dayText(date: LocalDate, today: LocalDate): String = nearDay(date, today)
    ?: date.format(
        DateTimeFormatter.ofPattern(if (date.year == today.year) "EEE d MMM" else "EEE d MMM yyyy")
    )

/** Without the day when the [header] above the task says it. */
fun dueText(
    date: LocalDate,
    time: Instant?,
    today: LocalDate,
    header: LocalDate?,
    is24Hour: Boolean,
    zone: ZoneId = ZoneId.systemDefault()
): String = listOfNotNull(
    dayText(date, today).takeIf { date != header },
    time?.let { timeText(it, is24Hour, zone) }
).joinToString(" ")

private fun timeText(time: Instant, is24Hour: Boolean, zone: ZoneId): String =
    time.atZone(zone).format(DateTimeFormatter.ofPattern(if (is24Hour) "HH:mm" else "h:mm a"))

/** Null for a start that has come, and for a closed task. */
fun startText(
    date: LocalDate,
    time: Instant?,
    today: LocalDate,
    now: Instant,
    is24Hour: Boolean,
    isClosed: Boolean,
    zone: ZoneId = ZoneId.systemDefault()
): String? = when {
    isClosed -> null
    date > today -> "Starts ${nearDay(date, today)?.lowercase() ?: dayText(date, today)}"
    date == today && time != null && time > now -> "Starts ${timeText(time, is24Hour, zone)}"
    else -> null
}

fun closeText(reason: CloseReason): String = when (reason.kind) {
    CloseKind.COMPLETED -> "Completed"

    CloseKind.MERGED_PR -> {
        // Such as 408 in `/pull/408/files`.
        val number = reason.url?.substringBefore('#')?.substringBefore('?')?.split('/')
            ?.lastOrNull { part -> part.isNotEmpty() && part.all { it in '0'..'9' } }
        if (number == null) "Merged PR" else "Merged #$number"
    }

    CloseKind.DUPLICATE -> "Duplicate"

    CloseKind.WONT_DO -> "Won't do"

    CloseKind.SUPERSEDED -> "Superseded"

    CloseKind.FAILED -> "Failed"
}

/** From this level on, the rows of a tree do not move further, so that the text has room. */
const val MAX_INDENT = 6

/** The space that a row of a tree leaves on its left. */
fun indent(depth: Int) = 22.dp * minOf(depth, MAX_INDENT)

/**
 * What a row shows. [header] is the day above it. Without [onComplete], it has no ring. The row
 * around it takes the taps.
 */
@Composable
fun TaskRowContent(
    row: TaskRow,
    look: Look,
    today: LocalDate,
    header: LocalDate? = null,
    onComplete: (() -> Unit)? = null
) {
    val task = row.view.task
    // With large text or in a deep tree, a name on the right leaves no room for the title.
    val isNarrow = LocalDensity.current.fontScale > 1.3f || row.depth > 3u
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .padding(start = indent(row.depth.toInt()), end = Spacing.screen)
    ) {
        if (onComplete != null) {
            PriorityRing(task.title, task.priority.toInt(), onComplete)
        } else {
            Box(Modifier.width(Spacing.screen))
        }
        Column(
            Modifier
                .weight(1f)
                .padding(vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(Spacing.xs)
        ) {
            Text(task.title, color = DorureTheme.colors.text, style = DorureTextStyles.body)
            Facts(row, look, today, header, hasProject = isNarrow)
        }
        Column(
            Modifier
                .padding(start = Spacing.md, top = Spacing.lg, bottom = Spacing.lg)
                .widthIn(max = 96.dp),
            verticalArrangement = Arrangement.spacedBy(Spacing.sm),
            horizontalAlignment = Alignment.End
        ) {
            Avatars(task, look)
            if (!isNarrow) look.projects[task.projectId]?.let { ProjectName(it) }
        }
    }
}

/** The assignee who is not the user, and the bot. */
@Composable
fun Avatars(task: TodoTask, look: Look) {
    Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) {
        look.members[task.assigneeId]?.takeIf { it.id !in look.me }?.let { PersonAvatar(it) }
        look.bots[task.delegateId]?.let { BotAvatar(it) }
    }
}

@Composable
private fun PriorityRing(title: String, priority: Int, onComplete: () -> Unit) {
    val colors = DorureTheme.colors
    val color = when (priority) {
        1 -> colors.p1
        2 -> colors.p2
        3 -> colors.p3
        else -> colors.p4
    }
    // In the middle of the first line, which grows with the font scale.
    val top = with(LocalDensity.current) { DorureTextStyles.body.lineHeight.toDp() } - 20.dp
    Box(
        Modifier
            .size(48.dp, 48.dp + top)
            .toggleable(value = false, role = Role.Checkbox) { onComplete() }
            .testTag("task-check-$title")
            .semantics { contentDescription = "Complete $title, priority $priority" },
        contentAlignment = Alignment.Center
    ) {
        Box(
            Modifier
                .size(20.dp)
                .background(
                    if (priority < 4) color.copy(alpha = .1f) else Color.Transparent,
                    CircleShape
                )
                .border(1.6.dp, color, CircleShape)
        )
    }
}

/** One line that wraps, or nothing. */
@Composable
fun Facts(
    row: TaskRow,
    look: Look,
    today: LocalDate,
    header: LocalDate? = null,
    hasProject: Boolean = false
) {
    val task = row.view.task
    val colors = DorureTheme.colors
    val is24Hour = DateFormat.is24HourFormat(LocalContext.current)
    val facts = buildList<@Composable () -> Unit> {
        if (row.isWaiting || task.status != Status.TODO) add { StatusChip(row) }
        task.startDate?.let(LocalDate::parse)
            ?.let {
                val isClosed = task.closedAt != null
                startText(it, task.startTime, today, Instant.now(), is24Hour, isClosed)
            }
            ?.let { add { Fact(it, icon = PhosphorIcon.PlayCircle) } }
        val date = task.dueDate?.let(LocalDate::parse)
        val due = date?.let { dueText(it, task.dueTime, today, header, is24Hour) }.orEmpty()
        if (date != null && due.isNotEmpty()) {
            val color = when {
                task.closedAt != null || date > today -> colors.textSecondary
                date < today -> colors.error
                else -> colors.ok
            }
            add {
                Fact(
                    due,
                    icon = PhosphorIcon.CalendarBlank.takeIf { date != header },
                    color = color
                )
            }
        }
        if (row.subtasks > 0u) {
            val count = "${row.closedSubtasks}/${row.subtasks}"
            val spoken = "${row.closedSubtasks} of ${row.subtasks} subtasks done"
            add { Fact(count, spoken, PhosphorIcon.ListChecks, slot = 24.sp) }
        }
        if (row.comments > 0u) {
            val spoken = if (row.comments == 1u) "1 comment" else "${row.comments} comments"
            add { Fact("${row.comments}", spoken, PhosphorIcon.ChatCircle, slot = 14.sp) }
        }
        for (label in task.labelIds.mapNotNull { look.labels[it] }) {
            if (label.id in row.view.outOfScopeLabelIds) {
                add {
                    Fact(
                        "@${label.name}",
                        "${label.name}, out of scope",
                        color = colors.textTertiary
                    )
                }
            } else {
                add { Fact("@${label.name}") }
            }
        }
        if (hasProject) look.projects[task.projectId]?.let { add { ProjectName(it) } }
    }
    if (facts.isEmpty()) return
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(Spacing.md),
        verticalArrangement = Arrangement.spacedBy(Spacing.xs),
        itemVerticalAlignment = Alignment.CenterVertically
    ) { for (fact in facts) fact() }
}

/** Two digits fit in the [slot] of a count, so a longer one does not move the next fact. */
@Composable
private fun Fact(
    text: String,
    spoken: String? = null,
    icon: PhosphorIcon? = null,
    color: Color = DorureTheme.colors.textSecondary,
    slot: TextUnit = 0.sp
) {
    Row(
        if (spoken == null) {
            Modifier
        } else {
            Modifier.clearAndSetSemantics { contentDescription = spoken }
        },
        horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (icon != null) DorureIcon(icon, null, size = 13.sp, tint = color)
        Text(
            text,
            Modifier.widthIn(min = slot.scaled()),
            color = color,
            style = DorureTextStyles.caption.tabular
        )
    }
}

/** A task that is only Todo has none. */
@Composable
fun StatusChip(row: TaskRow) {
    val colors = DorureTheme.colors
    val shape = RoundedCornerShape(Radius.sm)
    val task = row.view.task
    if (row.isWaiting) {
        return Chip(
            "Waiting for you",
            colors.statusWaiting,
            Modifier.border(1.5.dp, colors.statusWaiting, shape),
            PhosphorIcon.QuestionBold
        )
    }
    when (task.status) {
        Status.TODO -> Unit

        Status.DRAFT ->
            Chip("Draft", colors.statusDraft, Modifier.dashedBorder(colors.statusDraftBorder))

        Status.IN_PROGRESS -> Chip(
            "In progress",
            colors.statusInProgress,
            Modifier.background(colors.statusInProgressBackground, shape),
            PhosphorIcon.CircleNotchBold,
            isTurning = true
        )

        Status.ERROR -> Chip(
            "Error",
            colors.statusError,
            Modifier.background(colors.statusErrorBackground, shape),
            PhosphorIcon.WarningBold
        )

        Status.DONE -> Chip(
            task.closeReason?.let(::closeText) ?: "Completed",
            colors.statusDone,
            Modifier.background(colors.statusDoneBackground, shape),
            if (task.closeReason?.kind == CloseKind.MERGED_PR) {
                PhosphorIcon.GitMergeBold
            } else {
                PhosphorIcon.CheckBold
            }
        )

        Status.CANCELLED -> Chip(
            task.closeReason?.let(::closeText) ?: "Cancelled",
            colors.statusCancelled,
            Modifier.background(colors.statusCancelledBackground, shape)
        )
    }
}

@Composable
private fun Chip(
    text: String,
    color: Color,
    modifier: Modifier,
    icon: PhosphorIcon? = null,
    isTurning: Boolean = false
) {
    Row(
        modifier
            .height(20.sp.scaled())
            .padding(horizontal = 7.dp),
        horizontalArrangement = Arrangement.spacedBy(Spacing.xs),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (icon != null) {
            DorureIcon(icon, null, if (isTurning) turning() else Modifier, 12.sp, color)
        }
        Text(
            text,
            color = color,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            style = DorureTextStyles.chip
        )
    }
}

/** It stands still when the system has no animations. */
@Composable
private fun turning(): Modifier {
    val angle = rememberInfiniteTransition()
        .animateFloat(0f, 360f, infiniteRepeatable(tween(1600, easing = LinearEasing)))
    // Only the layer reads the angle, so a frame does not compose again.
    return Modifier.graphicsLayer { rotationZ = angle.value }
}

/** The border of the foundation has no dashes. */
private fun Modifier.dashedBorder(color: Color) = drawBehind {
    val width = 1.dp.toPx()
    drawRoundRect(
        color,
        Offset(width / 2, width / 2),
        Size(size.width - width, size.height - width),
        CornerRadius(Radius.sm.toPx()),
        Stroke(width, pathEffect = PathEffect.dashPathEffect(floatArrayOf(3 * width, 3 * width)))
    )
}

@Composable
private fun TextUnit.scaled() = with(LocalDensity.current) { toDp() }

/** The icon or the emoji that a project or a bot stores. */
@Composable
fun StoredIcon(stored: String?, fallback: PhosphorIcon, tint: Color, size: TextUnit) {
    val icon = stored?.let { PhosphorIcon.fromId(it) }
    // The name of an icon that a newer app wrote is ASCII, and an emoji is not.
    val emoji = stored?.takeIf { text -> icon == null && text.any { it.code > 127 } }
    if (emoji != null) {
        Text(emoji, style = TextStyle(fontSize = size, lineHeight = size))
    } else {
        DorureIcon(icon ?: fallback, null, size = size, tint = tint)
    }
}

/** A colour that a newer app wrote has no swatch. */
fun swatch(stored: String?) = stored?.let { SwatchColor.fromId(it) } ?: SwatchColor.Graphite

@Composable
fun ProjectName(project: Project) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(Spacing.xs),
        verticalAlignment = Alignment.CenterVertically
    ) {
        StoredIcon(project.icon, PhosphorIcon.FolderSimple, swatch(project.color).color, 13.sp)
        Text(
            project.name,
            color = DorureTheme.colors.textTertiary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            style = DorureTextStyles.caption
        )
    }
}

/** A squircle, and a person is a circle. The badge says that it is a bot. */
@Composable
fun BotAvatar(bot: Bot) {
    val colors = DorureTheme.colors
    Box(Modifier.semantics { contentDescription = "Delegated to ${bot.name}" }) {
        Box(
            Modifier
                .size(24.sp.scaled())
                // A gap around it, where it covers the circle of a person.
                .drawBehind {
                    val gap = 2.dp.toPx()
                    drawRoundRect(
                        colors.background,
                        Offset(-gap, -gap),
                        Size(size.width + 2 * gap, size.height + 2 * gap),
                        CornerRadius(9.dp.toPx())
                    )
                }
                .background(swatch(bot.color).light, RoundedCornerShape(7.dp)),
            contentAlignment = Alignment.Center
        ) { StoredIcon(bot.icon, PhosphorIcon.Robot, Color.White, 14.sp) }
        Box(
            Modifier
                .align(Alignment.BottomEnd)
                .offset(3.dp, 3.dp)
                .size(11.dp)
                .background(colors.background, RoundedCornerShape(4.dp))
                .padding(2.dp)
                .background(colors.accent, RoundedCornerShape(2.dp))
        )
    }
}

private val peopleColors =
    listOf(
        SwatchColor.Pine,
        SwatchColor.Brown,
        SwatchColor.Teal,
        SwatchColor.Purple,
        SwatchColor.Rust
    )

@Composable
private fun PersonAvatar(member: Member) {
    val name = member.displayName.ifBlank { member.email }
    Box(
        Modifier
            .size(24.sp.scaled())
            .background(
                peopleColors[member.id.hashCode().mod(peopleColors.size)].light,
                CircleShape
            )
            .clearAndSetSemantics { contentDescription = "Assigned to $name" },
        contentAlignment = Alignment.Center
    ) {
        Text(
            name.split(" ").filter { it.isNotEmpty() }.take(2)
                .joinToString("") { it.substring(0, it.offsetByCodePoints(0, 1)).uppercase() },
            color = Color.White,
            style = DorureTextStyles.chip.copy(fontSize = 10.5.sp)
        )
    }
}
