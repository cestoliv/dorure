package fr.chevro.dorure

import android.util.Log
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import fr.chevro.dorure.core.Client
import fr.chevro.dorure.core.CoreException
import fr.chevro.dorure.core.TaskQuery
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.design.SwatchColor
import fr.chevro.dorure.design.color
import fr.chevro.dorure.domain.Project
import fr.chevro.dorure.domain.Status
import fr.chevro.dorure.domain.TaskView
import java.time.Duration
import java.time.LocalDate
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

sealed interface Place {
    data object Inbox : Place

    data object Today : Place

    data object Upcoming : Place

    data class Project(val id: String) : Place
}

private val openStatuses = listOf(Status.DRAFT, Status.TODO, Status.IN_PROGRESS, Status.ERROR)

private val everything = TaskQuery(
    workspaceId = null,
    projectId = null,
    inbox = false,
    parentTaskId = null,
    statuses = openStatuses,
    assigneeId = null,
    delegateId = null,
    dueFrom = null,
    dueBy = null
)

private fun Place.query(today: LocalDate) = when (this) {
    Place.Inbox -> everything.copy(inbox = true)
    Place.Today -> everything.copy(dueBy = "$today")
    Place.Upcoming -> everything.copy(dueFrom = "${today.plusDays(1)}")
    is Place.Project -> everything.copy(projectId = id)
}

/** Reads the store again after each change. Null until the first result. */
@Composable
private fun <T> read(
    account: Account,
    open: Account.Open,
    vararg keys: Any?,
    query: Client.() -> T
): State<T?> = produceState(null, open, account.revision, *keys) {
    try {
        value = withContext(Dispatchers.IO) { open.client.query() }
    } catch (error: CancellationException) {
        throw error
    } catch (error: Exception) {
        // The last value stays.
        Log.w("Dorure", "A read failed", error)
    }
}

/** Without an item, someone deleted it. */
private class Found<T>(val item: T?)

private val Found<*>?.isGone get() = this != null && item == null

private fun <T> find(query: () -> T): Found<T> = try {
    Found(query())
} catch (_: CoreException.NotFound) {
    Found(null)
}

/** Changes at midnight, and on a return to the app, because a wait stops while the device sleeps. */
@Composable
private fun today(): LocalDate {
    var today by remember { mutableStateOf(LocalDate.now()) }
    LaunchedEffect(Unit) {
        while (true) {
            val now = ZonedDateTime.now()
            val midnight = now.toLocalDate().plusDays(1).atStartOfDay(now.zone)
            delay(Duration.between(now, midnight).toMillis() + 1)
            today = LocalDate.now()
        }
    }
    LifecycleResumeEffect(Unit) {
        today = LocalDate.now()
        onPauseOrDispose {}
    }
    return today
}

@Composable
private fun Title(text: String) {
    Text(
        text,
        Modifier
            .padding(horizontal = Spacing.screen, vertical = Spacing.md)
            .semantics { heading() },
        color = DorureTheme.colors.text,
        style = DorureTextStyles.largeTitle
    )
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Box(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(Spacing.screen),
        contentAlignment = Alignment.Center
    ) { content() }
}

@Composable
private fun Empty(text: String, tag: String) {
    Centered {
        Text(
            text,
            Modifier.testTag(tag),
            color = DorureTheme.colors.textSecondary,
            textAlign = TextAlign.Center,
            style = DorureTextStyles.body
        )
    }
}

@Composable
private fun Loading() {
    Centered {
        CircularProgressIndicator(
            Modifier
                .testTag("loading")
                .semantics { contentDescription = "Loading your tasks" }
        )
    }
}

