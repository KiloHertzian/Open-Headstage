package org.openheadstage.app

// The rules for sound from other apps. No Android objects here, so that tests
// can run them.

import kotlin.math.abs
import kotlin.math.ln
import kotlin.math.pow
import kotlin.math.sqrt

/** One player of any app, as Android's audio dump lists it. */
data class Playback(val uid: Int, val session: Int, val usage: String, val flags: Int, val started: Boolean)

private val PLAYER = Regex(
    """AudioPlaybackConfiguration piid:\d+ .*? u/pid:(\d+)/\d+ state:(\w+) attr:AudioAttributes: usage=(\w+) .*?flags=0x([0-9A-Fa-f]+).*? sessionId:(-?\d+)""",
)

/**
 * The players in the text of `dumpsys audio`, or null if the list is not
 * there. The same text also holds a history of old players: only the list counts.
 */
fun readPlayers(dump: String): List<Playback>? {
    val lines = dump.lineSequence().dropWhile { it.trim() != "players:" }
    if (lines.none()) return null
    return lines.drop(1).takeWhile { "AudioPlaybackConfiguration" in it }.mapNotNull { line ->
        PLAYER.find(line)?.destructured?.let { (uid, state, usage, flags, session) ->
            Playback(uid.toInt(), session.toInt(), usage, flags.toLong(16).toInt(), state == "started")
        }
    }.toList()
}

/**
 * The players over time. Now and then Android's dump comes without the list,
 * mostly when it is asked while a player changes. The last list then counts
 * until a new one arrives, for a few seconds at most.
 */
class PlayerList {
    private var last = emptyList<Playback>()
    private var missingSince: Long? = null

    /** The last dump had no list: ask again soon. */
    val missing get() = missingSince != null

    /** The players, or null if Android refuses the list or it stays away. */
    fun read(dump: String, now: Long): List<Playback>? {
        val players = readPlayers(dump)
        if (players != null) {
            missingSince = null
            last = players
            return players
        }
        val since = missingSince ?: now.also { missingSince = it }
        return if ("Permission Denial" in dump || now - since >= PATIENCE_MS) null else last
    }

    private companion object {
        const val PATIENCE_MS = 3_000L
    }
}

/** Whether it plays, process/app, session, flags, format, channels, rate, type, usage, content, media volume, then what we look for. */
private val TRACK = Regex(
    """^\s+\S.*?\s(yes|no)\s+\d+/\s*\d+\s+(\d+)\s.*?0x[0-9A-Fa-f]+ [0-9A-F]{8} [0-9A-F]{8}\s+\d+\s+\S+\s+\S+\s+\S+\s+\S+\s+(\S+)\s+(\S+)\s+(\S+)""",
)

/**
 * The volumes, 0 to 1, that an app gives the players of each session, from the
 * text of `dumpsys media.audio_flinger`. They are not part of captured sound.
 * Players that stand still count only while none of the session plays.
 */
fun readVolumes(dump: String): Map<Int, List<Float>> {
    val volumes = mutableMapOf<Int, MutableList<Pair<Boolean, Float>>>()
    var list = false
    var headerJustSeen = false
    for (line in dump.lineSequence()) {
        // The log below each list has the same heading, further to the right.
        // Lists of ended outputs start with a dash, which TRACK does not take.
        if ("Client(pid/uid) Session" in line) {
            list = "L dB  R dB  VS dB" in line && !line.startsWith(" ".repeat(20))
            headerJustSeen = list
        } else if (list) {
            val found = TRACK.find(line)
            if (found == null) {
                val trimmed = line.trim()
                // Vendor builds wrap trailing column headers onto a second line (e.g. "Spat Meta Sce Silent Top").
                if (headerJustSeen && trimmed.isNotEmpty() && trimmed.all { it.isLetter() || it == ' ' }) {
                    headerJustSeen = false
                    continue
                }
                list = false
                headerJustSeen = false
                continue
            }
            headerJustSeen = false
            val (active, session, left, right, shaper) = found.destructured
            val db = maxOf(decibels(left), decibels(right)) + decibels(shaper)
            volumes.getOrPut(session.toInt(), ::mutableListOf).add((active == "yes") to 10f.pow(db / 20).coerceAtMost(1f))
        }
    }
    return volumes.mapValues { (_, of) -> (of.filter { it.first }.ifEmpty { of }).map { it.second } }
}

