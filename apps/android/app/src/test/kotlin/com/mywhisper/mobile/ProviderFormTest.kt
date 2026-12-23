package com.mywhisper.mobile

import org.junit.Assert.assertEquals
import org.junit.Test

class ProviderFormTest {
    @Test
    fun suggestedModelFollowsTheProviderButATypedOneStays() {
        val job = ProviderJob.SPEECH
        assertEquals("whisper-1", job.modelAfterChange("", "Cloud", "OpenAI"))
        assertEquals("nova-3", job.modelAfterChange("whisper-1", "Cloud", "Deepgram"))
        assertEquals("my-model", job.modelAfterChange("my-model", "Cloud", "Deepgram"))
        // A cloud suggestion makes no sense on the user's own server.
        assertEquals("", job.modelAfterChange("whisper-1", job.serverKind, "OpenAI"))
    }

    @Test
    fun automaticNameTellsProvidersApart() {
        assertEquals("Groq", ProviderJob.SPEECH.autoName("Cloud", "Groq"))
        assertEquals("Server", ProviderJob.SPEECH.autoName("SelfHosted", "Groq"))
        assertEquals("Ollama", ProviderJob.CLEANUP.autoName("Ollama", "Groq"))
    }
}
