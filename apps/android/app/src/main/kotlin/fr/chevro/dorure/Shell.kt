package fr.chevro.dorure

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.sp
import androidx.navigation.NavController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import fr.chevro.dorure.core.TaskFilter
import fr.chevro.dorure.core.TaskPlace
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Spacing

private const val PROJECT = "project/{id}"

private enum class Tab(
    val route: String,
    val label: String,
    val icon: PhosphorIcon,
    val selected: PhosphorIcon
) {
    Inbox("inbox", "Inbox", PhosphorIcon.Tray, PhosphorIcon.TrayFill),
    Today("today", "Today", PhosphorIcon.CalendarCheck, PhosphorIcon.CalendarCheckFill),
    Upcoming("upcoming", "Upcoming", PhosphorIcon.CalendarDots, PhosphorIcon.CalendarDotsFill),
    Search(
        "search",
        "Search",
        PhosphorIcon.MagnifyingGlass,
        PhosphorIcon.MagnifyingGlassFill
    ),
    Browse("browse", "Browse", PhosphorIcon.SquaresFour, PhosphorIcon.SquaresFourFill)
}

@Composable
fun Shell(account: Account, open: Account.Open) {
    val navigation = rememberNavController()
    val entry by navigation.currentBackStackEntryAsState()
    val route = entry?.destination?.route
    val current = if (route == PROJECT) Tab.Browse else Tab.entries.find { it.route == route }
    val place = when (route) {
        Tab.Inbox.route -> TaskPlace.Inbox
        Tab.Today.route -> TaskPlace.Today
        Tab.Upcoming.route -> TaskPlace.Upcoming
        PROJECT -> TaskPlace.Project(entry?.arguments?.getString("id").orEmpty())
        else -> null
    }
    val today = today()
    val counts by read(account, open, today) {
        if (workspaces().isEmpty()) {
            null
        } else {
            taskList(TaskPlace.Today, TaskFilter.ALL, "$today").counts
        }
    }
    // Each list starts with the wide button.
    var isAddExpanded by remember(route) { mutableStateOf(true) }
    val scroll = remember(route) {
        object : NestedScrollConnection {
            override fun onPostScroll(
                consumed: Offset,
                available: Offset,
                source: NestedScrollSource
            ): Offset {
                if (consumed.y != 0f) isAddExpanded = consumed.y > 0
                return Offset.Zero
            }
        }
    }
    Scaffold(
        bottomBar = {
            // Above the bar and not at the top, so that the rows do not move.
            Column(Modifier.background(DorureTheme.colors.surface)) {
                // First, because "offline" promises that the changes are safe.
                if (account.isBroken) {
                    Banner(
                        "Dorure cannot save on this device. Check its free space.",
                        "storage-banner",
                        isLast = current == null
                    )
                } else if (account.isOffline) {
                    Banner(
                        "Offline. Your changes stay on this device.",
                        "offline-banner",
                        isLast = current == null
                    )
                }
                // A task and the licences fill the screen.
                if (current != null) Tabs(current, counts?.waiting ?: 0u, navigation)
            }
        },
        contentWindowInsets = WindowInsets.safeDrawing
    ) { padding ->
        Box(
            Modifier
                .padding(padding)
                .consumeWindowInsets(padding)
                .imePadding()
        ) {
            // Back goes to Today first, and then out of the app.
            NavHost(
                navigation,
                startDestination = Tab.Today.route,
                modifier = Modifier.nestedScroll(scroll)
            ) {
                val onTask = { id: String ->
                    navigation.navigate("task/$id") { launchSingleTop = true }
                }
                composable(Tab.Inbox.route) {
                    TaskListScreen(account, open, TaskPlace.Inbox, onTask)
                }
                composable(Tab.Today.route) {
                    TaskListScreen(account, open, TaskPlace.Today, onTask)
                }
                composable(Tab.Upcoming.route) {
                    TaskListScreen(account, open, TaskPlace.Upcoming, onTask)
                }
                composable(Tab.Search.route) { SearchScreen(account, open, onTask) }
                composable(Tab.Browse.route) {
                    BrowseScreen(account, open, {
                        navigation.navigate("project/$it") { launchSingleTop = true }
                    }) {
                        navigation.navigate("licences") { launchSingleTop = true }
                    }
                }
                composable(PROJECT) {
                    val id = it.arguments?.getString("id").orEmpty()
                    TaskListScreen(account, open, TaskPlace.Project(id), onTask)
                }
                composable("task/{id}") {
                    TaskScreen(account, open, it.arguments?.getString("id").orEmpty())
                }
                composable("licences") { LicencesScreen() }
            }
            // Scaffold puts a message above the add button. Here the button is above the message.
            Column(Modifier.align(Alignment.BottomEnd), horizontalAlignment = Alignment.End) {
                // Before the first pull, there is no workspace for a task.
                if (place != null && counts != null) {
                    Box(Modifier.padding(Spacing.xl)) { AddButton(account, place, isAddExpanded) }
                }
                SnackbarHost(account.snackbars) { Message(it) }
            }
        }
    }
}

