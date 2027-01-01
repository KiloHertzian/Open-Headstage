package org.openheadstage.app

/** Downloads one file, or throws an IOException whose message can follow a colon. */
interface EqSource { fun fetch(url: String): ByteArray }

/** The Rust library. A returned string is an error to show; null is success. */
object Native {
    init {
        System.loadLibrary("headstage_android")
    }

    /** `private` keeps other apps from capturing this output. */
    external fun open(private: Boolean): String?
    external fun close()
    external fun start(): String?
    external fun pause()
    /** `ear` null is "Recorded"; `angle` is where the room's speakers stand. Reads and converts: not on the main thread. */
    external fun setRoom(path: String?, ear: String?, angle: Float): String?
    external fun earList(): String                                   // rows of id and name
    external fun earsFit(name: String, angle: Float): Boolean        // whether this room file can take other ears
    external fun earsAbout(): String                                 // whose measurements, then their licences
    external fun setBypass(on: Boolean)
    external fun setPreampDb(db: Float)
    external fun setPlaying(on: Boolean)
    external fun push(samples: FloatArray, from: Int, count: Int, channels: Int, rate: Int): Int
    external fun finish(): Boolean
    external fun flush()
    external fun stats(): LongArray

    // Sound from other apps: one lane for each app.
    external fun laneOpen(lane: Int): String?
    external fun lanePush(lane: Int, samples: FloatArray, count: Int): Float
    external fun laneSound(lane: Int, on: Boolean)
    external fun laneLevel(lane: Int, level: Float)
    external fun laneWaiting(lane: Int): Int
    external fun laneClose(lane: Int)
    external fun outputDelay(): Int

    /** For the recording test only. */
    external fun probe(out: FloatArray): Int

    external fun isOpen(): Boolean
    external fun xruns(): Int
    external fun queuedFrames(): Int

    /** Whether the limiter is turning peaks down now. Resets nothing. */
    external fun limiterActive(): Boolean

    /** Frames the limiter has turned down since the app started. */
    external fun limitedFrames(): Long
    external fun outputTruePeakDb(): Float
    external fun outputClipped(): Boolean
    external fun clearOutputClip()
    external fun setHeadTracking(on: Boolean)
    external fun setHeadTurn(deg: Float)

    // Headphone correction. Rows are separated by "\n", fields by "\t". Call from background threads.
    external fun eqOpen(folder: String, source: EqSource): String?   // once; brings back the last choice, never downloads
    external fun eqSearch(words: String): String                     // up to 60 rows
    external fun eqTargets(path: String?): String                    // rows, for the picked headphone
    external fun eqChoose(path: String?, target: String?): String?   // null path: no correction; may download
    external fun eqCompare(on: Boolean): String?                     // corrected / not corrected, remembered
    external fun eqTone(bass: Int, treble: Int): String?             // steps of half a dB, kept for the picked headphone
    external fun eqInEar(on: Boolean): String?                       // list in-ear kinds only; nothing heard changes
    external fun eqRefresh(): String?                                // download the picked one again
    external fun eqClear(): String?                                  // remove downloads and the choice
    external fun eqImport(name: String, rig: String, form: String, csv: String): String?
    external fun eqForget(target: String): String?                   // remove an imported target
    external fun eqState(): String                                   // one row
    external fun eqCurve(): FloatArray                               // what is heard: dB at 96 points, 20 Hz to 20 kHz, log spaced
    external fun eqAbout(): String                                   // credit line, then AutoEq's licence text
    external fun setTransient(path: String?, mix: Float): String?    // custom .irs / .wav impulse response
    external fun setComputedRoom(widthM: Float, depthM: Float, distanceM: Float, decayS: Float, ear: String?): String?
    external fun safetyNotice(): String
    external fun packActiveRoom(sampleRate: Int): ByteArray?
    external fun packActiveTransient(sampleRate: Int): ByteArray?
    external fun packActiveEq(sampleRate: Int): ByteArray
}

/** One reading of the native meters, in the order `jni_api.rs` writes them. */
class Stats(v: LongArray = Native.stats()) {
    val engineNs = v[0]
    val maxPermille = v[1]
    val coreMask = v[2]
    val lastCore = v[3].toInt()
    val clipped = v[4]
    val starved = v[5]
    val xruns = v[6]
    val bufferFrames = v[7]
    val lost = v[9] != 0L
    val open = v[10] != 0L
}
