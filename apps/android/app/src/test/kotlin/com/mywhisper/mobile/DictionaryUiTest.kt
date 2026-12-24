package com.mywhisper.mobile

import org.junit.Assert.assertEquals
import org.junit.Test

class DictionaryUiTest {
    @Test
    fun wordsInDropsPunctuationAndRepeats() {
        assertEquals(listOf("Hola", "Aarón", "it's", "3", "e-mail", "ok"), wordsIn("¡Hola, Aarón! it's 3 (e-mail)…\nok Hola"))
        assertEquals(emptyList<String>(), wordsIn(" … ? "))
    }
}
