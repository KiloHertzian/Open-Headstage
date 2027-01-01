package org.openheadstage.app

import android.annotation.SuppressLint
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.PowerManager
import android.provider.MediaStore
import android.util.Log
import java.io.File
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/** Plays each mode for a while, then writes a table. Driven by the meter's seconds. */
@SuppressLint("StaticFieldLeak") // holds the application context only
object Measure {
    private data class Mode(val label: String, val room: File?, val bypass: Boolean)

    private const val SETTLE = 2

    var running = false
        private set
    var text = ""
        private set
    var saved: Uri? = null
        private set

    private var modes = listOf<Mode>()
    private var index = 0
    private var second = 0
    private var seconds = 15
    private var samples = mutableListOf<Meter>()
    private var rows = StringBuilder()
    private var before: Pair<File?, Boolean> = null to false
    /** Measuring started the test tune, so it stops it again. */
    private var ownTune = false
    private lateinit var app: Context

    fun start(context: Context, secondsPerMode: Int) {
        if (running) return
        app = context.applicationContext
        ownTune = Player.feed == null
        if (ownTune) Player.play(TuneFeed()) else Player.resume()
        if (!Player.playing) {
            text = "Not measured: ${Player.message}"
            Player.screen?.invoke()
            return
        }
        Player.scanRooms()
        val loaded = Player.room ?: Player.rooms.firstOrNull()
        before = Player.room to Player.bypass
        modes = listOf(Mode(Player.name(null), null, false)) +
            Player.rooms.map { Mode(Player.name(it), it, false) } +
            Mode("Bypass (${Player.name(loaded)} loaded)", loaded, true)
        seconds = secondsPerMode.coerceIn(3, 120)
        rows = StringBuilder()
        index = 0
        saved = null
        running = true
        enter()
    }

    fun cancel(why: String, stopTune: Boolean = false) {
        if (!running) return
        running = false
        restore()
        if (stopTune && ownTune) Player.stop()
        text = "Measuring stopped: $why"
        Player.screen?.invoke()
    }

    private fun enter() {
        val mode = modes[index]
        Player.useBypass(mode.bypass)
        second = 0
        samples = mutableListOf()
        progress()
        Player.selectRoom(mode.room) { ok ->
            if (running && !ok) {
                rows.append("\n${mode.label}\n  not measured: ${Player.message}\n")
                next()
            }
        }
    }

    fun tick() {
        if (!running) return
        if (!Player.playing) {
            cancel("playback was paused")
            return
        }
        // The seconds do not count while the room is still being read.
        if (Player.loading) return
        // The first seconds hold the change of room; the last of them is the
        // starting point for the averages.
        if (++second >= SETTLE) samples.add(Player.meter)
        if (samples.size > seconds) {
            row()
            next()
        } else {
            progress()
        }
    }

    private fun progress() {
        text = "Measuring ${index + 1} of ${modes.size}: ${modes[index].label}, " +
            "${samples.size.coerceAtLeast(1) - 1} of $seconds s"
    }

    private fun row() {
        val first = samples.first()
        val last = samples.last()
        val window = samples.drop(1)
        val wall = (last.wallNs - first.wallNs).toDouble()
        val engine = 100.0 * (last.engineNs - first.engineNs) / wall
        val whole = 100.0 * (last.cpuMs - first.cpuMs) * 1e6 / wall
        var mask = 0L
        window.forEach { mask = mask or it.coreMask }
        val clocks = window.mapNotNull { it.clockMhz }
        val clock = if (clocks.isEmpty()) "not available" else "${clocks.min()}-${clocks.max()} MHz"
        val screen = if (app.getSystemService(PowerManager::class.java).isInteractive) "on" else "off"
        rows.append("\n${modes[index].label}\n")
        rows.append("  engine %.2f%%  whole app %.2f%%\n".format(engine, whole))
        rows.append("  longest callback %.0f%%  missed %d\n".format(window.maxOf { it.longest }, last.missed - first.missed))
        rows.append("  cores ${cores(mask)}  clock $clock\n")
        rows.append("  buffer %.1f ms  screen %s\n".format(last.bufferMs, screen))
        val delays = window.mapNotNull { it.delayMs }
        if (delays.isNotEmpty()) rows.append("  delay from the other app %.0f-%.0f ms\n".format(delays.min(), delays.max()))
        val silent = window.count { !it.heard }
        if (silent > 0) rows.append("  no sound arrived in $silent of ${window.size} s\n")
        val limited = last.limited - first.limited
        val gaps = last.gaps - first.gaps
        if (limited > 0 || gaps > 0) rows.append("  frames turned down by the limiter $limited  gaps in the feed $gaps\n")
    }

    private fun next() {
        if (++index < modes.size) {
            enter()
            return
        }
        running = false
        restore()
        finish()
        if (ownTune) Player.stop()
    }

    private fun restore() {
        Player.useBypass(before.second)
        Player.selectRoom(before.first)
    }

    fun cores(mask: Long): String =
        (0 until 64).filter { mask and (1L shl it) != 0L }.joinToString(",").ifEmpty { "none" }

    private fun finish() {
        val now = LocalDateTime.now()
        val version = app.packageManager.getPackageInfo(app.packageName, 0).versionName
        val report = StringBuilder()
        report.append("Open Headstage $version processor measurement\n")
        report.append("${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE}, ${Build.SUPPORTED_ABIS[0]}\n")
        report.append("${now.format(DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm"))}, $seconds s per mode\n")
        report.append("Sound: ${Player.feed?.title}\n")
        report.append("${Eq.line}\n")
        report.append("Ears: ${Player.earChoices.firstOrNull { it.id == Player.ears }?.name?.plus(", in the rooms that can take them") ?: "Recorded"}\n")
        if (Build.HARDWARE == "ranchu") {
            report.append("EMULATOR: these numbers do not predict a phone.\n")
        }
        report.append("Percent of one core, at whatever clock speed the core had then.\n")
        report.append(rows)
        text = report.toString()
        save(now)
        text.lines().forEach { Log.i("Headstage", it) }
        Player.screen?.invoke()
    }

    /** One copy where adb can read it, one in Downloads for the owner. */
    private fun save(now: LocalDateTime) {
        try {
            app.getExternalFilesDir(null)?.let { File(it, "headstage-measure.txt").writeText(text) }
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, "headstage-measure-${now.format(DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss"))}.txt")
                put(MediaStore.Downloads.MIME_TYPE, "text/plain")
                put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/Headstage")
            }
            val resolver = app.contentResolver
            saved = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)?.also { uri ->
                resolver.openOutputStream(uri)?.use { it.write(text.toByteArray()) }
            }
        } catch (e: Exception) {
            text += "\nCould not save the file: ${e.message}\n"
        }
    }
}
