package org.openheadstage.app

// How rooms are named and ordered. No Android objects here, so that tests can
// run it. A room is known by its file name.

import java.util.Locale

/** What the JSON file beside a room says about it. */
data class RoomMeta(
    val name: String? = null,
    val chip: String? = null,
    val subtitle: String? = null,
    val priority: Int? = null,
    val kind: String? = null,
    val width: Float? = null,
    val depth: Float? = null,
    val height: Float? = null,
    /** One of the sizes is an estimate. */
    val approximate: Boolean = false,
    val credit: String? = null,
    /** Where the two speakers stand, in degrees to each side. */
    val angle: Float? = null,
)

private data class Known(val title: String, val kind: String, val place: String, val chip: String? = null)

private const val COLOGNE = "WDR Cologne"
private const val BERLIN = "TU Berlin"
private const val HANNOVER = "LUH Hannover"
private const val SURREY = "the University of Surrey"

private val KNOWN = mapOf(
    "CR7-Tight" to Known("Control Room 7 (Tight)", "control room", COLOGNE, "CR7 Tight"),
    "CR1-Tight" to Known("Control Room 1 (Tight)", "control room", COLOGNE, "CR1 Tight"),
    "Hannover-IML" to Known("Immersive Media Lab", "listening room", HANNOVER, "Hannover"),
    "Surrey-LR" to Known("Listening room", "listening room", SURREY, "Surrey LR"),
    "TU-Studio-Small" to Known("Studio Small", "production studio", BERLIN, "TU Studio"),
    "CR1" to Known("Control Room 1", "control room", COLOGNE, "Room 1"),
    "CR7" to Known("Control Room 7", "control room", COLOGNE, "Room 7"),
    "Auditorium3" to Known("Auditorium 3", "lecture room", BERLIN),
    "Spirit" to Known("Meeting room Spirit", "meeting room", BERLIN),
    "Surrey-classroom" to Known("Classroom", "classroom", SURREY),
    "Surrey-office" to Known("Office", "office", SURREY),
    "Surrey-seminar" to Known("Seminar room", "seminar room", SURREY),
    "Surrey-theatre" to Known("Lecture theatre", "lecture theatre", SURREY),
    "Surrey-classroom-soft" to Known("Classroom, softer", "classroom", SURREY),
    "Surrey-office-soft" to Known("Office, softer", "office", SURREY),
    "Surrey-seminar-soft" to Known("Seminar room, softer", "seminar room", SURREY),
    "WDR-SBS" to Known("Small broadcast studio", "small concert hall", COLOGNE),
)

/** Curated acoustic quality ranking: best reference listening & LF-tightened control rooms first. */
private val TOP_DEFAULT_PRIORITIES = mapOf(
    "CR7-Tight" to 10,
    "CR1-Tight" to 12,
    "Hannover-IML" to 26,
    "Surrey-LR" to 28,
    "TU-Studio-Small" to 30,
    "CR1" to 60,
    "CR7" to 62,
)

private val HALL_RANK = listOf(
    "Surrey-office",
    "Surrey-office-soft",
    "Spirit",
    "Surrey-classroom",
    "Surrey-classroom-soft",
    "Surrey-theatre",
    "Auditorium3",
    "Surrey-seminar",
    "Surrey-seminar-soft",
    "WDR-SBS",
)

enum class RoomTier { TOP_LISTENING, STUDIOS_AND_CUSTOM, HALLS, SHORTENED }

fun roomTier(file: String, meta: RoomMeta? = null): RoomTier {
    if (shortenedMs(file) != null) return RoomTier.SHORTENED
    val p = priorityKey(file, meta)
    return when {
        p <= 35 -> RoomTier.TOP_LISTENING
        p < 700 -> RoomTier.STUDIOS_AND_CUSTOM
        p < 900 -> RoomTier.HALLS
        else -> RoomTier.SHORTENED
    }
}

private val SHORTENED = Regex("""(.+)-(\d+)ms""")

/** The two studios with a button of their own, and the room of a first start. */
const val ROOM_1 = "CR1.wav"
const val ROOM_7 = "CR7.wav"
const val COMPUTED_ROOM_ID = "__computed_studio__"

private fun stem(file: String) = file.substringBeforeLast('.')

/** The length of a shortened copy, or null for a full room. */
fun shortenedMs(file: String): Int? = SHORTENED.matchEntire(stem(file))?.groupValues?.get(2)?.toInt()

private fun base(file: String) = SHORTENED.matchEntire(stem(file))?.groupValues?.get(1) ?: stem(file)

fun roomTitle(file: String, meta: RoomMeta? = null): String =
    meta?.name ?: KNOWN[base(file)]?.title ?: stem(file)

/** Compact label for the two front-screen quick buttons. */
fun roomChipLabel(file: String, meta: RoomMeta? = null): String =
    meta?.chip ?: KNOWN[base(file)]?.chip ?: roomTitle(file, meta).take(11)

