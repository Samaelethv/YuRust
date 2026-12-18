import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

// ---------------------------------------------------------------- version (un seul endroit)

val versionProps = Properties().apply {
    rootProject.file("version.properties").inputStream().use { load(it) }
}

// ---------------------------------------------------------------- signature release
// Lue hors du dépôt : %USERPROFILE%\.android-keys\ytmusic-release.properties
// (storeFile, storePassword, keyAlias, keyPassword). Absente : release non signée.

val signingPropsFile = File(System.getProperty("user.home"), ".android-keys/ytmusic-release.properties")
val signingProps: Properties? = signingPropsFile.takeIf { it.isFile }?.let { f ->
    Properties().apply { f.inputStream().use { load(it) } }
}

// ---------------------------------------------------------------- bibliothèque Rust (ytm-mobile)

val ndkVersionUsed = "28.2.13676358"
/** Racine du workspace cargo (`native/`). */
val cargoWorkspace: File = rootProject.projectDir.parentFile
val rustJniLibsDir: File = layout.buildDirectory.dir("rustJniLibs").get().asFile
val uniffiOutDir: File = layout.buildDirectory.dir("generated/uniffi/kotlin").get().asFile

val abiToTriple = mapOf(
    "arm64-v8a" to "aarch64-linux-android",
    "armeabi-v7a" to "armv7-linux-androideabi",
    "x86_64" to "x86_64-linux-android",
    "x86" to "i686-linux-android",
)
val rustAbis: List<String> = (findProperty("ytm.abis") as String? ?: "arm64-v8a,armeabi-v7a,x86_64")
    .split(',').map { it.trim() }.filter { it.isNotEmpty() }
require(rustAbis.isNotEmpty() && rustAbis.all { it in abiToTriple }) {
    "ytm.abis invalide : $rustAbis (attendu : ${abiToTriple.keys})"
}

/** cargo : PATH, sinon ~/.cargo/bin. */
fun cargoExecutable(): String {
    val exe = if (System.getProperty("os.name").lowercase().contains("win")) "cargo.exe" else "cargo"
    val home = File(System.getProperty("user.home"), ".cargo/bin/$exe")
    return if (home.isFile) home.absolutePath else "cargo"
}

fun sdkDir(): File {
    val local = rootProject.file("local.properties")
    if (local.isFile) {
        val p = Properties().apply { local.inputStream().use { load(it) } }
        p.getProperty("sdk.dir")?.let { return File(it) }
    }
    (System.getenv("ANDROID_HOME") ?: System.getenv("ANDROID_SDK_ROOT"))?.let { return File(it) }
    return File(System.getenv("LOCALAPPDATA") ?: "", "Android/Sdk")
}

val rustSources = fileTree(cargoWorkspace) {
    include("Cargo.toml", "Cargo.lock", "core/Cargo.toml", "core/src/**", "mobile/Cargo.toml", "mobile/src/**")
}

val cargoNdkBuild = tasks.register<Exec>("cargoNdkBuild") {
    group = "rust"
    description = "Compile ytm-mobile (cargo ndk) pour $rustAbis dans build/rustJniLibs"
    workingDir = cargoWorkspace
    inputs.files(rustSources)
    inputs.property("abis", rustAbis)
    outputs.dir(rustJniLibsDir)
    val ndkHome = File(sdkDir(), "ndk/$ndkVersionUsed")
    environment("ANDROID_NDK_HOME", ndkHome.absolutePath)
    val args = mutableListOf(cargoExecutable(), "ndk")
    rustAbis.forEach { args += listOf("-t", it) }
    args += listOf("-o", rustJniLibsDir.absolutePath, "build", "-p", "ytm-mobile", "--release")
    commandLine(args)
    val outDir = rustJniLibsDir
    doLast {
        // boa_engine se déclare aussi cdylib : cargo-ndk copie sa .so, inutile ici.
        outDir.walkTopDown().filter { it.name.startsWith("libboa_engine") && it.name.endsWith(".so") }
            .forEach { it.delete() }
    }
}

val uniffiBindgen = tasks.register<Exec>("uniffiBindgen") {
    group = "rust"
    description = "Génère les bindings Kotlin uniffi (package uniffi.ytm_mobile)"
    dependsOn(cargoNdkBuild)
    workingDir = cargoWorkspace
    val lib = File(cargoWorkspace, "target/${abiToTriple.getValue(rustAbis.first())}/release/libytm_mobile.so")
    inputs.files(rustSources)
    inputs.property("abi", rustAbis.first())
    outputs.dir(uniffiOutDir)
    commandLine(
        cargoExecutable(), "run", "-q", "-p", "uniffi-bindgen", "--",
        "generate", "--library", lib.absolutePath,
        "--language", "kotlin", "--no-format", "--out-dir", uniffiOutDir.absolutePath,
    )
}

// ---------------------------------------------------------------- Android

android {
    namespace = "fr.ytmusicnative.app"
    compileSdk = 36
    ndkVersion = ndkVersionUsed

    defaultConfig {
        applicationId = "fr.yurust.app"
        minSdk = 26
        targetSdk = 36
        versionCode = versionProps.getProperty("versionCode").toInt()
        versionName = versionProps.getProperty("versionName")
        ndk { abiFilters += rustAbis }
    }

    signingConfigs {
        if (signingProps != null) {
            create("release") {
                val store = File(signingProps.getProperty("storeFile"))
                storeFile = if (store.isAbsolute) store else File(signingPropsFile.parentFile, store.path)
                storePassword = signingProps.getProperty("storePassword")
                keyAlias = signingProps.getProperty("keyAlias")
                keyPassword = signingProps.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            // R8 désactivé : JNA et les bindings uniffi passent par la réflexion.
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
        }
        debug {
            applicationIdSuffix = ".debug"
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDir(rustJniLibsDir)
            java.srcDir(uniffiOutDir)
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources.excludes += setOf("META-INF/AL2.0", "META-INF/LGPL2.1", "META-INF/*.kotlin_module")
        // .so extraites sur l'appareil : JNA les charge par nom de façon fiable.
        jniLibs.useLegacyPackaging = true
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    lint {
        // Les bindings générés ne sont pas analysés ; pas d'échec de build sur lint.
        abortOnError = false
        checkReleaseBuilds = false
    }
}

kotlin {
    jvmToolchain(17)
}

tasks.named("preBuild") { dependsOn(uniffiBindgen) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.work.runtime)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.webkit)

    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.graphics)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.material3)
    implementation(libs.compose.material.icons.extended)
    debugImplementation(libs.compose.ui.tooling)

    implementation(libs.media3.exoplayer)
    implementation(libs.media3.session)
    implementation(libs.media3.datasource)

    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.coroutines.guava)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.coil.compose)
    implementation(libs.coil.network.okhttp)

    // Bindings uniffi : JNA (version Android, avec libjnidispatch.so).
    implementation("${libs.jna.get().module}:${libs.versions.jna.get()}@aar")

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
}
