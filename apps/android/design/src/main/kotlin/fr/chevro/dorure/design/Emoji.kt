package fr.chevro.dorure.design

import android.graphics.Paint

/**
 * The [group] is that of Unicode, such as `food-drink`. A project stores the [id], which is the
 * emoji itself. The [label] is the English name.
 */
data class Emoji(val group: String, val id: String, val label: String) {
    companion object {
        /**
         * The emoji that this device can draw, in the order of the picker. Android 10 has fewer.
         * The first use reads a file and checks each emoji, so do it off the main thread.
         */
        val all: List<Emoji> by lazy {
            val paint = Paint()
            read().filter { paint.hasGlyph(it.id) }
        }

        internal fun read(): List<Emoji> = resource("emoji.tsv").useLines {
            it.map { line ->
                val (group, id, label) = line.split("\t")
                Emoji(group, id, label)
            }.toList()
        }
    }
}
