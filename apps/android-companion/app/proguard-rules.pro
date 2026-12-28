# Keep kotlinx.serialization models
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt

-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class com.antigravity.mobile.**$$serializer { *; }
-keep,includedescriptorclasses class com.litedesk.core.**$$serializer { *; }
-keepclassmembers class com.litedesk.core.** {
    *** Companion;
}
-keepclasseswithmembers class com.litedesk.core.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keepclassmembers class com.antigravity.mobile.** {
    *** Companion;
}
-keepclasseswithmembers class com.antigravity.mobile.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# Keep ZXing core classes
-keep class com.google.zxing.** { *; }

# Keep @JavascriptInterface methods for LiteDesk WebRTC signaling & gamepad native bridges
-keepattributes JavascriptInterface
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}

# Suppress optional TLS backend warnings from OkHttp
-dontwarn org.conscrypt.**
-dontwarn org.bouncycastle.**
-dontwarn org.openjsse.**
