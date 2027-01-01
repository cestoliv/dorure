package fr.chevro.dorure.design

/** The notices of all that the apps contain. A blank line separates two paragraphs. */
val thirdPartyLicences: String by lazy { resource("licences.txt").use { it.readText() } }