private fun decibels(text: String) = if (text == "-inf") -200f else text.toFloatOrNull() ?: 0f

private const val MUTED = 0.001f

private fun volumesOf(started: Set<Int>, volumes: Map<Int, List<Float>>) = started.flatMap { volumes[it] ?: listOf(1f) }

/**
 * The volume for the captured sound of an app: that of its quietest player,
 * as all of them arrive as one mix.
 */
fun level(started: Set<Int>, volumes: Map<Int, List<Float>>): Float {
    val quietest = volumesOf(started, volumes).minOrNull() ?: 1f
    return if (quietest > MUTED) quietest else 0f
}

/**
 * Whether an app has muted some of its players and not others. The captured
 * mix holds the muted ones at full level, and nothing can take them out again.
 */
fun partlyMuted(started: Set<Int>, volumes: Map<Int, List<Float>>): Boolean {
    val (audible, muted) = volumesOf(started, volumes).partition { it > MUTED }
    return audible.isNotEmpty() && muted.isNotEmpty()
}

/** Our own faded end has left the output buffer after this. */
const val FADE_MS = 150L

/** Kinds of sound that Android lets one app capture from another. */
private val CAPTURABLE = setOf("USAGE_MEDIA", "USAGE_GAME", "USAGE_UNKNOWN")

/** Track flags by which an app keeps its sound from being captured. */
private const val REFUSES = 0x400 or 0x1000

private const val USERS = 100_000

/** What one app plays, by session. */
data class Sessions(
    val started: Set<Int> = emptySet(),
    /** Paused, or not started yet: no sound now, but it may start at any time. */
    val idle: Set<Int> = emptySet(),
    /** Something plays that must not be captured, so it must not be silenced either. */
    val refused: Boolean = false,
)

/** The players of other apps of the same Android user, by app. Never our own. */
fun byApp(players: List<Playback>, ownUid: Int): Map<Int, Sessions> = players
    .filter { it.uid != ownUid && it.uid / USERS == ownUid / USERS && it.usage in CAPTURABLE }
    .groupBy { it.uid }
    .mapValues { (_, of) ->
        val (refused, open) = of.partition { it.flags and REFUSES != 0 }
        // A session that also carries refused sound is left alone. A player that
        // shares one cannot be silenced on its own, as if it had none (0).
        val left = refused.map { it.session }.toSet()
        val started = open.filter { it.started }.map { if (it.session in left) 0 else it.session }.toSet()
        Sessions(
            started = started,
            idle = open.filter { it.session > 0 }.map { it.session }.toSet() - started - left,
            refused = refused.any { it.started },
        )
    }

/** Active session IDs (> 0) of apps that block capture via track flags (`0x400` / `0x1000`). */
fun refusedSessions(players: List<Playback>, ownUid: Int): Map<Int, Set<Int>> = players
    .filter {
        it.uid != ownUid && it.uid / USERS == ownUid / USERS &&
            it.usage in CAPTURABLE && it.started && it.session > 0 && it.flags and REFUSES != 0
    }
    .groupBy { it.uid }
    .mapValues { (_, of) -> of.map { it.session }.toSet() }

/** One 1/3-octave band for Android's session-based `DynamicsProcessing` pre-EQ fallback. */
data class SessionEqBand(val centerHz: Float, val cutoffHz: Float, val gainDb: Float)

/** Preamp and 30-band graphic EQ plan fitted from Open Headstage's 96-point EQ curve. */
data class SessionEqPlan(val preampDb: Float, val bands: List<SessionEqBand>)

private val SESSION_EQ_CENTERS_HZ = floatArrayOf(
    25f, 31.5f, 40f, 50f, 63f, 80f, 100f, 125f, 160f, 200f,
    250f, 315f, 400f, 500f, 630f, 800f, 1000f, 1250f, 1600f, 2000f,
    2500f, 3150f, 4000f, 5000f, 6300f, 8000f, 10000f, 12500f, 16000f, 20000f,
)

/**
 * Fits a 30-band `DynamicsProcessing` EQ plan to the 96-point log-spaced `curve` (20 Hz..20 kHz),
 * or returns `null` when no correction or tone adjustment is active (< 0.05 dB everywhere).
 * Preamp turns everything down by the peak positive boost so `preampDb + gainDb <= 0 dB`.
 */
