package org.openheadstage.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RoomsTest {
    private val bundled = listOf(
        "Auditorium3.wav", "CR1-100ms.wav", "CR1.wav", "CR7-100ms.wav", "CR7-50ms.wav", "CR7.wav", "Spirit.wav",
        "Surrey-LR.wav", "Surrey-classroom.wav", "Surrey-office.wav", "Surrey-seminar.wav", "Surrey-theatre.wav",
        "WDR-SBS.wav",
    )

    @Test
    fun namesAreInPlainWords() {
        assertEquals("Control Room 1", roomTitle("CR1.wav"))
        assertEquals("Control Room 7", roomTitle("CR7-50ms.wav"))
        assertEquals("Immersive Media Lab", roomTitle("Hannover-IML.wav"))
        assertEquals("Studio Small", roomTitle("TU-Studio-Small.wav"))
        assertEquals("Listening room", roomTitle("Surrey-LR.wav"))
        assertEquals("My hall", roomTitle("My hall.wav"))
    }

    @Test
    fun theLineUnderTheNameSaysLengthAndPlace() {
        assertEquals("Full length, measured at WDR Cologne", roomSubtitle("CR1.wav"))
        assertEquals("Full length, WDR Cologne", roomSubtitle("CR1.wav", brief = true))
        assertEquals("Full length, measured at LUH Hannover", roomSubtitle("Hannover-IML.wav"))
        assertEquals("Full length, measured at TU Berlin", roomSubtitle("TU-Studio-Small.wav"))
        assertEquals("Shortened to 100 ms, measured at WDR Cologne", roomSubtitle("CR7-100ms.wav"))
        assertEquals("Your own room file", roomSubtitle("My hall.wav"))
        assertEquals("Shortened to 80 ms", roomSubtitle("My hall-80ms.wav"))
    }

    @Test
    fun theNotificationNamesTheLength() {
        assertEquals("Control Room 1 full", roomLabel("CR1.wav"))
        assertEquals("Control Room 7 50 ms", roomLabel("CR7-50ms.wav"))
        assertEquals("Office", roomLabel("Surrey-office.wav"))
    }

    @Test
    fun kindAndSizeAsFarAsKnown() {
        assertEquals("Control room", roomKind("CR1.wav", RoomMeta()))
        assertEquals("Concert hall", roomKind("WDR-SBS.wav", RoomMeta(kind = "concert hall")))
        assertEquals("Room file", roomKind("x.wav", RoomMeta()))
        assertEquals("7.0 × 5.5 × 3.0 m", roomSize(RoomMeta(width = 7f, depth = 5.5f, height = 3f)))
        assertEquals("about 7.0 m wide, 3.0 m high", roomSize(RoomMeta(width = 7f, height = 3f, approximate = true)))
        assertEquals("size not known", roomSize(RoomMeta(approximate = true)))
    }

    @Test
    fun fullRoomsComeBeforeShortenedOnes() {
        val order = roomOrder(bundled)
        assertEquals(listOf("Surrey-LR.wav", "CR1.wav", "CR7.wav"), order.take(3))
        assertEquals(listOf("CR1-100ms.wav", "CR7-100ms.wav", "CR7-50ms.wav"), order.takeLast(3))
        val metas = mapOf("CustomRef.wav" to RoomMeta(name = "Reference Lab", priority = 14))
        val extended = roomOrder(bundled + listOf("CustomRef.wav", "CR7-Tight.wav"), metas)
        assertEquals(listOf("CR7-Tight.wav", "CustomRef.wav", "Surrey-LR.wav"), extended.take(3))
        assertEquals(bundled.toSet(), order.toSet())
        assertEquals(bundled.size, order.size)
        assertNull(shortenedMs("CR1.wav"))
        assertEquals(50, shortenedMs("CR7-50ms.wav"))
    }

    @Test
    fun firstStartTakesBestAvailableRoomAndAChoiceIsKept() {
        assertEquals("Surrey-LR.wav", startRoom(null, bundled))
        assertEquals("CR7-Tight.wav", startRoom(null, bundled + "CR7-Tight.wav"))
        assertEquals("Spirit.wav", startRoom("Spirit.wav", bundled))
        assertEquals("Surrey-LR.wav", startRoom("gone.wav", bundled))
        assertEquals("CR7.wav", startRoom(null, listOf("Spirit.wav", "CR7.wav")))
        assertNull(startRoom("CR1.wav", emptyList()))
    }

    @Test
    fun theArrowsGoRound() {
        val rooms = listOf("a.wav", "b.wav", "c.wav")
        assertEquals("b.wav", nextRoom("a.wav", rooms, 1))
        assertEquals("c.wav", nextRoom("a.wav", rooms, -1))
        assertEquals("a.wav", nextRoom("c.wav", rooms, 1))
        assertEquals("a.wav", nextRoom(null, rooms, 1))
        assertNull(nextRoom(null, emptyList(), 1))
    }
}
