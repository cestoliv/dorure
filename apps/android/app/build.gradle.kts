plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// The version of the whole repository.
val cargo = providers.fileContents(rootProject.layout.projectDirectory.file("../../Cargo.toml"))
val appVersion = Regex("""(?m)^version = "(\d+\.\d+\.\d+)"$""").find(cargo.asText.get())
    ?.groupValues?.get(1)
    ?: throw GradleException("Cargo.toml has no version such as 1.2.3.")

// The key of the releases. Without it, a release build has no signature.
val keystore = providers.environmentVariable("DORURE_KEYSTORE").orNull

android {
    namespace = "fr.chevro.dorure"
    compileSdk = libs.versions.compileSdk.get().toInt()
    ndkVersion = libs.versions.ndk.get()
    defaultConfig {
        applicationId = "fr.chevro.dorure"
        minSdk = libs.versions.minSdk.get().toInt()
        targetSdk = libs.versions.compileSdk.get().toInt()
        // 1.2.3 is 10203, so a minor version and a patch end at 99.
        versionCode = appVersion.split(".").fold(0) { code, part -> code * 100 + part.toInt() }
        versionName = appVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        // JNA brings more ABIs than the core has.
        ndk.abiFilters += providers.gradleProperty("abis").get().split(",")
    }
    buildFeatures.buildConfig = true
    if (keystore != null) {
        signingConfigs.create("release") {
            storeFile = file(keystore)
            storePassword = providers.environmentVariable("DORURE_KEYSTORE_PASSWORD").get()
            keyAlias = "dorure"
            keyPassword = storePassword
        }
    }
    buildTypes {
        debug {
            buildConfigField("boolean", "IS_RELEASED", "false")
        }
        release {
            signingConfig = signingConfigs.findByName("release")
            buildConfigField("boolean", "IS_RELEASED", "${keystore != null}")
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
        }
    }
}

dependencies {
    implementation(project(":core"))
    implementation(project(":design"))
    implementation(libs.activity.compose)
    implementation(libs.coroutines.core)
    implementation(libs.navigation.compose)
    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.test.ext.junit)
    androidTestImplementation(libs.test.runner)
    debugImplementation(platform(libs.compose.bom))
    debugImplementation(libs.compose.ui.test.manifest)
}
