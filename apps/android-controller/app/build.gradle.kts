plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

android {
    namespace = "com.litedesk.mobile"
    compileSdk = 35

    val defaultServerUrl = (project.findProperty("LITEDESK_DEFAULT_SERVER_URL") as String?)
        ?: System.getenv("LITEDESK_DEFAULT_SERVER_URL")
        ?: ""
    val defaultServerToken = (project.findProperty("LITEDESK_DEFAULT_SERVER_TOKEN") as String?)
        ?: System.getenv("LITEDESK_DEFAULT_SERVER_TOKEN")
        ?: ""
    val defaultCertFp = (project.findProperty("LITEDESK_DEFAULT_CERT_FP") as String?)
        ?: System.getenv("LITEDESK_DEFAULT_CERT_FP")
        ?: ""
    val defaultUpdateUrl = (project.findProperty("LITEDESK_DEFAULT_UPDATE_URL") as String?)
        ?: System.getenv("LITEDESK_DEFAULT_UPDATE_URL")
        ?: ""
    fun q(v: String) = "\"" + v.replace("\\", "\\\\").replace("\"", "\\\"") + "\""

    defaultConfig {
        applicationId = "com.litedesk.mobile"
        minSdk = 26
        targetSdk = 35
        versionCode = 5
        versionName = "1.1.3"

        ndk {
            // Focus on mainstream 64-bit ARM devices (cuts WebRTC native APK size from ~50MB to ~16MB)
            abiFilters += listOf("arm64-v8a")
        }

        buildConfigField("String", "DEFAULT_SERVER_URL", q(defaultServerUrl))
        buildConfigField("String", "DEFAULT_SERVER_TOKEN", q(defaultServerToken))
        buildConfigField("String", "DEFAULT_CERT_FINGERPRINT", q(defaultCertFp))
        buildConfigField("String", "DEFAULT_UPDATE_URL", q(defaultUpdateUrl))

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        vectorDrawables {
            useSupportLibrary = true
        }
    }

    val keystorePath = (project.findProperty("LITEDESK_KEYSTORE_PATH") as String?)
        ?: System.getenv("LITEDESK_KEYSTORE_PATH")
        ?: "keystore/litedesk-release.jks"
    val keystoreFile = rootProject.file(keystorePath)
    val storePasswordVal = (project.findProperty("LITEDESK_STORE_PASSWORD") as String?)
        ?: System.getenv("LITEDESK_STORE_PASSWORD")
    val keyAliasVal = (project.findProperty("LITEDESK_KEY_ALIAS") as String?)
        ?: System.getenv("LITEDESK_KEY_ALIAS")
    val keyPasswordVal = (project.findProperty("LITEDESK_KEY_PASSWORD") as String?)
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
            excludes += "/META-INF/versions/9/OSGI-INF/MANIFEST.MF"
        }
    }
}

dependencies {
    implementation(project(":remote-core"))
    implementation(project(":invite"))
    implementation(project(":webview-bridge"))
    implementation(project(":gamepad"))
    implementation(project(":updater"))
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

    // WebViewAssetLoader for embedded LiteDesk controller WebView
    implementation("androidx.webkit:webkit:1.12.1")

    // Persistence, Serialization & OkHttp WSS with SHA-256 cert pinning
    implementation("androidx.datastore:datastore-preferences:1.1.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.7.3")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")

    // Native WebRTC Android SDK (MediaProjection ScreenCapturerAndroid + H.264 HW encode + DataChannels)
    implementation("io.github.webrtc-sdk:android:150.7871.10")

    // RFC 9106 Argon2id PHC hashing compatible with LiteDesk Rust signaling server
    implementation("org.bouncycastle:bcprov-jdk18on:1.78.1")

    // Offline QR Scanner & QR Generator (CameraX + ZXing, zero GMS dependency)
    val cameraXVersion = "1.3.4"
    implementation("androidx.camera:camera-core:$cameraXVersion")
    implementation("androidx.camera:camera-camera2:$cameraXVersion")
    implementation("androidx.camera:camera-lifecycle:$cameraXVersion")
    implementation("androidx.camera:camera-view:$cameraXVersion")
    implementation("com.google.zxing:core:3.5.3")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.8.1")

    debugImplementation("androidx.compose.ui:ui-tooling")
}
