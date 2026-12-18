package com.example.consumer

import java.io.File
import org.junit.Test

class ConsumerTest {
    @Test
    fun trackerBoundary() {
        File(checkNotNull(System.getenv("OPENTP_CAPTURE"))).writeText(capture())
    }

    @Test
    fun copiedCalls() {
        exerciseSnippets()
    }
}
