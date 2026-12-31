// Generated from design/ by `cargo run -p dorure-design`. Do not edit.

package fr.chevro.dorure.design

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Immutable
data class DorureColors(
    val background: Color,
    val backgroundSecondary: Color,
    val text: Color,
    val textSecondary: Color,
    val textTertiary: Color,
    val line: Color,
    val lineStrong: Color,
    val chip: Color,
    val accent: Color,
    val onAccent: Color,
    val accentSoft: Color,
    val ok: Color,
    val okSoft: Color,
    val error: Color,
    val errorSoft: Color,
    val scrim: Color,
    val surface: Color,
    val tile: Color,
    val inverse: Color,
    val onInverse: Color,
    val inverseAccent: Color,
    val p1: Color,
    val p2: Color,
    val p3: Color,
    val p4: Color,
    val statusDraft: Color,
    val statusDraftBorder: Color,
    val statusTodo: Color,
    val statusTodoBackground: Color,
    val statusInProgress: Color,
    val statusInProgressBackground: Color,
    val statusError: Color,
    val statusErrorBackground: Color,
    val statusCancelled: Color,
    val statusCancelledBackground: Color,
    val statusDone: Color,
    val statusDoneBackground: Color,
    val statusWaiting: Color,
    val statusWaitingBackground: Color,
)

val LightColors =
    DorureColors(
        background = Color(0xFFFFFFFF),
        backgroundSecondary = Color(0xFFF2F2F4),
        text = Color(0xFF17171A),
        textSecondary = Color(0xFF5A5A64),
        textTertiary = Color(0xFF8B8B95),
        line = Color(0xFFE5E5E9),
        lineStrong = Color(0xFFD3D3DA),
        chip = Color(0xFFEFEFF2),
        accent = Color(0xFF2F54D8),
        onAccent = Color(0xFFFFFFFF),
        accentSoft = Color(0xFFE7ECFD),
        ok = Color(0xFF1D8048),
        okSoft = Color(0xFFE3F3EA),
        error = Color(0xFFC9362B),
        errorSoft = Color(0xFFFDECEB),
        scrim = Color(0x61141418),
        surface = Color(0xFFF2F2F4),
        tile = Color(0xFFE2E2E7),
        inverse = Color(0xFF2B2B30),
        onInverse = Color(0xFFF0F0F3),
        inverseAccent = Color(0xFFAEBDFF),
        p1 = Color(0xFFD6392E),
        p2 = Color(0xFFD97100),
        p3 = Color(0xFF2F54D8),
        p4 = Color(0xFF8B8B95),
        statusDraft = Color(0xFF5A5A64),
        statusDraftBorder = Color(0xFF8B8B95),
        statusTodo = Color(0xFF5A5A64),
        statusTodoBackground = Color(0xFFEFEFF2),
        statusInProgress = Color(0xFF2F54D8),
        statusInProgressBackground = Color(0xFFE7ECFD),
        statusError = Color(0xFFC9362B),
        statusErrorBackground = Color(0xFFFDECEB),
        statusCancelled = Color(0xFF8B8B95),
        statusCancelledBackground = Color(0xFFEFEFF2),
        statusDone = Color(0xFF1D8048),
        statusDoneBackground = Color(0xFFE3F3EA),
        statusWaiting = Color(0xFFD97100),
        statusWaitingBackground = Color(0x26D97100),
    )

