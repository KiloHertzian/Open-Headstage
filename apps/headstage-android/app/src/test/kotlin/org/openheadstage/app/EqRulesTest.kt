package org.openheadstage.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class EqRulesTest {
    @Test
    fun resultRows() {
        val rows = foundRows("a/b\tHD 600\tover-ear\toratory1990\tGRAS 45\t1\nc/d\tHD 650\tover-ear\tcrinacle\tEARS + 711\t0\n")
        assertEquals(Found("a/b", "HD 600", "over-ear", "oratory1990", "GRAS 45", true), rows[0])
        assertFalse(rows[1].here)
        assertEquals(emptyList<Found>(), foundRows(""))
        assertEquals(emptyList<Found>(), foundRows("too\tshort"))
    }

    @Test
    fun targetRowsKeepEmptyFields() {
        val rows = targetRows("\t\t\t0\t1\t\nHarman\tHarman Int.\tCC BY 4.0\t0\t0\tFor in-ear headphones")
        assertEquals(EqTarget("", "", "", false, true, ""), rows[0])
        assertEquals("For in-ear headphones", rows[1].warning)
        assertEquals("Licence: CC BY 4.0", rows[1].terms)
        assertEquals("Licence: not known, because the target came from your own file", rows[1].copy(imported = true).terms)
    }

    @Test
    fun stateRowAndNoHeadphone() {
        val state = stateRow("p\tHD 600\tover-ear\toratory1990\tGRAS 45\t\t1\t-3.4\t120000\t8054\t1\t\t1\t5\t-12\t1")
        assertEquals("HD 600", state.name)
        assertEquals("", state.target)
        assertTrue(state.corrected)
        assertEquals(-3.4f, state.levelDb)
        assertEquals(120_000L, state.bytes)
        assertEquals(8054, state.listed)
        assertTrue(state.measured)
        assertEquals(listOf(true, 5, -12, true), listOf(state.plays, state.bass, state.treble, state.inEar))
        val bare = stateRow("\t\t\t\t\t\t1\t0.0\t0\t8054\t0\t\t0\t-1\t0\t1")
        assertEquals("", bare.path)
        assertEquals(listOf(false, -1, 0, true), listOf(bare.plays, bare.bass, bare.treble, bare.inEar))
        assertEquals(EqState(), stateRow(""))
    }

    @Test
    fun wordsOnTheMainScreen() {
        val none = EqState()
        val on = EqState(path = "p", name = "HD 600", corrected = true)
        assertEquals("No correction", headphonesWords(none, plays = false, downloading = false))
        assertEquals("Downloading", headphonesWords(on, plays = true, downloading = true))
        assertEquals("HD 600", headphonesWords(on, plays = true, downloading = false))
        assertEquals("HD 600, not corrected", headphonesWords(on.copy(corrected = false), true, false))
        // Chosen, but its files could not be read.
        assertEquals("HD 600, not corrected", headphonesWords(on, plays = false, downloading = false))
    }

    @Test
    fun wordsInTheSheet() {
        assertEquals("Over-ear, measured by oratory1990 on GRAS 45", measuredLine("over-ear", "oratory1990", "GRAS 45"))
        assertEquals("Both equally loud. Everything is 3.4 dB quieter than with no correction.", levelWords(-3.4f))
        assertEquals("Both equally loud. Everything is 1.0 dB louder than with no correction.", levelWords(1f))
        assertEquals("Both equally loud, and as loud as with no correction.", levelWords(0f))
        assertEquals("1 kB", sizeWords(1))
        assertEquals("120 kB", sizeWords(120_000))
        assertEquals("1.5 MB", sizeWords(1_500_000))
    }

    @Test
    fun curveInWords() {
        assertEquals(20f, curveHz(0, 96), 0.001f)
        assertEquals(20_000f, curveHz(95, 96), 1f)
        val curve = FloatArray(96).also {
            it[0] = 6f
            it[95] = -4f
        }
        assertEquals(
            "Curve of what changes from 20 hertz to 20 kilohertz. " +
                "Most added: 6 decibels at 20 hertz. Most taken away: 4 decibels at 20 kilohertz.",
            curveWords(curve),
        )
        assertEquals("", curveWords(FloatArray(0)))
        assertEquals("A flat line: nothing is added or taken away.", curveWords(FloatArray(96)))
    }

    @Test
    fun sliderValuesOnTheScreenAndSpoken() {
        assertEquals(12, TONE_STEPS)
        assertEquals(listOf("+6 dB", "+2.5 dB", "+0.5 dB", "0 dB", "−0.5 dB", "−6 dB"), listOf(12, 5, 1, 0, -1, -12).map(::toneWords))
        assertEquals(
            listOf("plus 6 decibels", "plus 1 decibel", "0 decibels", "minus 0.5 decibels", "minus 1 decibel", "minus 2.5 decibels"),
            listOf(12, 2, 0, -1, -2, -5).map(::toneSpoken),
        )
    }

    @Test
    fun nameOfAnImportedTarget() {
        assertEquals("My.curve v2", targetName("My.curve v2.csv"))
        assertEquals("My target", targetName(".csv"))
        assertEquals("a b", targetName("a\tb"))
        assertEquals(60, targetName("x".repeat(200)).length)
    }

    @Test
    fun onlyTheNewestAnswerCounts() {
        val asked = Newest()
        val older = asked.next()
        val newer = asked.next()
        assertFalse(asked.isNewest(older))
        assertTrue(asked.isNewest(newer))
    }
}