fun sessionEqPlan(curve: FloatArray): SessionEqPlan? {
    if (curve.size < 2) return null
    var active = false
    for (v in curve) {
        if (v.isFinite() && abs(v) >= 0.05f) {
            active = true
            break
        }
    }
    if (!active) return null
    val span = (curve.size - 1).toFloat()
    val logRange = ln(1000.0).toFloat()
    val bands = SESSION_EQ_CENTERS_HZ.indices.map { k ->
        val center = SESSION_EQ_CENTERS_HZ[k]
        val cutoff = if (k < SESSION_EQ_CENTERS_HZ.lastIndex) {
            sqrt(center * SESSION_EQ_CENTERS_HZ[k + 1])
        } else {
            20_000f
        }
        val pos = (span * ln((center / 20f).toDouble()).toFloat() / logRange).coerceIn(0f, span)
        val i0 = pos.toInt().coerceIn(0, curve.size - 2)
        val frac = pos - i0
        val y0 = if (curve[i0].isFinite()) curve[i0] else 0f
        val y1 = if (curve[i0 + 1].isFinite()) curve[i0 + 1] else 0f
        // Quantize to 0.05 dB so sub-inaudible float jitter does not trigger redundant updates.
        val rawGain = (y0 * (1f - frac) + y1 * frac).coerceIn(-24f, 24f)
        val gain = kotlin.math.round(rawGain * 20f) / 20f
        SessionEqBand(center, cutoff, gain)
    }
    val maxBoost = (bands.maxOfOrNull { it.gainDb } ?: 0f).coerceAtLeast(0f)
    return SessionEqPlan(preampDb = -maxBoost, bands = bands)
}

enum class Stage {
    /** Capturing to find out whether sound arrives. The original is heard. */
    LISTEN,

    /** The original is silenced and the captured sound is heard. */
    SOUND,

    /** The app opts out of room capture, so headphone EQ is applied via Android's standard session equalizer. */
    EQ_ONLY,

    /** The app plays, but only silence arrives. The original is heard. */
    REFUSES,

    /** The original cannot be silenced, so only the original is heard. */
    LOUD,

    /** One of its players is muted, which the captured sound does not know. The original is heard. */
    MUTED,
}

/**
 * Decides for one app which is heard: the original or the captured sound,
 * never both and never neither. Times are in milliseconds.
 */
class AppRule(now: Long) {
    var stage = Stage.LISTEN
        private set

    /** Last time that sound arrived, or that none was to be expected. */
    private var since = now
    private var active = now
    private var loudWith: Set<Int>? = null
    private var soundAt = Long.MIN_VALUE / 2

    /** `heardAt` is when sound other than digital silence last arrived. */
    fun step(now: Long, sessions: Sessions, heardAt: Long, partlyMuted: Boolean = false): Stage {
        if (stage == Stage.SOUND) soundAt = now
        val started = sessions.started
        if (started.isNotEmpty() || sessions.refused) active = now
        if (started != loudWith) loudWith = null
        // Session 0 stands for all sound of the device, below 0 is none.
        if (started.any { it <= 0 }) loudWith = started
        if (started.isEmpty()) {
            since = now
            stage = when {
                sessions.refused -> Stage.REFUSES
                stage == Stage.SOUND -> Stage.SOUND
                else -> Stage.LISTEN
            }
            return stage
        }
        if (loudWith != null || partlyMuted) {
            since = now
            stage = if (loudWith != null) Stage.LOUD else Stage.MUTED
            return stage
        }
        if (stage == Stage.LOUD || stage == Stage.MUTED) stage = Stage.LISTEN
        if (heardAt > since) {
            since = heardAt
            stage = Stage.SOUND
        } else if (now - since >= if (stage == Stage.SOUND) GAP_MS else SILENCE_MS) {
            // Sound that is silenced but does not arrive here would be lost.
            stage = Stage.REFUSES
        }
        return stage
    }

    /** Android did not let us silence it. Tried again when it starts another session. */
    fun cannotSilence(sessions: Sessions) {
        loudWith = sessions.started
        stage = Stage.LOUD
    }

    /** Whether the originals are silenced: while the captured sound is heard, and until its faded end was. */
    fun silences(now: Long) = stage == Stage.SOUND || stage == Stage.MUTED && now - soundAt < FADE_MS

    /** Nothing played for a while: let go of the app. */
    fun gone(now: Long) = now - active >= GONE_MS

    companion object {
        const val SILENCE_MS = 3_000L
        const val GAP_MS = 5_000L
        const val GONE_MS = 30_000L
    }
}

