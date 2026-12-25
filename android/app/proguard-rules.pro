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
-keepclassmembers class com.antigravity.mobile.** {
    *** Companion;
}
-keepclasseswithmembers class com.antigravity.mobile.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# Keep ZXing core classes
-keep class com.google.zxing.** { *; }

# Keep @JavascriptInterface methods for LiteDesk WebRTC native signaling bridge
-keepattributes JavascriptInterface
-keepclassmembers class com.antigravity.mobile.remote.** {
    @android.webkit.JavascriptInterface <methods>;
}

# Suppress optional TLS backend warnings from OkHttp
-dontwarn org.conscrypt.**
-dontwarn org.bouncycastle.**
-dontwarn org.openjsse.**
