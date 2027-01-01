package org.openheadstage.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The ear chooser, the softened rooms and the sign for moved sliders. */
class ChooserTest {
    @Test
    fun aSoftenedRoomFollowsItsOriginalAndSaysSo() {
        val files = listOf(
            "Surrey-theatre.wav", "Surrey-office-soft.wav", "Surrey-seminar-soft.wav", "Spirit.wav",
            "Surrey-classroom-soft.wav", "Surrey-office.wav", "Surrey-seminar.wav", "Surrey-classroom.wav",
        )
        val order = roomOrder(files)
        for (room in listOf("classroom", "office", "seminar")) {
            assertEquals(order.indexOf("Surrey-$room.wav") + 1, order.indexOf("Surrey-$room-soft.wav"))
        }
        assertEquals("Classroom, softer", roomTitle("Surrey-classroom-soft.wav"))
        assertEquals("Office, softer", roomTitle("Surrey-office-soft.wav"))
        assertEquals("Seminar room, softer", roomTitle("Surrey-seminar-soft.wav"))
        assertEquals(
            "Softened copy, measured at the University of Surrey",
            roomSubtitle("Surrey-office-soft.wav"),
        )
        assertEquals("Office", roomKind("Surrey-office-soft.wav", RoomMeta()))
        assertEquals("Full length, measured at the University of Surrey", roomSubtitle("Surrey-office.wav"))
    }

    @Test
    fun theListOfRoomsSaysWhichOnesWereChanged() {
        val meta = RoomMeta(width = 5f, depth = 4f, height = 3f)
        assertEquals("Softened copy. Office, 5.0 × 4.0 × 3.0 m", roomFacts("Surrey-office-soft.wav", meta))
        assertEquals("Office, 5.0 × 4.0 × 3.0 m", roomFacts("Surrey-office.wav", meta))
    }

    @Test
    fun aRoomThatCannotBeReadGivesBackTheEarsThatPlay() {
        assertEquals("H6", earsAfterFailure("H18", "H6", fits = true))
        assertNull(earsAfterFailure("H18", null, fits = true))
        // Nothing plays with other ears here, so there is nothing to give back.
        assertEquals("H18", earsAfterFailure("H18", null, fits = false))
    }

    private val ears = earRows("H6\tEars 1\nH18\tEars 2")

    @Test
    fun theEngineNamesTheEars() {
        assertEquals(listOf(EarChoice("H6", "Ears 1"), EarChoice("H18", "Ears 2")), ears)
        assertEquals(emptyList<EarChoice>(), earRows(""))
    }

    @Test
    fun aRoomThatCannotTakeOtherEarsIsHeardAsRecorded() {
        assertEquals("Ears 2", earsWords("H18", ears, fits = true))
        assertEquals("H18", heardEars("H18", fits = true))
        assertEquals("Recorded ears", earsWords("H18", ears, fits = false))
        assertNull(heardEars("H18", fits = false))
        assertEquals("Recorded ears", earsWords(null, ears, fits = true))
        assertEquals("Recorded ears", earsWords("gone", ears, fits = true))
    }

    @Test
    fun theSignIsThereOnlyWhenASliderIsMoved() {
        assertNull(toneSign(0, 0))
        assertNull(toneSignSpoken(0, 0))
        assertEquals("Bass +4 dB", toneSign(8, 0))
        assertEquals("Treble −1.5 dB", toneSign(0, -3))
        assertEquals("Bass −6 dB, treble +0.5 dB", toneSign(-12, 1))
        assertEquals("Bass plus 4 decibels, treble minus 1 decibel", toneSignSpoken(8, -2))
    }
}
