import java.net.URI
import javax.inject.Inject

plugins {
    id("com.android.application")
}

android {
    namespace = "org.openheadstage.app"
    compileSdk = 36
    buildToolsVersion = "36.1.0"
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "org.openheadstage.app"
        minSdk = 29
        targetSdk = 36
        versionCode = 22
        versionName = "0.9.8"
        // Recording for tools/check_capture.py: never in a normal build.
        buildConfigField("boolean", "PROBE", providers.gradleProperty("testsource").isPresent.toString())
        val defaultStream = providers.gradleProperty("headstageStreamUrl").orNull ?: "http://127.0.0.1:47902/stream"
        buildConfigField("String", "DEFAULT_STREAM_URL", "\"${defaultStream.replace("\"", "")}\"")
        val defaultTvStream = providers.gradleProperty("headstageTvStreamUrl").orNull ?: "http://127.0.0.1:39532/stream"
        buildConfigField("String", "DEFAULT_TV_STREAM_URL", "\"${defaultTvStream.replace("\"", "")}\"")
    }
    buildFeatures {
        buildConfig = true
    }
    buildTypes {
        debug {
            // A debuggable app runs its Java code unoptimised, which would
            // inflate the "whole app" processor figure.
            isDebuggable = false
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets {
        getByName("main") {
            kotlin.directories.add("src/publicEdition/kotlin")
        }
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
}

/** Builds the Rust library for both ABIs into a jniLibs folder. Always optimised. */
abstract class CargoBuild : DefaultTask() {
    @get:OutputDirectory
    abstract val libs: DirectoryProperty

    @get:Internal
    abstract val ndk: DirectoryProperty

    @get:Internal
    abstract val manifest: RegularFileProperty

    @get:Internal
    abstract val targetDir: DirectoryProperty

    @get:Inject
    abstract val runner: ExecOperations

    @TaskAction
    fun build() {
        val bin = ndk.get().dir("toolchains/llvm/prebuilt/linux-x86_64/bin").asFile
        val abis = mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android")
        // Keep this machine's folder names out of the library. The last match wins.
        val home = System.getProperty("user.home")
        val cargoHome = System.getenv("CARGO_HOME") ?: "$home/.cargo"
        val repo = manifest.get().asFile.resolve("../../../..").normalize().path
        val flags = listOf("-Clink-arg=-Wl,-z,max-page-size=16384") +
            listOf(home to "~", cargoHome to "cargo", repo to ".").map { (from, to) -> "--remap-path-prefix=$from=$to" }
        for ((abi, target) in abis) {
            val key = target.uppercase().replace('-', '_')
            runner.exec {
                environment("CARGO_TARGET_${key}_LINKER", "$bin/${target}29-clang")
                environment("CARGO_ENCODED_RUSTFLAGS", flags.joinToString("\u001f"))
                commandLine(
                    "cargo", "build", "--release", "--locked", "--lib", "--target", target,
                    "--package", "headstage-android",
                    "--manifest-path", manifest.get().asFile.path,
                    "--target-dir", targetDir.get().asFile.path,
                )
            }
            targetDir.get().file("$target/release/libheadstage_android.so").asFile
                .copyTo(libs.get().file("$abi/libheadstage_android.so").asFile, overwrite = true)
        }
    }
}

/** Puts the room files of a folder outside git into the debug build, with their credits. */
abstract class CopyRooms : DefaultTask() {
    @get:OutputDirectory
    abstract val assets: DirectoryProperty

    @get:Input
    abstract val from: Property<String>

    @get:InputFiles
    abstract val files: ConfigurableFileCollection

    @get:Inject
    abstract val fs: FileSystemOperations

    @TaskAction
    fun copy() {
        if (from.get().isNotEmpty() && files.none { it.name.endsWith(".wav") }) {
            throw GradleException("no .wav room files in ${from.get()}")
        }
        fs.sync {
            from(files)
            into(assets.get().dir("rooms"))
        }
    }
}

abstract class GenerateStreamSecurityConfig : DefaultTask() {
    @get:Input
    abstract val streamUrl: Property<String>

    @get:Input
    abstract val tvStreamUrl: Property<String>

    @get:OutputDirectory
    abstract val resDir: DirectoryProperty

    @TaskAction
    fun generate() {
        val hosts = linkedSetOf("127.0.0.1", "localhost")
        for (group in listOf(streamUrl.get(), tvStreamUrl.get())) {
            for (raw in group.split(',')) {
                runCatching { URI(raw.trim()) }.getOrNull()?.let { uri ->
                    if (uri.scheme.equals("http", ignoreCase = true) && !uri.host.isNullOrBlank()) {
                        hosts.add(uri.host.trim('[', ']'))
                    }
                }
            }
        }
        val xmlFile = resDir.get().file("xml/network_security_config.xml").asFile
        xmlFile.parentFile.mkdirs()
        val domains = hosts.joinToString("\n") { "        <domain includeSubdomains=\"false\">$it</domain>" }
        xmlFile.writeText(
            buildString {
                appendLine("<?xml version=\"1.0\" encoding=\"utf-8\"?>")
                appendLine("<network-security-config>")
                appendLine("    <base-config cleartextTrafficPermitted=\"false\" />")
                appendLine("    <domain-config cleartextTrafficPermitted=\"true\">")
                appendLine(domains)
                appendLine("    </domain-config>")
                appendLine("</network-security-config>")
            },
        )
    }
}

val streamUrlProp = providers.gradleProperty("headstageStreamUrl").getOrElse("http://127.0.0.1:47902/stream")
val tvStreamUrlProp = providers.gradleProperty("headstageTvStreamUrl").getOrElse("http://127.0.0.1:39532/stream")

val generateStreamSecurityConfig = tasks.register<GenerateStreamSecurityConfig>("generateStreamSecurityConfig") {
    streamUrl = streamUrlProp
    tvStreamUrl = tvStreamUrlProp
}

val roomsFolder = providers.gradleProperty("headstageRooms")
    .orElse(providers.environmentVariable("HEADSTAGE_ROOMS"))
    .getOrElse("")

val cargoBuild = tasks.register<CargoBuild>("cargoBuild") {
    ndk = androidComponents.sdkComponents.ndkDirectory
    manifest = rootProject.layout.projectDirectory.file("rust/Cargo.toml")
    targetDir = layout.buildDirectory.dir("cargo")
    // Cargo does its own up-to-date check.
    outputs.upToDateWhen { false }
}

val copyRooms = tasks.register<CopyRooms>("copyRooms") {
    from = roomsFolder
    if (roomsFolder.isNotEmpty()) {
        files.from(fileTree(roomsFolder) { include("*.wav", "*.json", "SOURCES.md") })
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoBuild, CargoBuild::libs)
        variant.sources.res?.addGeneratedSourceDirectory(
            generateStreamSecurityConfig,
            GenerateStreamSecurityConfig::resDir,
        )
        if (variant.buildType == "debug") {
            variant.sources.assets?.addGeneratedSourceDirectory(copyRooms, CopyRooms::assets)
        }
    }
}