@Composable
private fun Tabs(current: Tab, waiting: UInt, navigation: NavController) {
    // Five labels have no room for more, and Android also limits the text of its own bars.
    val density = LocalDensity.current
    val limited = Density(density.density, density.fontScale.coerceAtMost(1.3f))
    CompositionLocalProvider(LocalDensity provides limited) {
        NavigationBar(containerColor = DorureTheme.colors.surface) {
            for (tab in Tab.entries) {
                val isSelected = tab == current
                NavigationBarItem(
                    selected = isSelected,
                    onClick = {
                        if (isSelected) {
                            // From a project back to the tab itself.
                            navigation.popBackStack(tab.route, inclusive = false)
                        } else {
                            navigation.navigate(tab.route) {
                                popUpTo(Tab.Today.route) { saveState = true }
                                launchSingleTop = true
                                restoreState = true
                            }
                        }
                    },
                    icon = {
                        BadgedBox({ if (tab == Tab.Today && waiting > 0u) WaitingBadge(waiting) }) {
                            DorureIcon(
                                if (isSelected) tab.selected else tab.icon,
                                null,
                                size = 22.sp
                            )
                        }
                    },
                    modifier = Modifier.testTag("tab-${tab.route}"),
                    label = { Text(tab.label, maxLines = 1) }
                )
            }
        }
    }
}

@Composable
private fun WaitingBadge(count: UInt) {
    Badge(Modifier.clearAndSetSemantics { contentDescription = "$count waiting for you" }) {
        Text("$count", style = LocalTextStyle.current.tabular)
    }
}

@Composable
private fun Message(data: SnackbarData) {
    Snackbar(
        Modifier
            .padding(start = Spacing.lg, end = Spacing.lg, bottom = Spacing.lg)
            .testTag("toast"),
        action = data.visuals.actionLabel?.let { label ->
            {
                TextButton(data::performAction, Modifier.testTag("undo")) {
                    Text(label, color = DorureTheme.colors.inverseAccent)
                }
            }
        }
    ) { Text(data.visuals.message, style = DorureTextStyles.callout) }
}

@Composable
private fun Banner(text: String, tag: String, isLast: Boolean) {
    val horizontal = WindowInsetsSides.Horizontal
    val sides = if (isLast) horizontal + WindowInsetsSides.Bottom else horizontal
    Row(
        Modifier
            .fillMaxWidth()
            .background(DorureTheme.colors.inverse)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(sides))
            .padding(horizontal = Spacing.screen, vertical = Spacing.md)
            .testTag(tag)
            .semantics { liveRegion = LiveRegionMode.Polite }
    ) {
        Text(
            text,
            color = DorureTheme.colors.onInverse,
            style = DorureTextStyles.subhead
        )
    }
}
