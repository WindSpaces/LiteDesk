pluginManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "AntigravityMobile"
include(":app", ":remote-core", ":invite", ":webview-bridge", ":gamepad", ":updater")
project(":remote-core").projectDir = file("../../android/remote-core")
project(":invite").projectDir = file("../../android/invite")
project(":webview-bridge").projectDir = file("../../android/webview-bridge")
project(":gamepad").projectDir = file("../../android/gamepad")
project(":updater").projectDir = file("../../android/updater")
