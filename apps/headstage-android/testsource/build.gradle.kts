// A tone player for tests on an emulator, in three versions: two allow other
// apps to capture their sound, the third refuses. See tools/check_capture.py.
plugins {
    id("com.android.application")
}

android {
    namespace = "org.openheadstage.testsource"
    compileSdk = 36
    buildToolsVersion = "36.1.0"

    defaultConfig {
        minSdk = 31
        targetSdk = 36
        versionCode = 1
        versionName = "1"
    }
    flavorDimensions += "capture"
    productFlavors {
        create("allow") { applicationId = "org.openheadstage.testsource.allow" }
        create("other") { applicationId = "org.openheadstage.testsource.other" }
        create("refuse") { applicationId = "org.openheadstage.testsource.refuse" }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
