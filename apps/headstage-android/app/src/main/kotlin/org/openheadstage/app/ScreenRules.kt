package org.openheadstage.app

// What the screen says. No Android objects here, so that tests can run it.

/** The two looks of the main screen. */
enum class Style(val key: String) {
    STUDIO("studio"),
    ABOVE("above"),
}

/** The look chosen before, else the studio seat. */
fun styleOf(saved: String?): Style = Style.values().firstOrNull { it.key == saved } ?: Style.STUDIO

/** Generic listener-POV studio illustrations available in Studio seat view, with descriptive meta tags. */
enum class StudioScene(
    val key: String,
    val title: String,
    val metaTags: String,
    val description: String,
) {
    MASTERING(
        "mastering",
        "Timber mastering suite",
        "Mastering · 3-way stand monitors · Oak slats & broadband traps · Apache-2.0",
        "Unbranded mastering room with vertical timber diffusion slats, charcoal broadband absorption, and a low-profile analog mastering desk.",
    ),
    LISTENING(
        "listening",
        "Reference listening room",
        "ITU-R BS.1116 lab · 2-way stand monitors · Ash QRD diffuser (no desk) · Apache-2.0",
        "Critical listening room with quadratic-residue wood diffusion, wool floor rug, and freestanding monitors without desk reflections.",
    ),
    NEARFIELD(
        "nearfield",
        "Nearfield project studio",
        "Nearfield · Compact 2-way monitors · Mineral-wool panels · Apache-2.0",
        "Intimate desktop nearfield setup with framed mineral-wool panels and a minimal rotary monitor controller.",
    ),
    WALNUT(
        "walnut",
        "Concrete & walnut control room",
        "Recording control · 3-way walnut mains · Analog console & live window · Apache-2.0",
        "Architectural concrete and walnut control room with VU meter bridge looking through acoustic glass into a wooden live room.",
    ),
    AUTO(
        "auto",
        "Match room kind automatically",
        "Auto-scene · Picks Mastering, Listening Lab, Nearfield, or Control Room by preset",
        "Switches among the four generic Apache-2.0 studio illustrations automatically to match the active room's acoustic category.",
    ),
    CLASSIC(
        "classic",
        "Broadcast console (classic)",
        "Broadcast control · 3-way monitors & large console · CC BY-SA 4.0 adaptation",
        "Classic broadcast studio illustration adapted from the WDR control-room collection (CC BY-SA 4.0).",
    ),
}

fun sceneOf(saved: String?): StudioScene =
    StudioScene.values().firstOrNull { it.key == saved } ?: StudioScene.MASTERING

/** Resolves `AUTO` into one of the concrete studio illustrations based on the room's kind or filename. */
fun resolveStudioScene(chosen: StudioScene, roomFile: String?, roomKind: String?): StudioScene {
    if (chosen != StudioScene.AUTO) return chosen
    val hay = "${roomFile.orEmpty()} ${roomKind.orEmpty()}".lowercase()
    return when {
        roomFile == COMPUTED_ROOM_ID || "office" in hay || "nearfield" in hay || "classroom" in hay || "small" in hay ->
            StudioScene.NEARFIELD
        "listening" in hay || "living" in hay || "lab" in hay || "-lr" in hay ->
            StudioScene.LISTENING
        "studio a" in hay || "studio b" in hay || "studio-a" in hay || "studio-b" in hay || "hall" in hay || "auditorium" in hay || "reflective" in hay ->
            StudioScene.WALNUT
        else -> StudioScene.MASTERING
    }
}

/** Which source button is lit on the main screen. */
enum class ActiveSource { STREAM, MUSIC, APPS, EXT }

/** The two lines beside the play button. */
data class Track(val title: String, val line: String)

private fun state(playing: Boolean, started: Boolean) = when {
    playing -> "Playing"
    started -> "Paused"
    else -> "Ready"
}

/** For the sound of other apps. `names` are the apps that play. */
fun captureTrack(playing: Boolean, names: List<String>) =
    Track("Other apps", if (playing) playingLine(names) else "Paused")

/**
 * For own files. `names` are the chosen files; `started` is whether they have
 * been playing since they were chosen.
 */
fun musicTrack(playing: Boolean, started: Boolean, names: List<String>): Track = when {
    names.isEmpty() -> Track("No files chosen", "Choose files to play")
    names.size == 1 -> Track(names[0], state(playing, started))
    else -> Track(names[0], "and ${names.size - 1} more")
}

fun tuneTrack(playing: Boolean) = Track("Test tune", state(playing, true))

fun streamIdleTrack() = Track("Audio server", "Ready · tap Play or stream icon for setup")

fun streamTrack(playing: Boolean, status: String) =
    Track("Audio server", if (playing) status.ifEmpty { "Connecting…" } else "Paused")

/** Said under the picture: names the generic scene meta tag and notes that it is an illustration. */
fun pictureCaption(room: String?, scene: StudioScene = StudioScene.MASTERING): String {
    val base = if (room == ROOM_1 || room == ROOM_7) {
        "Illustration, not a photo of this studio."
    } else {
        "Illustration, not a photo of this room."
    }
    return "${scene.title} · $base"
}

/** The limiter's work, in seconds of sound. */
fun limiterLines(limiting: Boolean, frames: Long): String = listOf(
    "Peak limiter: " + if (limiting) "turning peaks down now" else "not needed now",
    "Sound it has turned down since the app started: %.1f s".format(java.util.Locale.US, frames / 48_000.0),
).joinToString("\n")