/** The sessions to silence: everything of these apps. */
fun silenced(apps: List<Sessions>): Set<Int> = apps
    .flatMap { it.started + it.idle }
    .filter { it > 0 }
    .toSet()

/** The line under "Playing: Other apps". */
fun describe(apps: List<Triple<String, Stage, Sessions>>, left: List<String> = emptyList()): String {
    val lines = mutableListOf<String>()
    fun names(of: Stage) = apps.filter { it.second == of }.joinToString { it.first }
    val heard = names(Stage.SOUND)
    if (heard.isNotEmpty()) lines.add("Through the room: $heard")
    val eqOnly = names(Stage.EQ_ONLY)
    if (eqOnly.isNotEmpty()) {
        lines.add("$eqOnly: headphone EQ active; app opts out of Android room capture.")
    }
    val part = apps.filter { it.second == Stage.SOUND && it.third.refused }.joinToString { it.first }
    if (part.isNotEmpty()) lines.add("Part of the sound of $part does not allow capture. You hear that part directly, without the room.")
    val refuses = names(Stage.REFUSES)
    if (refuses.isNotEmpty()) {
        lines.add("$refuses: no sound arrives. The app opts out of Android playback capture (pick Headphones or move Tone for session EQ; room is skipped).")
    }
    val loud = names(Stage.LOUD)
    if (loud.isNotEmpty()) {
        lines.add("$loud: Android does not let Open Headstage silence the original; another equalizer app may hold it. You hear only the original, without the room.")
    }
    val muted = names(Stage.MUTED)
    if (muted.isNotEmpty()) {
        lines.add("$muted: one of its players is muted, but Android hands over all of its sound as one. You hear it directly, without the room.")
    }
    if (left.isNotEmpty()) lines.add("${left.joinToString()}: too many apps at once. You hear it directly, without the room.")
    if (lines.isEmpty()) lines.add("Listening. Start the sound in the other app.")
    return lines.joinToString("\n")
}

/** The apps that play now. One that stopped is kept a while, but nothing of it is heard. */
fun playingNow(apps: List<Triple<String, Stage, Sessions>>) =
    apps.filter { it.third.started.isNotEmpty() || it.third.refused }

/** The card over the picture when something plays without the room. */
data class Notice(
    val title: String,
    val body: String,
    /** Nothing at all goes through the room. */
    val dimmed: Boolean,
)

private fun together(names: List<String>) =
    if (names.size < 2) names.joinToString() else names.dropLast(1).joinToString() + " and " + names.last()

/** The most important thing that does not go through the room, or null. */
fun notice(apps: List<Triple<String, Stage, Sessions>>, left: List<String> = emptyList()): Notice? {
    fun names(of: Stage) = apps.filter { it.second == of }.map { it.first }
    val heard = apps.any { it.second == Stage.SOUND }
    fun card(who: List<String>, one: String, more: String): Notice? {
        if (who.isEmpty()) return null
        val single = who.size == 1
        val verb = if (single) "plays" else "play"
        return Notice("${together(who)} $verb without room or EQ", if (single) one else more, dimmed = !heard)
    }
    fun eqCard(who: List<String>): Notice? {
        if (who.isEmpty()) return null
        val single = who.size == 1
        val body = if (single) {
            "This app opts out of Android playback capture. Standard Android session EQ applies here; for full 3D rooms, play local files in My music or stream unencrypted PCM/WAV from your own Audio server."
        } else {
            "These apps opt out of Android playback capture. Standard Android session EQ applies here; for full 3D rooms, play local files in My music or stream unencrypted PCM/WAV from your own Audio server."
        }
        return Notice("Headphone EQ active; 3D room skipped for ${together(who)}", body, dimmed = !heard)
    }
    val part = apps.filter { it.second == Stage.SOUND && it.third.refused }.map { it.first }
    return card(
        names(Stage.REFUSES),
        "This app opts out of Android playback capture, and Open Headstage respects that setting. Pick Headphones or move Tone for standard Android session EQ, or play unencrypted PCM/WAV from My music or your own Audio server.",
        "These apps opt out of Android playback capture, and Open Headstage respects that setting. Pick Headphones or move Tone for standard Android session EQ, or play unencrypted PCM/WAV from My music or your own Audio server.",
    ) ?: eqCard(names(Stage.EQ_ONLY)) ?: card(
        names(Stage.LOUD),
        "Android does not let Open Headstage silence the original; another equalizer app may hold it. You hear only the original.",
        "Android does not let Open Headstage silence the originals; another equalizer app may hold them. You hear only the originals.",
    ) ?: card(
        names(Stage.MUTED),
        "One of its players is muted, but Android hands over all of its sound as one. You hear it directly.",
        "One of their players is muted, but Android hands over all sound of an app as one. You hear them directly.",
    ) ?: card(
        left,
        "Too many apps play at once. You hear it directly.",
        "Too many apps play at once. You hear them directly.",
    ) ?: part.takeIf { it.isNotEmpty() }?.let {
        Notice("Part of ${together(it)} plays without room or EQ", "That part blocks Android audio capture. You hear it directly.", dimmed = false)
    }
}

