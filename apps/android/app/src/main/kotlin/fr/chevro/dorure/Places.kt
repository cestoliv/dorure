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
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import fr.chevro.dorure.core.Client
import fr.chevro.dorure.core.CoreException
import fr.chevro.dorure.core.TaskRow
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.design.color
import fr.chevro.dorure.domain.Project
import java.time.Duration
import java.time.LocalDate
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** Reads the store again after each change. Null until the first result. */
@Composable
fun <T> read(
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
class Found<T>(val item: T?)

val Found<*>?.isGone get() = this != null && item == null

fun <T> find(query: () -> T): Found<T> = try {
    Found(query())
} catch (_: CoreException.NotFound) {
    Found(null)
}

/** Changes at midnight, and on a return to the app, because a wait stops while the device sleeps. */
@Composable
fun today(): LocalDate {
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
fun Title(text: String, subtitle: String? = null, action: @Composable () -> Unit = {}) {
    // Beside large text, it would leave no room for a long word.
    val isBelow = LocalDensity.current.fontScale > 1.3f
    Row(
        Modifier.padding(horizontal = Spacing.screen, vertical = Spacing.md),
        horizontalArrangement = Arrangement.spacedBy(Spacing.md)
    ) {
        Column(Modifier.weight(1f)) {
            Text(
                text,
                Modifier.semantics { heading() },
                color = DorureTheme.colors.text,
                style = DorureTextStyles.largeTitle
            )
            if (subtitle != null) {
                Text(
                    subtitle,
                    color = DorureTheme.colors.textSecondary,
                    style = DorureTextStyles.callout.tabular
                )
            }
            if (isBelow) action()
        }
        if (!isBelow) action()
    }
}

@Composable
fun Centered(content: @Composable () -> Unit) {
    Box(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(Spacing.screen),
        contentAlignment = Alignment.Center
    ) { content() }
}

@Composable
fun Empty(text: String, tag: String) = Centered { Hint(text, tag) }

@Composable
fun Hint(text: String, tag: String) {
    Text(
        text,
        Modifier.testTag(tag),
        color = DorureTheme.colors.textSecondary,
        textAlign = TextAlign.Center,
        style = DorureTextStyles.body
    )
}

@Composable
fun Spinner() {
    CircularProgressIndicator(
        Modifier
            .testTag("loading")
            .semantics { contentDescription = "Loading your tasks" }
    )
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
        val rows = search(text, 50u).map { it.task }.distinctBy { it.task.id }
            .map { TaskRow(it, 0u, 0u, 0u, 0u, isWaiting = false) }
        Triple(text, rows, look())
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
        val (searched, rows, look) = found ?: return
        when {
            rows.isNotEmpty() -> Results(rows, look, onTask)
            text.isBlank() -> Empty("Find a task by its words.", "search-hint")
            searched == text -> Empty("No task has these words.", "empty-search")
        }
    }
}

@Composable
private fun Results(rows: List<TaskRow>, look: Look, onTask: (String) -> Unit) {
    val today = today()
    LazyColumn(Modifier.fillMaxSize()) {
        items(rows, { it.id }) { row ->
            Box(
                Modifier
                    .clickable { onTask(row.id) }
                    .testTag("task-row-${row.view.task.title}")
            ) { TaskRowContent(row, look, today) }
            HorizontalDivider()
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
    val shown = workspaces ?: return Centered { Spinner() }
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
            .padding(start = Spacing.screen + indent(depth), end = Spacing.screen),
        horizontalArrangement = Arrangement.spacedBy(Spacing.lg),
        verticalAlignment = Alignment.CenterVertically
    ) {
        StoredIcon(project.icon, PhosphorIcon.FolderSimple, swatch(project.color).color, 20.sp)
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
