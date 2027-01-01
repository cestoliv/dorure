package fr.chevro.dorure

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.Spacing
import fr.chevro.dorure.design.thirdPartyLicences

@Composable
fun LicencesScreen() {
    SelectionContainer(
        Modifier
            .fillMaxSize()
            .background(DorureTheme.colors.background)
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(Spacing.screen)
            .semantics { testTagsAsResourceId = true }
    ) {
        Text(
            thirdPartyLicences,
            modifier = Modifier.testTag("licences-text"),
            color = DorureTheme.colors.text,
            style = DorureTextStyles.body
        )
    }
}
