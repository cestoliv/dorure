package fr.chevro.dorure

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.design.thirdPartyLicences

/** Lazy, because the text is long and a single view of it takes seconds. */
private val paragraphs by lazy { thirdPartyLicences.trim().split("\n\n") }

@Composable
fun LicencesScreen() {
    SelectionContainer(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.testTag("licences-text"),
            contentPadding = PaddingValues(Spacing.screen),
            verticalArrangement = Arrangement.spacedBy(Spacing.lg)
        ) {
            items(paragraphs) {
                Text(it, color = DorureTheme.colors.text, style = DorureTextStyles.body)
            }
        }
    }
}
