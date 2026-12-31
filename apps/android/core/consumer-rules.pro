# JNA finds classes, fields and methods by their name, from Kotlin and from C.
-keep class com.sun.jna.** { *; }
-keep class fr.chevro.dorure.core.** { *; }
-keep class fr.chevro.dorure.domain.** { *; }
# The part of JNA for desktops.
-dontwarn java.awt.**
