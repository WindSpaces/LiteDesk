# Keep WebRTC native JNI bindings intact
-keep class org.webrtc.** { *; }
-dontwarn org.webrtc.**

# Keep JavascriptInterface bridges intact
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}

# Keep Kotlinx Serialization models
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class com.litedesk.mobile.model.**$$serializer { *; }
-keep,includedescriptorclasses class com.litedesk.core.**$$serializer { *; }
-keepclassmembers class com.litedesk.core.** {
    *** Companion;
}
-keepclasseswithmembers class com.litedesk.core.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keepclassmembers class com.litedesk.mobile.model.** {
    *** Companion;
}
-keepclasseswithmembers class com.litedesk.mobile.model.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# Keep BouncyCastle Argon2 classes
-keep class org.bouncycastle.crypto.generators.Argon2BytesGenerator { *; }
-keep class org.bouncycastle.crypto.params.Argon2Parameters** { *; }
-dontwarn org.bouncycastle.**