/** "Full length, measured at WDR Cologne", or without "measured at" where room is short. */
fun roomSubtitle(file: String, brief: Boolean = false, meta: RoomMeta? = null): String {
    meta?.subtitle?.let { return it }
    val known = KNOWN[base(file)]
    val place = known?.place
    val length = shortenedMs(file)?.let { "Shortened to $it ms" }
    if (place == null) return length ?: meta?.kind?.replaceFirstChar { it.uppercase() } ?: "Your own room file"
    val s = stem(file)
    val which = when {
        length != null -> length
        s.endsWith("-Tight") -> "Tight LF group-delay"
        isSoftened(file) -> "Softened copy"
        else -> "Full length"
    }
    return "$which, " + if (brief) place else "measured at $place"
}

/** For the notification and the measurement report. */
fun roomLabel(file: String): String {
    val ms = shortenedMs(file)
    return when {
        ms != null -> "${roomTitle(file)} $ms ms"
        file == ROOM_1 || file == ROOM_7 -> "${roomTitle(file)} full"
        else -> roomTitle(file)
    }
}

private fun isSoftened(file: String) = stem(file) in KNOWN && stem(file).endsWith("-soft")

/** "Office, 5.0 × 4.0 × 3.0 m", and that a room was changed after the measurement. */
fun roomFacts(file: String, meta: RoomMeta): String =
    (if (isSoftened(file)) "Softened copy. " else "") + "${roomKind(file, meta)}, ${roomSize(meta)}"

fun roomKind(file: String, meta: RoomMeta): String =
    (meta.kind ?: KNOWN[base(file)]?.kind ?: "room file").replaceFirstChar { it.uppercase() }

/** Width, depth and height, as far as they are known. */
fun roomSize(meta: RoomMeta): String {
    fun m(v: Float) = String.format(Locale.US, "%.1f m", v)
    val (w, d, h) = Triple(meta.width, meta.depth, meta.height)
    val text = if (w != null && d != null && h != null) {
        "${m(w).removeSuffix(" m")} × ${m(d).removeSuffix(" m")} × ${m(h)}"
    } else {
        listOfNotNull(w?.let { "${m(it)} wide" }, d?.let { "${m(it)} deep" }, h?.let { "${m(it)} high" }).joinToString()
    }
    return when {
        text.isEmpty() -> "size not known"
        meta.approximate -> "about $text"
        else -> text
    }
}

private fun priorityKey(file: String, meta: RoomMeta? = null): Int {
    if (shortenedMs(file) != null) return 900
    meta?.priority?.let { return it }
    val s = stem(file)
    TOP_DEFAULT_PRIORITIES[s]?.let { return it }
    val hallIdx = HALL_RANK.indexOf(s)
    if (hallIdx >= 0) return 700 + hallIdx
    return 500
}

/** Best reference listening and tight control rooms first; large halls later; shortened copies last. */
fun roomOrder(files: List<String>, metas: Map<String, RoomMeta> = emptyMap()): List<String> = files.sortedWith(
    compareBy<String>(
        { priorityKey(it, metas[it]) },
        { roomTitle(it, metas[it]).lowercase() },
    ).thenByDescending { shortenedMs(it) ?: 0 }.thenBy { it },
)

/** The room to start with: the one chosen before if it is still there, else the #1 highest-priority room (KU100 Listening Room when bundled, else CR7-Tight). */
fun startRoom(chosen: String?, files: List<String>, metas: Map<String, RoomMeta> = emptyMap()): String? = when {
    chosen != null && chosen in files -> chosen
    else -> roomOrder(files, metas).firstOrNull()
}

/** The room before or after this one, round and round. */
fun nextRoom(current: String?, files: List<String>, by: Int): String? {
    if (files.isEmpty()) return null
    val at = files.indexOf(current)
    if (at < 0) return files.first()
    return files[Math.floorMod(at + by, files.size)]
}

/** One person whose ears a room can be heard with: the id the engine knows, and the name shown. */
data class EarChoice(val id: String, val name: String)

fun earRows(text: String): List<EarChoice> =
    text.split('\n').map { it.split('\t') }.filter { it.size == 2 }.map { EarChoice(it[0], it[1]) }

/** After a room could not be read, the one before plays on, with the ears it was read with. */
fun earsAfterFailure(chosen: String?, loaded: String?, fits: Boolean): String? = if (fits) loaded else chosen

/** The choice that is heard: a room that cannot take other ears plays as recorded. */
fun heardEars(chosen: String?, fits: Boolean): String? = chosen.takeIf { fits }

/** At the right of "Heard with" on the main screen. */
fun earsWords(chosen: String?, choices: List<EarChoice>, fits: Boolean): String =
    choices.firstOrNull { it.id == heardEars(chosen, fits) }?.name ?: "Recorded ears"

const val EARS_WHY = "Other people's ears change where sounds seem to come from. " +
    "Pick the one that puts the voice in front of you."

const val EARS_WHOSE = "Ears 1 to 6 are measurements of real people. None of them is a measurement of you."

const val EARS_UNFIT = "This room stays as recorded: the app does not know enough about the head that recorded it."
