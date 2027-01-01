package fr.chevro.dorure.design

/** The notices of the icons and the emoji. Their licences require that the app shows them. */
val thirdPartyLicences: String by lazy { resource("licences.txt").use { it.readText() } }
