package org.openheadstage.app

// The rows of the headphone correction and what the screen says about them. No
// Android objects here, so that tests can run it.

import java.util.Locale
import kotlin.math.abs
import kotlin.math.pow
import kotlin.math.roundToInt

/** One measurement of a headphone, as the search gives it. */
data class Found(
    val path: String,
    val name: String,
    val form: String,
    val measurer: String,
    val rig: String,
    /** Turns true when it has been downloaded while it is listed. */
    var here: Boolean,
)

data class EqTarget(
    /** Empty for AutoEq's own. */
    val name: String,
    val credit: String,
    val licence: String,
    val imported: Boolean,
    val chosen: Boolean,
    /** Why it does not fit the picked headphone; empty when it does. */
    val warning: String,
) {
    val terms get() = "Licence: " + if (imported) "not known, because the target came from your own file" else licence
}

data class EqState(
    /** Empty when no headphone is chosen. */
    val path: String = "",
    val name: String = "",
    val form: String = "",
    val measurer: String = "",
    val rig: String = "",
    val target: String = "",
    val corrected: Boolean = false,
    val levelDb: Float = 0f,
    val bytes: Long = 0,
    /** How many headphones can be searched. */
    val listed: Int = 0,
    val measured: Boolean = true,
    val note: String = "",
    /** Whether there is a correction to hear, or to compare. */
    val plays: Boolean = false,
    /** Where the sliders are, in steps of half a dB. */
    val bass: Int = 0,
    val treble: Int = 0,
    /** Only in-ear models and targets are listed. */
    val inEar: Boolean = false,
)

/** How many steps of half a dB a slider goes to either side. */
const val TONE_STEPS = 12

private fun toneNumber(steps: Int) = "${abs(steps) / 2}" + if (abs(steps) % 2 == 1) ".5" else ""

/** "+2.5 dB", "−6 dB", "0 dB" */
fun toneWords(steps: Int): String {
    val sign = if (steps > 0) "+" else if (steps < 0) "−" else ""
    return "$sign${toneNumber(steps)} dB"
}

/** The same for TalkBack, which may leave a sign out. */
fun toneSpoken(steps: Int): String {
    if (steps == 0) return "0 decibels"
    val sign = if (steps > 0) "plus" else "minus"
    return "$sign ${toneNumber(steps)} " + if (abs(steps) == 2) "decibel" else "decibels"
}

private fun rows(text: String, fields: Int) =
    text.split('\n').filter { it.isNotEmpty() }.map { it.split('\t') }.filter { it.size >= fields }

fun foundRows(text: String): List<Found> = rows(text, 6).map { Found(it[0], it[1], it[2], it[3], it[4], it[5] == "1") }

fun targetRows(text: String): List<EqTarget> =
    rows(text, 6).map { EqTarget(it[0], it[1], it[2], it[3] == "1", it[4] == "1", it[5]) }

fun stateRow(text: String): EqState {
    val f = rows(text, 16).firstOrNull() ?: return EqState()
    return EqState(
        path = f[0],
        name = f[1],
        form = f[2],
        measurer = f[3],
        rig = f[4],
        target = f[5],
        corrected = f[6] == "1",
        levelDb = f[7].toFloatOrNull() ?: 0f,
        bytes = f[8].toLongOrNull() ?: 0,
        listed = f[9].toIntOrNull() ?: 0,
        measured = f[10] == "1",
        note = f[11],
        plays = f[12] == "1",
        bass = f[13].toIntOrNull() ?: 0,
        treble = f[14].toIntOrNull() ?: 0,
        inEar = f[15] == "1",
    )
}

/** At the right of "Headphones" on the main screen. `plays` is whether there is a correction to hear. */
fun headphonesWords(state: EqState, plays: Boolean, downloading: Boolean): String = when {
    downloading -> "Downloading"
    state.path.isEmpty() -> "No correction"
    !plays || !state.corrected -> "${state.name}, not corrected"
    else -> state.name
}

/** "Over-ear, measured by oratory1990 on GRAS 45" */
fun measuredLine(form: String, measurer: String, rig: String): String =
    "${form.replaceFirstChar { it.uppercase() }}, measured by $measurer on $rig"

fun levelWords(db: Float): String {
    if (abs(db) < 0.05f) return "Both equally loud, and as loud as with no correction."
    val how = if (db < 0) "quieter" else "louder"
    return "Both equally loud. Everything is %.1f dB %s than with no correction.".format(Locale.US, abs(db), how)
}

fun sizeWords(bytes: Long): String =
    if (bytes < 1_000_000) "${(bytes + 999) / 1000} kB" else "%.1f MB".format(Locale.US, bytes / 1e6)

/** The frequency of point `i` of `n` points evenly spaced from 20 Hz to 20 kHz on a logarithmic scale. */
fun curveHz(i: Int, n: Int): Float = 20f * 1000f.pow(i / (n - 1f))

/** The curve in words, for TalkBack. */
fun curveWords(curve: FloatArray): String {
    if (curve.size < 2) return ""
    if (curve.all { abs(it) < 0.05f }) return "A flat line: nothing is added or taken away."
    fun at(i: Int): String {
        val hz = curveHz(i, curve.size)
        val where = if (hz < 1000) "${hz.roundToInt()} hertz" else "%.1f kilohertz".format(Locale.US, hz / 1000).replace(".0 ", " ")
        return "%.0f decibels at %s".format(Locale.US, abs(curve[i]), where)
    }
    val most = curve.indices.maxByOrNull { curve[it] }!!
    val least = curve.indices.minByOrNull { curve[it] }!!
    return "Curve of what changes from 20 hertz to 20 kilohertz. " +
        "Most added: ${at(most)}. Most taken away: ${at(least)}."
}

/** What a target file can have been measured on: what the screen says, and what the library reads. */
val RIGS = listOf(
    "GRAS 45" to "gras-45",
    "GRAS 43AG-7" to "gras-43ag-7",
    "711 coupler" to "iec-711",
    "GRAS RA0045" to "gras-ra0045",
    "Bruel & Kjaer 5128" to "bk-5128",
    "Bruel & Kjaer 4620" to "bk-4620",
    "HMS II.3" to "hms-ii3",
    "EARS + 711" to "ears-711",
    "I do not know" to "unknown",
)

val FORMS = listOf("Over-ear" to "over-ear", "In-ear" to "in-ear", "Earbud" to "earbud")

/** The name of a new target: the file's name without its ending, short enough to show. */
fun targetName(file: String): String =
    file.substringBeforeLast('.').map { if (it.isISOControl()) ' ' else it }.joinToString("").take(60).trim()
        .ifEmpty { "My target" }

/** Every request gets a number. Only the answer to the newest one counts. */
class Newest {
    private var last = 0
    fun next(): Int = ++last
    fun isNewest(turn: Int): Boolean = turn == last
}

/** "Bass +4 dB, treble −1 dB" for the main screen, or null when both sliders are at 0. */
fun toneSign(bass: Int, treble: Int): String? = toneSigns(bass, treble, ::toneWords)

/** The same for TalkBack. */
fun toneSignSpoken(bass: Int, treble: Int): String? = toneSigns(bass, treble, ::toneSpoken)

private fun toneSigns(bass: Int, treble: Int, words: (Int) -> String): String? =
    listOf("bass" to bass, "treble" to treble)
        .filter { it.second != 0 }
        .joinToString { "${it.first} ${words(it.second)}" }
        .replaceFirstChar { it.uppercase() }
        .ifEmpty { null }
