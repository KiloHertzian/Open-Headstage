package org.openheadstage.app

import java.io.IOException
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import kotlin.math.PI
import kotlin.math.exp
import kotlin.math.min
import kotlin.math.sin
import kotlin.random.Random

/** Where a source delivers interleaved sound. Blocks while the queue is full. */
fun interface PcmSink {
    fun write(samples: FloatArray, count: Int, channels: Int, rate: Int)
}

/**
 * Asks one run of a source to end. Unlike an interrupt it cannot get lost:
 * some Android calls, such as `SharedPreferences.Editor.commit`, catch one and
 * carry on.
 */
class Stop {
    private val signal = Semaphore(0)

    @Volatile
    var asked = false
        private set

    fun ask() {
        asked = true
        wake()
    }

    /** Ends the wait of the source, now or the next one. */
    fun wake() = signal.release()

    /** Waits for `ask` or `wake`, but not longer than this. True if one came. */
    fun waited(ms: Long): Boolean {
        val woken = signal.tryAcquire(ms, TimeUnit.MILLISECONDS)
        signal.drainPermits()
        return woken
    }
}

/** A source of sound: the one interface on the feeding side. */
interface Feed {
    val title: String

    /**
     * Takes the sound of other apps. It must not take audio focus, which would
     * pause them, and it runs only while the sound is on.
     */
    val captures get() = false

    /** Whether starting this source requests Android audio focus. */
    val takesFocus get() = !captures

    /** Whether starting this source opens Open Headstage's own native AAudio output stream. */
    val usesNativeOutput get() = true

    /** Whether pausing tears down the underlying run rather than holding its queue. */
    val stopOnPause get() = captures

    /** What the source has to say while it runs, or empty. */
    val note get() = ""

    /** Frames between the source and the output buffer, if the sound is live. */
    val delayFrames: Int? get() = null

    /** Whether there is sound to hear. */
    val heard get() = true

    /** Runs on its own thread until the sound ends or `stop` is asked. */
    fun run(sink: PcmSink, stop: Stop)

    /** The headphones are gone; the sound is about to be paused. */
    fun unplugged() {}

    /** The sound is about to end, and the app may be killed right after. */
    fun hurry() {}

    /** The source is not needed again. */
    fun close() {}
}

/**
 * One run of a source, on a thread of its own. `finish` is called after the
 * last sound until it is true, `failed` when the source gives up.
 */
class FeedRun(
    private val source: Feed,
    private val sink: (Stop) -> PcmSink,
    private val finish: () -> Boolean,
    private val failed: (FeedRun, Exception) -> Unit,
) {
    private val stop = Stop()
    private val thread = Thread({
        // The native lanes and the silenced sessions belong to one capture at a
        // time: the next one waits until the last has let go of them.
        if (source.captures) synchronized(CAPTURE) { feed() } else feed()
    }, "feed").apply { start() }

    private fun feed() {
        if (stop.asked) return
        try {
            source.run(sink(stop), stop)
            while (!stop.asked && !finish()) Thread.sleep(20)
        } catch (_: InterruptedException) {
            // Stopped on purpose.
        } catch (e: Exception) {
            if (!stop.asked) failed(this, e)
        }
    }

    /** Ends the run, and waits for that, but not longer than this. */
    fun end(ms: Long = 2_000) {
        stop.ask()
        // Files and the tune may be waiting in a call. A capture never waits
        // long, and an interrupt could spoil what it writes to disk.
        if (!source.captures) thread.interrupt()
        thread.join(ms)
    }

    private companion object {
        val CAPTURE = Any()
    }
}

/** The sink into the native queue. */
class QueueSink(private val stop: Stop) : PcmSink {
    override fun write(samples: FloatArray, count: Int, channels: Int, rate: Int) {
        var at = 0
        while (at < count) {
            if (stop.asked) throw InterruptedException()
            val used = Native.push(samples, at, min(count - at, 4096 * channels), channels, rate)
            if (used < 0) throw IOException("unsupported: $channels channels at $rate Hz")
            at += used
            if (used == 0) Thread.sleep(20)
        }
    }
}

/** An eight second loop of plucked notes, left, right and centre, made here. */
class TuneFeed : Feed {
    override val title = "Test tune"

    override fun run(sink: PcmSink, stop: Stop) {
        val tune = make()
        while (true) sink.write(tune, tune.size, 2, RATE)
    }

    private fun make(): FloatArray {
        val out = FloatArray(RATE * 8 * 2)
        val notes = doubleArrayOf(220.0, 277.18, 329.63, 440.0, 369.99, 329.63, 277.18, 246.94)
        val noise = Random(1)
        for (step in 0 until 16) {
            val hz = notes[step % notes.size] * if (step >= 8) 1.5 else 1.0
            val left = floatArrayOf(1f, 0.15f, 0.7f, 0.15f)[step % 4]
            val right = floatArrayOf(0.15f, 1f, 0.7f, 1f)[step % 4]
            for (i in 0 until RATE / 2) {
                val t = i.toDouble() / RATE
                val fade = min(1.0, min(t / 0.005, (0.5 - t) / 0.02))
                var v = 0.0
                for (h in 1..4) v += sin(2 * PI * hz * h * t) / (h * h)
                v *= 0.22 * exp(-t * 7) * fade
                // A click at the start of each bar, to hear the room by.
                if (step % 4 == 0 && i < 480) v += (noise.nextDouble() - 0.5) * 0.3 * exp(-t * 600)
                val at = (step * RATE / 2 + i) * 2
                out[at] = (v * left).toFloat()
                out[at + 1] = (v * right).toFloat()
            }
        }
        return out
    }

    private companion object {
        const val RATE = 48_000
    }
}
