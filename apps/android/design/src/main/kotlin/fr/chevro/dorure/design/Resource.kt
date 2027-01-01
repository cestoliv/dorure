package fr.chevro.dorure.design

import java.io.BufferedReader

/** R8 can move a class to another package, so the path is absolute. */
internal fun resource(name: String): BufferedReader {
    val file = Emoji::class.java.getResourceAsStream("/fr/chevro/dorure/design/$name")
    return checkNotNull(file) { "the app has no $name" }.bufferedReader()
}
