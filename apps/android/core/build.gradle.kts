import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.library)
}

/** Builds the Rust core for each ABI and writes its Kotlin API. */
abstract class BuildCore @Inject constructor(private val processes: ExecOperations) :
    DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection

    @get:Input
    abstract val abis: ListProperty<String>

    @get:Input
    abstract val profile: Property<String>

    @get:Input
    abstract val minSdk: Property<String>

    @get:Input
    abstract val ndkVersion: Property<String>

    @get:Internal
    abstract val ndk: DirectoryProperty

    @get:Internal
    abstract val workspace: DirectoryProperty

    @get:OutputDirectory
    abstract val jniLibs: DirectoryProperty

    @get:OutputDirectory
    abstract val kotlin: DirectoryProperty

    @TaskAction
    fun build() {
        val targets = abis.get().map { abi ->
            when (abi) {
                "arm64-v8a" -> "aarch64-linux-android"
                "x86_64" -> "x86_64-linux-android"
                else -> throw GradleException("The core does not support the ABI `$abi`.")
            }
        }
        // An ABI or a type of the last build can be gone.
        val libraries = jniLibs.get().asFile.apply { deleteRecursively() }
        val api = kotlin.get().asFile.apply { deleteRecursively() }

        run(listOf("rustup", "target", "add") + targets)
        run(
            listOf("cargo", "ndk", "-P", minSdk.get(), "-o", libraries.path) +
                abis.get().flatMap { listOf("-t", it) } +
                listOf("rustc", "--locked", "-p", "dorure-core", "--lib") +
                listOf("--crate-type", "cdylib", "--features", "uniffi") +
                listOf("--profile", profile.get())
        )
        // The API is the same for each ABI.
        val library = libraries.resolve("${abis.get().first()}/libdorure_core.so")
        run(
            listOf("cargo", "run", "--locked", "-p", "dorure-core", "--features", "bindgen") +
                listOf("--bin", "uniffi-bindgen", "--", "generate", "--language", "kotlin") +
                listOf("--no-format", "--out-dir", api.path, library.path)
        )
    }

    private fun run(command: List<String>) {
        processes.exec {
            // The generator finds uniffi.toml through the cargo workspace.
            workingDir(workspace)
            environment("ANDROID_NDK_HOME", ndk.get().asFile.path)
            commandLine(command)
        }
    }
}

val repository = rootProject.layout.projectDirectory.dir("../..")

val buildCore = tasks.register<BuildCore>("buildCore") {
    description = "Builds the Rust core and its Kotlin API."
    workspace = repository
    sources.from(
        listOf("Cargo.toml", "Cargo.lock", "rust-toolchain.toml").map(repository::file),
        listOf("core", "domain").flatMap { crate ->
            listOf("src", "Cargo.toml", "uniffi.toml").map { repository.file("crates/$crate/$it") }
        }
    )
    abis = providers.gradleProperty("abis").map { it.split(",") }
    profile = providers.gradleProperty("cargoProfile")
    minSdk = libs.versions.minSdk
    ndkVersion = libs.versions.ndk
    ndk = androidComponents.sdkComponents.ndkDirectory
}

android {
    namespace = "fr.chevro.dorure.core"
    compileSdk = libs.versions.compileSdk.get().toInt()
    ndkVersion = libs.versions.ndk.get()
    defaultConfig {
        minSdk = libs.versions.minSdk.get().toInt()
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        consumerProguardFiles("consumer-rules.pro")
    }
}

androidComponents.onVariants { variant ->
    variant.sources.jniLibs?.addGeneratedSourceDirectory(buildCore, BuildCore::jniLibs)
    variant.sources.kotlin?.addGeneratedSourceDirectory(buildCore, BuildCore::kotlin)
}

dependencies {
    implementation(libs.coroutines.core)
    implementation(libs.jna) { artifact { type = "aar" } }
    androidTestImplementation(libs.test.ext.junit)
    androidTestImplementation(libs.test.runner)
}
