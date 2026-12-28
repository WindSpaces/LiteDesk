package com.litedesk.core.updater

import org.junit.Assert.assertEquals
import org.junit.Test

class SharedAppUpdaterClientTest {

    @Test
    fun resolvesUpdateBaseUrlFromExplicitOrSignalingUrl() {
        val client = SharedAppUpdaterClient()
        assertEquals(
            "https://ota.example.com",
            client.resolveUpdateBaseUrl("https://ota.example.com/", "wss://relay.example.com:9443")
        )
        assertEquals(
            "http://relay.example.com:8765",
            client.resolveUpdateBaseUrl("", "wss://relay.example.com:9443")
        )
        assertEquals(
            "http://fallback.example.com:8765",
            client.resolveUpdateBaseUrl("", "", "http://fallback.example.com:8765/")
        )
    }
}