@Composable
fun TaskList(account: Account, open: Account.Open, place: Place, onTask: (String) -> Unit) {
    val today = today()
    // Each account has a workspace, so without one the first pull is not here yet.
    val tasks by read(account, open, place, today) {
        if (workspaces().isEmpty()) null else tasks(place.query(today))
    }
    val project by read(account, open, place) {
        (place as? Place.Project)?.let { find { project(it.id) } }
    }
    if (project.isGone) return Empty("This project is gone.", "project-gone")
    Column(Modifier.fillMaxSize()) {
        val (title, tag, empty) = when (place) {
            Place.Inbox -> Triple("Inbox", "empty-inbox", "Your Inbox is empty.")

            Place.Today -> Triple("Today", "empty-today", "Nothing is due today.")

            Place.Upcoming ->
                Triple("Upcoming", "empty-upcoming", "Nothing is due in the next days.")

            is Place.Project ->
                Triple(
                    project?.item?.name.orEmpty(),
                    "empty-project",
                    "This project has no open task."
                )
        }
        Title(title)
        val rows = tasks
        when {
            rows == null -> Loading()
            rows.isEmpty() -> Empty(empty, tag)
            else -> Tasks(rows, onTask)
        }
    }
}

// The task lists replace these rows.
@Composable
private fun Tasks(tasks: List<TaskView>, onTask: (String) -> Unit) {
    LazyColumn(Modifier.fillMaxSize()) {
        items(tasks, { it.task.id }) { (task) ->
            Column(
                Modifier
                    .fillMaxWidth()
                    .clickable { onTask(task.id) }
                    .heightIn(min = 48.dp)
                    .padding(horizontal = Spacing.screen, vertical = Spacing.lg)
            ) {
                Text(
                    task.title,
                    color = DorureTheme.colors.text,
                    style = DorureTextStyles.body
                )
                task.dueDate?.let { Due(it) }
            }
            HorizontalDivider()
        }
    }
}

@Composable
private fun Due(date: String) {
    Text(
        LocalDate.parse(date).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM)),
        color = DorureTheme.colors.textSecondary,
        style = DorureTextStyles.caption
    )
}

/** Read-only, until the task detail replaces it. */
@Composable
fun TaskScreen(account: Account, open: Account.Open, id: String) {
    val view by read(account, open, id) { find { task(id) } }
    if (view.isGone) return Empty("This task is gone.", "task-gone")
    val task = view?.item?.task ?: return
    SelectionContainer {
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(Spacing.screen),
            verticalArrangement = Arrangement.spacedBy(Spacing.lg)
        ) {
            Text(
                task.title,
                Modifier.semantics { heading() },
                color = DorureTheme.colors.text,
                style = DorureTextStyles.title
            )
            task.dueDate?.let { Due(it) }
            Text(
                task.descriptionMd,
                color = DorureTheme.colors.text,
                style = DorureTextStyles.body
            )
        }
    }
}

@Composable
fun SearchScreen(account: Account, open: Account.Open, onTask: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    val found by read(account, open, text) {
        // A task and its comments can all match.
        text to search(text, 50u).map { it.task }.distinctBy { it.task.id }
    }
    Column(Modifier.fillMaxSize()) {
        Title("Search")
        OutlinedTextField(
            text,
            { text = it },
            Modifier
                .fillMaxWidth()
                .padding(horizontal = Spacing.screen, vertical = Spacing.md)
                .testTag("search-text"),
            placeholder = { Text("Tasks and comments") },
            leadingIcon = { DorureIcon(PhosphorIcon.MagnifyingGlass, null) },
            singleLine = true
        )
        // While a new text is read, the result of the last one stays.
        val (searched, tasks) = found ?: return
        when {
            tasks.isNotEmpty() -> Tasks(tasks, onTask)
            text.isBlank() -> Empty("Find a task by its words.", "search-hint")
            searched == text -> Empty("No task has these words.", "empty-search")
        }
    }
}

@Composable
fun BrowseScreen(
    account: Account,
    open: Account.Open,
    onProject: (String) -> Unit,
    onLicences: () -> Unit
) {
    val workspaces by read(account, open) {
        try {
            workspaces().map { it to tree(projects(it.id)) }
        } catch (error: CoreException) {
            // A store that does not work must not hide the sign-out.
            Log.w("Dorure", "The projects cannot be read", error)
            listOf()
        }
    }
    val pending by read(account, open) { pendingCount() }
    var isLeaving by rememberSaveable { mutableStateOf(false) }
    // A shorter page before the first result would lose the place of the scroll.
    val shown = workspaces ?: return Loading()
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
    ) {
        Title("Browse")
        for ((workspace, projects) in shown) {
            SectionTitle(workspace.name)
            if (projects.isEmpty()) Note("No projects yet.")
            for ((project, depth) in projects) ProjectRow(project, depth) { onProject(project.id) }
        }
        SectionTitle("Account")
        Note(listOf(open.userName, open.email).filter { it.isNotBlank() }.joinToString("\n"))
        ActionRow("Licences", "browse-licences", onLicences)
        ActionRow("Sign out", "browse-sign-out") { isLeaving = true }
    }
    if (isLeaving) {
        SignOutDialog(pending, onCancel = { isLeaving = false }) {
            isLeaving = false
            account.signOut()
        }
    }
}

