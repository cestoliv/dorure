package fr.chevro.dorure

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import fr.chevro.dorure.core.Priority
import fr.chevro.dorure.core.QuickAdd
import fr.chevro.dorure.core.QuickAddContext
import fr.chevro.dorure.core.parseQuickAdd
import fr.chevro.dorure.design.DorureIcon
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.Emoji
import fr.chevro.dorure.design.PhosphorIcon
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.design.SwatchColor
import fr.chevro.dorure.design.color

/**
 * Shows that the Rust core and the design system work. The app shell replaces it.
 * iOS has the same texts and identifiers, because one flow tests both.
 */
@Composable
fun SmokeScreen(onLicences: () -> Unit) {
    val line = remember {
        runCatching {
            parseQuickAdd(
                "Hello Dorure p1",
                QuickAddContext("2026-01-01T09:00", listOf(), listOf(), listOf(), listOf())
            )
        }
    }
    val emoji = remember { Emoji.all.find { it.id == "🚀" } }
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(DorureTheme.colors.background)
            .safeDrawingPadding()
            .padding(Spacing.screen)
            .semantics { testTagsAsResourceId = true },
        verticalArrangement = Arrangement.spacedBy(Spacing.xxl, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        line.fold(
            onSuccess = { Task(it) },
            onFailure = {
                Text("$it", color = DorureTheme.colors.text, style = DorureTextStyles.body)
            }
        )
        Row(
            horizontalArrangement = Arrangement.spacedBy(Spacing.xl),
            verticalAlignment = Alignment.CenterVertically
        ) {
            DorureIcon(
                PhosphorIcon.DeviceMobile,
                contentDescription = "Device",
                modifier = Modifier.testTag("smoke-icon"),
                size = 32.sp,
                tint = SwatchColor.Green.color
            )
            if (emoji != null) {
                Text(
                    emoji.id,
                    modifier = Modifier
                        .testTag("smoke-emoji")
                        .semantics { contentDescription = emoji.label },
                    style = DorureTextStyles.largeTitle
                )
            }
        }
        TextButton(onLicences, Modifier.testTag("smoke-licences")) {
            Text("Licences", style = DorureTextStyles.body)
        }
    }
}

@Composable
private fun Task(line: QuickAdd) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(Spacing.lg),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (line.priority == Priority.P1) {
            val p1 = DorureTheme.colors.p1
            Text(
                "P1",
                modifier = Modifier
                    .drawBehind { drawCircle(p1, style = Stroke(2.dp.toPx())) }
                    .padding(Spacing.sm)
                    .testTag("smoke-priority"),
                color = p1,
                style = DorureTextStyles.chip
            )
        }
        Text(
            line.title,
            modifier = Modifier.testTag("smoke-title"),
            color = DorureTheme.colors.text,
            style = DorureTextStyles.title
        )
    }
}
