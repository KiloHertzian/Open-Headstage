package org.openheadstage.app

import org.junit.Assert.assertEquals
import org.junit.Test

class ScreenRulesTest {
    @Test
    fun theStudioSeatIsTheDefaultLook() {
        assertEquals(Style.STUDIO, styleOf(null))
        assertEquals(Style.STUDIO, styleOf("something else"))
        assertEquals(Style.ABOVE, styleOf(Style.ABOVE.key))
    }

    @Test
    fun theLinesBesidePlay() {
        assertEquals(Track("No files chosen", "Choose files to play"), musicTrack(false, false, emptyList()))
        assertEquals(Track("a.flac", "Ready"), musicTrack(false, false, listOf("a.flac")))
        assertEquals(Track("a.flac", "Playing"), musicTrack(true, true, listOf("a.flac")))
        assertEquals(Track("a.flac", "Paused"), musicTrack(false, true, listOf("a.flac")))
        assertEquals(Track("a.flac", "and 2 more"), musicTrack(true, true, listOf("a.flac", "b", "c")))
        assertEquals(Track("Other apps", "Playing: Example app"), captureTrack(true, listOf("Example app")))
        assertEquals(Track("Other apps", "Start the sound in the other app"), captureTrack(true, emptyList()))
        assertEquals(Track("Other apps", "Paused"), captureTrack(false, listOf("Example app")))
        assertEquals(Track("Test tune", "Playing"), tuneTrack(true))
        assertEquals(Track("Audio server", "Ready · tap Play or stream icon for setup"), streamIdleTrack())
        assertEquals(Track("Audio server", "Live · 44.1 kHz stereo"), streamTrack(true, "Live · 44.1 kHz stereo"))
        assertEquals(Track("Audio server", "Paused"), streamTrack(false, "Live · 44.1 kHz stereo"))
        assertEquals(StudioScene.MASTERING, sceneOf(null))
        assertEquals(StudioScene.LISTENING, resolveStudioScene(StudioScene.AUTO, "ASH-Listening-Room.wav", "listening room"))
        assertEquals(StudioScene.NEARFIELD, resolveStudioScene(StudioScene.AUTO, COMPUTED_ROOM_ID, null))
        assertEquals(StudioScene.WALNUT, resolveStudioScene(StudioScene.AUTO, "ASH-Studio-B.wav", "recording studio"))
        assertEquals(StudioScene.MASTERING, resolveStudioScene(StudioScene.AUTO, "CR1.wav", "control room"))
    }

    @Test
    fun thePictureIsNeverCalledAPhoto() {
        assertEquals("Timber mastering suite · Illustration, not a photo of this studio.", pictureCaption("CR7.wav"))
        assertEquals("Reference listening room · Illustration, not a photo of this room.", pictureCaption("Spirit.wav", StudioScene.LISTENING))
        assertEquals("Timber mastering suite · Illustration, not a photo of this room.", pictureCaption(null))
        for (scene in StudioScene.values()) {
            org.junit.Assert.assertTrue(scene.metaTags.isNotBlank())
            org.junit.Assert.assertTrue(scene.description.isNotBlank())
        }
    }

    @Test
    fun theLimiterIsReportedInSeconds() {
        assertEquals(
            "Peak limiter: not needed now\nSound it has turned down since the app started: 0.0 s",
            limiterLines(false, 0),
        )
        assertEquals(
            "Peak limiter: turning peaks down now\nSound it has turned down since the app started: 1.5 s",
            limiterLines(true, 72_000),
        )
    }

    @Test
    fun tablesAndListsBecomeParagraphsWithoutLosingWords() {
        val text = """
            |# Credits
            |
            |A line that
            |carries on, with a [link](https://example.org).
            |
            || Room | Licence |
            ||---|---|
            || `CR1` | CC BY-SA 4.0 |
            |
            |- first
            |  and more
            |- second
        """.trimMargin()
        assertEquals(
            listOf(
                "Credits",
                "A line that carries on, with a link (https://example.org).",
                "CR1\nLicence: CC BY-SA 4.0",
                "• first and more\n• second",
            ),
            markdownParagraphs(text),
        )
    }
}
