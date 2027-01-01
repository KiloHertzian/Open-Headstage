pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "headstage-android"
include(":app")
// The tone player that tools/check_capture.py uses on an emulator: built only
// when asked for, with -Ptestsource.
if (providers.gradleProperty("testsource").isPresent) include(":testsource")