/** The line under "Other apps": who plays. */
fun playingLine(names: List<String>): String =
    if (names.isEmpty()) "Start the sound in the other app" else "Playing: ${names.joinToString()}"

/**
 * What a tap on "Other apps" does. While a capture stands, running or paused,
 * Android is never asked for a second one.
 */
enum class OtherAppsTap { ASK, RESUME, NOTHING }

fun onOtherAppsTap(capturing: Boolean, playing: Boolean) = when {
    !capturing -> OtherAppsTap.ASK
    !playing -> OtherAppsTap.RESUME
    else -> OtherAppsTap.NOTHING
}

/**
 * A number as two halves, the low one first: the one way in which an app may
 * hand a whole number to an Android effect.
 */
fun halves(value: Int) = shortArrayOf(value.toShort(), (value shr 16).toShort())

/**
 * Which sessions of other apps are silenced. What is silenced is written down
 * before it happens, so that the next process can undo it. There is one book for
 * the whole process: two of them would overwrite each other's notes.
 */
class SilenceBook(
    load: () -> Set<Int>,
    private val save: (Set<Int>) -> Unit,
    /** Silences one session, or keeps it silenced. False if it cannot be. */
    private val silence: (Int) -> Boolean,
    private val giveBack: (Int) -> Unit,
    /** Undoes what a process that is gone left on a session. False if it stays. */
    private val free: (Int) -> Boolean,
) {
    private var written = load()
    private val held = mutableSetOf<Int>()

    /** Left silenced by an earlier process and not yet freed. */
    private var stuck = emptySet<Int>()

    /** The capture that may say what is silenced. */
    private var owner: Any? = null
    private var ended = false

    private fun write(sessions: Set<Int>) {
        if (sessions == written) return
        save(sessions)
        written = sessions
    }

    /** A new capture takes over: what an earlier one still has to say is ignored. */
    @Synchronized
    fun claim(by: Any) {
        owner = by
    }

    /** Silences exactly these sessions, and returns those that could not be. */
    @Synchronized
    fun keep(by: Any, sessions: Set<Int>): Set<Int> {
        if (ended || by !== owner) return sessions
        write(stuck + held + sessions)
        for (session in held - sessions) {
            giveBack(session)
            held.remove(session)
        }
        val failed = mutableSetOf<Int>()
        for (session in sessions) {
            if (silence(session)) {
                held.add(session)
            } else {
                held.remove(session)
                failed.add(session)
            }
        }
        stuck = stuck - held
        write(stuck + held)
        return failed
    }

    /** Gives everything back, for good: the process is about to end. */
    @Synchronized
    fun end() {
        held.toList().forEach(giveBack)
        held.clear()
        write(stuck)
        ended = true
    }

    /** Gives back the sound of sessions that a killed process left silenced. */
    @Synchronized
    fun freeLeft() {
        stuck = (written - held).filterNot(free).toSet()
        write(stuck + held)
    }
}

/** What a change of the phone's sound mode does. Anything but normal is a call or a ringtone. */
enum class CallAction { NOTHING, HOLD, RESUME }

fun onMode(normal: Boolean, playing: Boolean, pending: Boolean) = when {
    !normal && playing -> CallAction.HOLD
    normal && pending && !playing -> CallAction.RESUME
    else -> CallAction.NOTHING
}

/** What is still missing before Android can be asked for the sound of other apps. */
enum class Missing { NOTHING, ANDROID, DUMP, RECORD }

fun missing(sdk: Int, dump: Boolean, record: Boolean) = when {
    sdk < 31 -> Missing.ANDROID
    !dump -> Missing.DUMP
    !record -> Missing.RECORD
    else -> Missing.NOTHING
}
