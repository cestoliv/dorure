package fr.chevro.dorure.design

import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Each call parses the path, so keep the result. [DorureIcon] does it. */
fun PhosphorIcon.toImageVector(): ImageVector = ImageVector.Builder(
    name = id,
    defaultWidth = 24.dp,
    defaultHeight = 24.dp,
    viewportWidth = 256f,
    viewportHeight = 256f
).addPath(addPathNodes(pathData), fill = SolidColor(Color.Black)).build()

/** An icon that grows with the font scale. TalkBack skips it when [contentDescription] is null. */
@Composable
fun DorureIcon(
    icon: PhosphorIcon,
    contentDescription: String?,
    modifier: Modifier = Modifier,
    size: TextUnit = 20.sp,
    tint: Color = LocalContentColor.current
) {
    val side = with(LocalDensity.current) { size.toDp() }
    Icon(remember(icon) { icon.toImageVector() }, contentDescription, modifier.size(side), tint)
}
