package fr.chevro.dorure.design

import androidx.compose.ui.graphics.vector.PathNode
import androidx.compose.ui.graphics.vector.VectorPath
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DesignTest {
    @Test
    fun `every icon is a vector`() {
        // A few icons of Phosphor pass their own box, by 0.26 at most.
        val box = -0.3f..256.3f
        for (icon in PhosphorIcon.entries) {
            val nodes = (icon.toImageVector().root.single() as VectorPath).pathData
            assertEquals(icon.id, icon.pathData.count(Char::isLetter), nodes.size)
            for (node in nodes) {
                val (x, y) = when (node) {
                    is PathNode.MoveTo -> node.x to node.y
                    is PathNode.LineTo -> node.x to node.y
                    is PathNode.QuadTo -> node.x2 to node.y2
                    is PathNode.CurveTo -> node.x3 to node.y3
                    PathNode.Close -> continue
                    else -> throw AssertionError("${icon.id} has $node")
                }
                assertTrue("${icon.id} goes to $x $y", x in box && y in box)
            }
        }
    }

    @Test
    fun `an unknown icon or colour is null`() {
        assertEquals(PhosphorIcon.DeviceMobile, PhosphorIcon.fromId("device-mobile"))
        assertNull(PhosphorIcon.fromId("nope"))
        assertEquals(SwatchColor.Green, SwatchColor.fromId("green"))
        assertNull(SwatchColor.fromId("nope"))
    }

    @Test
    fun `reads every emoji`() {
        val emoji = Emoji.read()
        assertTrue("${emoji.size}", emoji.size > 1800)
        assertEquals(emoji.size, emoji.distinctBy { it.id }.size)
        assertEquals(Emoji("smileys-emotion", "😀", "grinning face"), emoji.first())
        assertNotNull(emoji.find { it.id == "🚀" })
    }

    @Test
    fun `has the licences`() {
        assertTrue("Copyright (c) 2023 Phosphor Icons" in thirdPartyLicences)
        assertTrue("Copyright (c) 2017-2019 Miles Johnson" in thirdPartyLicences)
        assertTrue("JNA" in thirdPartyLicences)
        assertTrue("Used by reqwest" in thirdPartyLicences)
    }
}