val DarkColors =
    DorureColors(
        background = Color(0xFF151517),
        backgroundSecondary = Color(0xFF0D0D0F),
        text = Color(0xFFEDEDF0),
        textSecondary = Color(0xFFA6A6B0),
        textTertiary = Color(0xFF72727C),
        line = Color(0xFF2A2A30),
        lineStrong = Color(0xFF393940),
        chip = Color(0xFF232327),
        accent = Color(0xFF7D97FF),
        onAccent = Color(0xFF0D1330),
        accentSoft = Color(0xFF1D2547),
        ok = Color(0xFF4FC483),
        okSoft = Color(0xFF14301F),
        error = Color(0xFFFF6A5C),
        errorSoft = Color(0xFF3A1A18),
        scrim = Color(0x8C000000),
        surface = Color(0xFF1C1C1F),
        tile = Color(0xFF2D2D33),
        inverse = Color(0xFFE6E6EA),
        onInverse = Color(0xFF18181B),
        inverseAccent = Color(0xFF2F54D8),
        p1 = Color(0xFFFF6A5C),
        p2 = Color(0xFFFFA23A),
        p3 = Color(0xFF7D97FF),
        p4 = Color(0xFF72727C),
        statusDraft = Color(0xFFA6A6B0),
        statusDraftBorder = Color(0xFF72727C),
        statusTodo = Color(0xFFA6A6B0),
        statusTodoBackground = Color(0xFF232327),
        statusInProgress = Color(0xFF7D97FF),
        statusInProgressBackground = Color(0xFF1D2547),
        statusError = Color(0xFFFF6A5C),
        statusErrorBackground = Color(0xFF3A1A18),
        statusCancelled = Color(0xFF72727C),
        statusCancelledBackground = Color(0xFF232327),
        statusDone = Color(0xFF4FC483),
        statusDoneBackground = Color(0xFF14301F),
        statusWaiting = Color(0xFFFFA23A),
        statusWaitingBackground = Color(0x26FFA23A),
    )

/** The colours that a project can have. A project stores the [id]. */
enum class SwatchColor(val id: String, val light: Color, val dark: Color) {
    Cobalt("cobalt", Color(0xFF2F54D8), Color(0xFF7D97FF)),
    Teal("teal", Color(0xFF1F6F8B), Color(0xFF24A3D0)),
    Green("green", Color(0xFF2F8F6F), Color(0xFF3AD3A0)),
    Pine("pine", Color(0xFF3D7A68), Color(0xFF52B396)),
    Brown("brown", Color(0xFF8A5A2B), Color(0xFFCE8237)),
    Orange("orange", Color(0xFFD97100), Color(0xFFFFA23A)),
    Rust("rust", Color(0xFFC2552D), Color(0xFFFF7939)),
    Red("red", Color(0xFFD6392E), Color(0xFFFF6A5C)),
    Pink("pink", Color(0xFFA8467A), Color(0xFFFE62B5)),
    Purple("purple", Color(0xFF6B4FB3), Color(0xFF9D71FF)),
    Graphite("graphite", Color(0xFF55555F), Color(0xFF7B7B8B)),
    Grey("grey", Color(0xFF8A8A94), Color(0xFFC8C8D8)),
    ;

    companion object {
        private val byId = entries.associateBy { it.id }

        /** Null for an id that a newer client wrote. */
        fun fromId(id: String): SwatchColor? = byId[id]
    }
}

object Spacing {
    val xxs = 2.dp
    val xs = 4.dp
    val sm = 6.dp
    val md = 8.dp
    val lg = 12.dp
    val xl = 16.dp
    val screen = 18.dp
    val xxl = 24.dp
}

object Radius {
    val sm = 6.dp
    val md = 10.dp
    val lg = 12.dp
    val sheet = 18.dp
}

object DorureTextStyles {
    val largeTitle = style(30.sp, 36.sp, 700)
    val title = style(20.sp, 25.sp, 600)
    val body = style(15.sp, 20.sp, 400)
    val bodyStrong = style(15.sp, 20.sp, 600)
    val callout = style(14.sp, 21.sp, 400)
    val subhead = style(13.sp, 18.sp, 600)
    val caption = style(12.sp, 16.sp, 400)
    val chip = style(11.5.sp, 14.sp, 600)
    val tab = style(10.sp, 12.sp, 500)

    private fun style(size: TextUnit, lineHeight: TextUnit, weight: Int) =
        TextStyle(
            fontSize = size,
            lineHeight = lineHeight,
            fontWeight = FontWeight(weight),
            // By default, Compose cuts the height of the first and the last line.
            lineHeightStyle =
                LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
        )
}
