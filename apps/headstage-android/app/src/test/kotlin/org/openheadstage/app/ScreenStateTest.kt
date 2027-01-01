package org.openheadstage.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The card for what plays without the room, the Other apps tap, and who silences what. */
class ScreenStateTest {
    private val none = Sessions()

    private fun app(name: String, stage: Stage, sessions: Sessions = none) = Triple(name, stage, sessions)

    @Test
    fun nothingToSayWhileAllGoesThroughTheRoom() {
        assertNull(notice(emptyList()))
        assertNull(notice(listOf(app("Radio", Stage.SOUND), app("Game", Stage.LISTEN))))
    }

    @Test
    fun anAppThatRefusesDimsThePicture() {
        assertEquals(
            Notice(
                "Example app plays without room or EQ",
                "This app opts out of Android playback capture, and Open Headstage respects that setting. Pick Headphones or move Tone for standard Android session EQ, or play unencrypted PCM/WAV from My music or your own Audio server.",
                dimmed = true,
            ),
            notice(listOf(app("Example app", Stage.REFUSES))),
        )
        assertEquals(
            Notice(
                "Headphone EQ active; 3D room skipped for MediaPlayer",
                "This app opts out of Android playback capture. Standard Android session EQ applies here; for full 3D rooms, play local files in My music or stream unencrypted PCM/WAV from your own Audio server.",
                dimmed = true,
            ),
            notice(listOf(app("MediaPlayer", Stage.EQ_ONLY))),
        )
    }

    @Test
    fun thePictureStaysLitWhileAnotherAppGoesThroughTheRoom() {
        val card = notice(listOf(app("Radio", Stage.SOUND), app("Game", Stage.REFUSES), app("Chat", Stage.REFUSES)))!!
        assertEquals("Game and Chat play without room or EQ", card.title)
        assertEquals(false, card.dimmed)
    }

    @Test
    fun anAppThatStoppedDoesNotKeepThePictureLit() {
        val stopped = app("Radio", Stage.SOUND, Sessions(idle = setOf(7)))
        val refusing = app("Game", Stage.REFUSES, Sessions(refused = true))
        assertEquals(true, notice(playingNow(listOf(stopped, refusing)))!!.dimmed)
        val playing = app("Radio", Stage.SOUND, Sessions(started = setOf(7)))
        assertEquals(false, notice(playingNow(listOf(playing, refusing)))!!.dimmed)
    }

    @Test
    fun theScreenTextsNameNoPhoneBrands() {
        val texts = java.io.File("src/main/res/values/strings.xml").readText()
        for (brand in listOf("OnePlus", "Oppo", "Realme", "Samsung", "Xiaomi", "Huawei", "Atmos")) {
            assertTrue(brand, !texts.contains(brand, ignoreCase = true))
        }
    }

    @Test
    fun theOtherReasonsAreSaidToo() {
        assertTrue("equalizer" in notice(listOf(app("Tuner", Stage.LOUD)))!!.body)
        assertTrue("muted" in notice(listOf(app("Radio", Stage.MUTED)))!!.body)
        assertEquals("Game plays without room or EQ", notice(emptyList(), listOf("Game"))!!.title)
        val part = notice(listOf(app("Radio", Stage.SOUND, Sessions(refused = true))))!!
        assertEquals("Part of Radio plays without room or EQ", part.title)
        assertEquals(false, part.dimmed)
    }

    @Test
    fun aSecondTapNeverStartsASecondCapture() {
        assertEquals(OtherAppsTap.ASK, onOtherAppsTap(capturing = false, playing = false))
        assertEquals(OtherAppsTap.ASK, onOtherAppsTap(capturing = false, playing = true))
        assertEquals(OtherAppsTap.RESUME, onOtherAppsTap(capturing = true, playing = false))
        assertEquals(OtherAppsTap.NOTHING, onOtherAppsTap(capturing = true, playing = true))
    }

    /** The phone's effects and the list on disk, which outlive a process. */
    private class Phone {
        var disk = setOf<Int>()
        val silent = mutableSetOf<Int>()

        fun book(refuses: Set<Int> = emptySet()) = SilenceBook(
            load = { disk },
            save = { disk = it },
            silence = { if (it in refuses) false else silent.add(it).let { true } },
            giveBack = { silent.remove(it) },
            free = { silent.remove(it); true },
        )
    }

    @Test
    fun whatIsSilencedIsWrittenDownAndCleared() {
        val phone = Phone()
        val book = phone.book(refuses = setOf(9))
        val run = Any()
        book.claim(run)
        assertEquals(setOf(9), book.keep(run, setOf(7, 9)))
        assertEquals(setOf(7), phone.disk)
        assertEquals(setOf(7), phone.silent)
        book.keep(run, emptySet())
        assertEquals(emptySet<Int>(), phone.disk)
        assertEquals(emptySet<Int>(), phone.silent)
    }

    @Test
    fun aCaptureThatWasReplacedCannotEmptyTheList() {
        val phone = Phone()
        val book = phone.book()
        val old = Any()
        val new = Any()
        book.claim(old)
        book.keep(old, setOf(7))
        book.claim(new)
        book.keep(new, setOf(7))
        // The old one's late release.
        book.keep(old, emptySet())
        assertEquals(setOf(7), phone.disk)
        assertEquals(setOf(7), phone.silent)
    }

    @Test
    fun theNextProcessFreesWhatAKilledOneLeft() {
        val phone = Phone()
        val run = Any()
        phone.book().apply { claim(run); keep(run, setOf(7, 8)) }
        // Killed here: the effects stay on, and so does the list.
        phone.book().freeLeft()
        assertEquals(emptySet<Int>(), phone.silent)
        assertEquals(emptySet<Int>(), phone.disk)
    }

    @Test
    fun aCrashGivesEverythingBackForGood() {
        val phone = Phone()
        val book = phone.book()
        val run = Any()
        book.claim(run)
        book.keep(run, setOf(7))
        book.end()
        book.keep(run, setOf(8))
        assertEquals(emptySet<Int>(), phone.silent)
        assertEquals(emptySet<Int>(), phone.disk)
    }
}
