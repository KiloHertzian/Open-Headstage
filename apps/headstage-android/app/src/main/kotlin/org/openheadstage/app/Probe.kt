package org.openheadstage.app

import android.content.Context
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.concurrent.thread

/**
 * Records what enters and what leaves the engine, for tools/check_capture.py.
 * Only the PROBE command from adb starts it, and only in a build made with
 * -Ptestsource; nothing is recorded in normal use.
 *
 * headstage-probe.f32: float32, four values a frame (input left, right, output
 * left, right). headstage-probe.txt: "frames nanoseconds" pairs, the time at
 * which the ear hears what follows that many frames.
 */
object Probe {
    fun start(context: Context, seconds: Int) {
        val folder = context.getExternalFilesDir(null) ?: return
        thread(name = "probe") {
            try {
                record(folder, seconds)
            } catch (e: IOException) {
                Player.report("Probe: ${e.message}")
            }
        }
    }

    private fun record(folder: File, seconds: Int) {
        val block = FloatArray(4 * 4800)
        val bytes = ByteBuffer.allocate(4 * block.size).order(ByteOrder.LITTLE_ENDIAN)
        val times = StringBuilder()
        // Drops what waits since an earlier recording.
        while (Native.probe(block) == block.size / 4) Unit
        var frames = 0L
        val end = System.nanoTime() + seconds * 1_000_000_000L
        File(folder, "headstage-probe.f32").outputStream().use { file ->
            while (System.nanoTime() < end) {
                Thread.sleep(20)
                val got = Native.probe(block)
                frames += got
                times.append("$frames ${System.nanoTime() + Native.outputDelay() * 1_000_000_000L / 48_000}\n")
                bytes.clear()
                bytes.asFloatBuffer().put(block, 0, 4 * got)
                file.write(bytes.array(), 0, 16 * got)
            }
        }
        File(folder, "headstage-probe.txt").writeText(times.toString())
    }
}
