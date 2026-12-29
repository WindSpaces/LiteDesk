plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

android {
    namespace = "com.antigravity.mobile"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.antigravity.mobile"
        minSdk = 26
        targetSdk = 35
        versionCode = 24
        versionName = "3.5.4"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        vectorDrawables {
            useSupportLibrary = true
        }
    }

    val keystorePath = (project.findProperty("AGY_KEYSTORE_PATH") as String?)
        ?: System.getenv("AGY_KEYSTORE_PATH")
        ?: (project.findProperty("LITEDESK_KEYSTORE_PATH") as String?)
        ?: System.getenv("LITEDESK_KEYSTORE_PATH")
        ?: "keystore/release.jks"
    val keystoreFile = rootProject.file(keystorePath)
    val storePasswordVal = (project.findProperty("AGY_STORE_PASSWORD") as String?)
        ?: System.getenv("AGY_STORE_PASSWORD")
        ?: (project.findProperty("LITEDESK_STORE_PASSWORD") as String?)
        ?: System.getenv("LITEDESK_STORE_PASSWORD")
    val keyAliasVal = (project.findProperty("AGY_KEY_ALIAS") as String?)
        ?: System.getenv("AGY_KEY_ALIAS")
        ?: (project.findProperty("LITEDESK_KEY_ALIAS") as String?)
        ?: System.getenv("LITEDESK_KEY_ALIAS")
    val keyPasswordVal = (project.findProperty("AGY_KEY_PASSWORD") as String?)
        ?: System.getenv("AGY_KEY_PASSWORD")
        ?: (project.findProperty("LITEDESK_KEY_PASSWORD") as String?)
        ?: System.getenv("LITEDESK_KEY_PASSWORD")
    val hasReleaseSigning = keystoreFile.exists() &&
        !storePasswordVal.isNullOrBlank() &&
        !keyAliasVal.isNullOrBlank() &&
        !keyPasswordVal.isNullOrBlank()

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = keystoreFile
                storePassword = storePasswordVal
                keyAlias = keyAliasVal
                keyPassword = keyPasswordVal
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            versionNameSuffix = "-debug"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

dependencies {
    implementation(project(":remote-core"))
    implementation(project(":invite"))
    implementation(project(":webview-bridge"))
    implementation(project(":gamepad"))
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.6")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.6")
    implementation("androidx.activity:activity-compose:1.9.2")

    implementation(platform("androidx.compose:compose-bom:2024.09.03"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")

    // Chrome Custom Tabs & WebViewAssetLoader (Secure Context for embedded LiteDesk WebRTC)
    implementation("androidx.browser:browser:1.8.0")
    implementation("androidx.webkit:webkit:1.12.1")

    // Persistence, Networking & Serialization
    implementation("androidx.datastore:datastore-preferences:1.1.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.7.3")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")

    // Built-in QR Scanner (100% offline, zero GMS dependency)
    val cameraXVersion = "1.3.4"
    implementation("androidx.camera:camera-core:$cameraXVersion")
    implementation("androidx.camera:camera-camera2:$cameraXVersion")
    implementation("androidx.camera:camera-lifecycle:$cameraXVersion")
    implementation("androidx.camera:camera-view:$cameraXVersion")
    implementation("com.google.zxing:core:3.5.3")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.8.1")

    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}
