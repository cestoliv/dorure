package fr.chevro.dorure

import fr.chevro.dorure.domain.Project
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Test

class TreeTest {
    private fun project(id: String, parent: String? = null, archived: Instant? = null) = Project(
        id = id,
        workspaceId = "w",
        parentId = parent,
        name = id,
        color = null,
        icon = null,
        position = id,
        archivedAt = archived,
        createdAt = Instant.EPOCH,
        updatedAt = Instant.EPOCH
    )

    @Test
    fun aProjectComesAfterItsParent() {
        val projects = listOf(
            project("a"),
            project("b"),
            project("a2", parent = "a"),
            project("a1x", parent = "a1"),
            project("a1", parent = "a"),
            project("old", archived = Instant.EPOCH),
            project("below old", parent = "old")
        )
        val rows = tree(projects).map { (project, depth) -> project.id to depth }
        assertEquals(listOf("a" to 0, "a2" to 1, "a1" to 1, "a1x" to 2, "b" to 0), rows)
    }
}