/** The projects that are not archived, each after its parent, with their depth. */
internal fun tree(projects: List<Project>): List<Pair<Project, Int>> {
    val shown = projects.filter { it.archivedAt == null }
    val children = shown.groupBy { it.parentId }

    fun below(parent: String?, depth: Int): List<Pair<Project, Int>> =
        children[parent].orEmpty().flatMap { listOf(it to depth) + below(it.id, depth + 1) }
    return below(null, 0)
}

@Composable
private fun SectionTitle(text: String) {
    Text(
        text,
        Modifier
            .padding(start = Spacing.screen, end = Spacing.screen, top = Spacing.xxl)
            .semantics { heading() },
        color = DorureTheme.colors.textSecondary,
        style = DorureTextStyles.subhead
    )
}

@Composable
private fun Note(text: String) {
    Text(
        text,
        Modifier.padding(horizontal = Spacing.screen, vertical = Spacing.md),
        color = DorureTheme.colors.textSecondary,
        style = DorureTextStyles.body
    )
}

@Composable
private fun ProjectRow(project: Project, depth: Int, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .heightIn(min = 48.dp)
            // A deep tree must leave room for the name.
            .padding(start = Spacing.screen + 22.dp * minOf(depth, 6), end = Spacing.screen),
        horizontalArrangement = Arrangement.spacedBy(Spacing.lg),
        verticalAlignment = Alignment.CenterVertically
    ) {
        val icon = project.icon?.let { PhosphorIcon.fromId(it) }
        val tint = project.color?.let { SwatchColor.fromId(it) } ?: SwatchColor.Graphite
        // The name of an icon that a newer app wrote is ASCII, and an emoji is not.
        val emoji = project.icon?.takeIf { text -> icon == null && text.any { it.code > 127 } }
        if (emoji != null) {
            Text(emoji, style = DorureTextStyles.title)
        } else {
            DorureIcon(icon ?: PhosphorIcon.FolderSimple, null, tint = tint.color)
        }
        Text(project.name, color = DorureTheme.colors.text, style = DorureTextStyles.body)
    }
}

@Composable
private fun ActionRow(text: String, tag: String, onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = Spacing.screen)
            .testTag(tag),
        contentAlignment = Alignment.CenterStart
    ) { Text(text, color = DorureTheme.colors.text, style = DorureTextStyles.body) }
}

@Composable
private fun SignOutDialog(pending: UInt?, onCancel: () -> Unit, onConfirm: () -> Unit) {
    val text = when (pending) {
        null -> "Changes that the server does not have yet will be lost."
        0u -> "This device deletes its copy of your tasks. The server keeps them."
        1u -> "The server does not have 1 change yet. It will be lost."
        else -> "The server does not have $pending changes yet. They will be lost."
    }
    ConfirmDialog("Sign out?", text, "Sign out", "sign-out-confirm", onCancel, onConfirm)
}

@Composable
fun ConfirmDialog(
    title: String,
    text: String,
    action: String,
    tag: String,
    onCancel: () -> Unit,
    onConfirm: () -> Unit
) {
    AlertDialog(
        onDismissRequest = onCancel,
        // A dialog is a window of its own, so the flag of the app does not reach it.
        modifier = Modifier.semantics { testTagsAsResourceId = true },
        title = { Text(title) },
        text = { Text(text) },
        confirmButton = { TextButton(onConfirm, Modifier.testTag(tag)) { Text(action) } },
        dismissButton = { TextButton(onCancel) { Text("Cancel") } }
    )
}
