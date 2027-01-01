package org.openheadstage.app

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioPlaybackConfiguration
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.media.audiofx.AudioEffect
import android.media.audiofx.DynamicsProcessing
import android.media.audiofx.LoudnessEnhancer
import android.media.projection.MediaProjection
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.util.Log
import java.io.IOException
import java.lang.reflect.Constructor
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Method
import java.util.UUID

private const val RATE = 48_000

/** Most apps captured at once; the same number as `LANES` in lane.rs. */
private const val LANES = 4

/**
 * Sound from other apps. For each app that plays, one recorder captures that
 * app alone, so this app's own output can never be captured, and an effect on
 * each of the app's sessions silences the original.
 */
class CaptureFeed(private val app: Context, private val projection: MediaProjection) : Feed {
    override val title = app.getString(R.string.capture)
    override val captures = true

    @Volatile
    override var note = describe(emptyList())
        private set

    /** What plays without the room, or null. */
    @Volatile
    var notice: Notice? = null
        private set

    /** The apps that play. */
    @Volatile
    var names = listOf<String>()
        private set

    @Volatile
    private var lanes = listOf<Lane>()

    private class App(
        val name: String,
        val rule: AppRule,
        var sessions: Sessions,
        var flagRefused: Set<Int>,
        var lane: Lane?,
    )

    private val main = Handler(Looper.getMainLooper())
    private val silencer = Silencer.of(app)
    private val sessionEq = SessionEq.of(app)
    private val release: Runnable = Runnable { silencer.keep(this@CaptureFeed, emptySet()) }

    /** False once Android or the user has ended it. */
    @Volatile
    var allowed = true
        private set

    /** How long the originals stay silenced after the end. */
    @Volatile
    private var linger = FADE_MS

    private val onStop = object : MediaProjection.Callback() {
        override fun onStop() {
            allowed = false
            linger = 0
            Player.captureEnded(this@CaptureFeed)
        }
    }

    init {
        // Android wants this before the first recorder.
        projection.registerCallback(onStop, main)
    }

    override val delayFrames: Int? get() = lanes.filter { it.sounding }.maxOfOrNull { it.delayFrames() }
    override val heard: Boolean get() = lanes.any { it.sounding && SystemClock.elapsedRealtime() - it.heardAt < 1000 }

    /**
     * Headphones are gone: the original stays silent for a second more, so that
     * its app has the time to pause itself before the loudspeaker plays it.
     */
    override fun unplugged() {
        linger = UNPLUGGED_MS
    }

    override fun hurry() {
        linger = 0
    }

    override fun close() {
        allowed = false
        projection.unregisterCallback(onStop)
        projection.stop()
    }

    override fun run(sink: PcmSink, stop: Stop) {
        silencer.claim(this)
        sessionEq.claim(this)
        main.removeCallbacks(release)
        linger = FADE_MS
        val audio = app.getSystemService(AudioManager::class.java)
        val callback = object : AudioManager.AudioPlaybackCallback() {
            override fun onPlaybackConfigChanged(configs: MutableList<AudioPlaybackConfiguration>?) = stop.wake()
        }
        audio.registerAudioPlaybackCallback(callback, main)
        val apps = mutableMapOf<Int, App>()
        val players = PlayerList()
        var playing = mapOf<Int, Sessions>()
        var flagRefused = mapOf<Int, Set<Int>>()
        var volumes = mapOf<Int, List<Float>>()
        var playersAt = 0L
        var volumesAt = 0L
        var woken = true
        try {
            while (!stop.asked) {
                val now = SystemClock.elapsedRealtime()
                if (woken || now - playersAt >= if (players.missing) RETRY_MS else PLAYERS_MS) {
                    playersAt = now
                    val list = playersNow(players, now)
                    val own = Process.myUid()
                    playing = byApp(list, own)
                    flagRefused = refusedSessions(list, own)
                }
                if (woken || now - volumesAt >= VOLUMES_MS && playing.values.any { it.started.isNotEmpty() }) {
                    volumesAt = now
                    // Without an answer, the volumes stay: a missing one counts as full.
                    readVolumes(dump("media.audio_flinger")).ifEmpty { null }?.let { volumes = it }
                }
                step(now, apps, playing, flagRefused, volumes)
                woken = stop.waited(STEP_MS)
            }
        } finally {
            audio.unregisterAudioPlaybackCallback(callback)
            sessionEq.keep(this@CaptureFeed, emptySet(), null)
            // First, as a recorder whose capture was ended can take a second to close.
            val now = linger == 0L
            if (now) release.run()
            apps.values.forEach { it.lane?.close() }
            lanes = emptyList()
            // A later run starts to listen again.
            note = describe(emptyList())
            notice = null
            names = emptyList()
            if (!now) main.postDelayed(release, linger)
        }
    }

    private fun step(
        now: Long,
        apps: MutableMap<Int, App>,
        playing: Map<Int, Sessions>,
        flagRefused: Map<Int, Set<Int>>,
        volumes: Map<Int, List<Float>>,
    ) {
        for ((uid, sessions) in playing) {
            if (uid !in apps && (sessions.started.isNotEmpty() || sessions.refused)) {
                apps[uid] = App(name(uid), AppRule(now), sessions, flagRefused[uid].orEmpty(), null)
            }
        }
        val free = (0 until LANES).toMutableSet()
        for ((uid, a) in apps.entries.toList()) {
            a.sessions = playing[uid] ?: Sessions()
            a.flagRefused = flagRefused[uid].orEmpty()
            if (a.rule.gone(now)) {
                a.lane?.close()
                apps.remove(uid)
            } else {
                a.lane?.let { free.remove(it.index) }
            }
        }
        for ((uid, a) in apps) {
            if (a.lane == null && a.sessions.started.isNotEmpty() && free.isNotEmpty()) {
                val index = free.first()
                free.remove(index)
                a.lane = Lane(index, uid, projection)
            }
            val lane = a.lane
            if (lane == null) {
                if (a.sessions.refused) a.rule.step(now, a.sessions, 0)
                continue
            }
            lane.failure?.let { throw IOException(it) }
            a.rule.step(now, a.sessions, lane.heardAt, partlyMuted(a.sessions.started, volumes))
        }
        val toSilence = silenced(apps.values.filter { it.rule.silences(now) }.map { it.sessions })
        // Release any fallback EQ on sessions that are not refusing capture before Silencer runs.
        val eqPlan = sessionEqPlan(Eq.curve)
        val eqCandidates = mutableMapOf<App, Set<Int>>()
        for (a in apps.values) {
            if (a.rule.stage == Stage.REFUSES) {
                val ids = ((a.sessions.started + a.flagRefused).filter { it > 0 } - toSilence).toSet()
                if (ids.isNotEmpty()) eqCandidates[a] = ids
            }
        }
        val eqTargets = if (eqPlan != null) eqCandidates.values.flatten().toSet() else emptySet()
        val eqFailed = sessionEq.keep(this, eqTargets, eqPlan)

        // First silence the originals, then let the captured sound be heard.
        val failed = silencer.keep(this, toSilence)
        for (a in apps.values) {
            if (a.rule.stage == Stage.SOUND && a.sessions.started.any { it in failed }) a.rule.cannotSilence(a.sessions)
            if (a.sessions.started.isNotEmpty()) a.lane?.level(level(a.sessions.started, volumes))
            a.lane?.sound(a.rule.stage == Stage.SOUND)
        }
        lanes = apps.values.mapNotNull { it.lane }

        val (known, left) = apps.values.filter { it.sessions != Sessions() || it.rule.stage == Stage.SOUND }.partition { it.lane != null || it.sessions.refused }
        val states = known.map { a ->
            val ids = eqCandidates[a]
            val shownStage = if (a.rule.stage == Stage.REFUSES && eqPlan != null && !ids.isNullOrEmpty() && ids.none { it in eqFailed }) {
                Stage.EQ_ONLY
            } else {
                a.rule.stage
            }
            Triple(a.name, shownStage, a.sessions)
        }
        val others = left.map { it.name }
        val text = describe(states, others)
        val now = playingNow(states)
        val card = notice(now, others)
        val playing = now.map { it.first } + others
        if (text != note || card != this.notice || playing != names) {
            note = text
            this.notice = card
            names = playing
            Player.noteChanged()
        }
    }

    private fun name(uid: Int): String {
        val packages = app.packageManager
        val name = packages.getPackagesForUid(uid)?.firstOrNull() ?: return "App $uid"
        return try {
            packages.getApplicationLabel(packages.getApplicationInfo(name, 0)).toString()
        } catch (_: android.content.pm.PackageManager.NameNotFoundException) {
            name
        }
    }

    private companion object {
        const val UNPLUGGED_MS = 1_000L
        const val STEP_MS = 50L

        /** Players and muting are announced; this is only in case one was missed. */
        const val PLAYERS_MS = 5_000L

        /** The list of players was missing. */
        const val RETRY_MS = 250L

        /** Other changes of a player's volume are not announced. */
        const val VOLUMES_MS = 1_000L
    }
}

/**
 * All players of the device. Android tells an app neither which app plays nor
 * its session number, except in this dump, which needs the DUMP permission.
 */
private fun playersNow(list: PlayerList, now: Long): List<Playback> {
    val text = dump("audio")
    val players = list.read(text, now)
    if (list.missing) {
        val why = text.lineSequence().firstOrNull { "Exception" in it || "Denial" in it }
        Log.w("Headstage", "no list of players in ${text.length} characters: ${why?.take(200)}")
    }
    return players ?: throw IOException(
        "Android did not list what plays. Give the one-time permission again: tap Other apps",
    )
}

@SuppressLint("PrivateApi")
private fun dump(service: String): String {
    val binder = Class.forName("android.os.ServiceManager")
        .getMethod("getService", String::class.java)
        .invoke(null, service) as IBinder
    val (read, write) = ParcelFileDescriptor.createPipe()
    return ParcelFileDescriptor.AutoCloseInputStream(read).use { from ->
        write.use { binder.dumpAsync(it.fileDescriptor, emptyArray()) }
        from.reader().readText()
    }
}

/**
 * Silences the sessions of other apps. One for the process, see [SilenceBook].
 *
 * Each session gets one effect of ours at -200 dB: a loudness enhancer, or a
 * dynamics processing effect if another app holds a loudness enhancer there.
 * An effect that another app holds is left as it is, because Android lets no
 * app read its settings back. Players such as VLC keep a dynamics processing
 * effect of their own, and may make it anew at any time. If other apps hold
 * both types, the session cannot be silenced.
 *
 * An app that makes an effect of our type while we hold it shares ours. So ours
 * is switched off and set to 0 dB before it is released.
 *
 * An effect stays on a playing session when the process that made it is killed,
 * so the sessions are written down first and the next process frees them. A
 * dynamics processing effect also carries the media volume: one that is set up
 * anew while it is on plays at full level for a moment. So ours is only set up
 * where no effect of its type is on.
 */
class Silencer private constructor(context: Context) {
    private val store = context.getSharedPreferences("silenced", Context.MODE_PRIVATE)
    private val effects = mutableMapOf<Int, AudioEffect>()

    /** When each was last seen to work. */
    private val checked = mutableMapOf<Int, Long>()

    private val book = SilenceBook(
        load = { store.getStringSet(KEY, null).orEmpty().mapNotNull { it.toIntOrNull() }.toSet() },
        save = ::save,
        silence = ::silence,
        giveBack = ::drop,
        free = ::free,
    )

    fun claim(by: Any) = book.claim(by)
    fun keep(by: Any, sessions: Set<Int>) = book.keep(by, sessions)
    fun end() = book.end()
    fun freeLeft() = book.freeLeft()

    @SuppressLint("ApplySharedPref") // must be on disk before the sound stops
    private fun save(sessions: Set<Int>) {
        store.edit().putStringSet(KEY, sessions.map { "$it" }.toSet()).commit()
    }

    /** Frees both types. False when another app holds one of them. */
    private fun free(session: Int): Boolean = TYPES.map { unheld(it, session) }.all { it }

    /**
     * Whether no other app holds an effect of this type on the session. Removes
     * one that a killed process left there, by taking and letting go of it.
     */
    private fun unheld(type: UUID, session: Int): Boolean {
        repeat(3) {
            val effect = try {
                open(type, Int.MIN_VALUE, session)
            } catch (_: InvocationTargetException) {
                // The first try on an effect that was left behind fails.
                return@repeat
            }
            // At the lowest priority, control means that nobody else holds it.
            val alone = effect.hasControl()
            val on = effect.enabled
            effect.release()
            if (!alone) {
                if (on && type == LOUDNESS) runCatching { unmute(session) }
                return false
            }
            if (!on) return true
        }
        return false
    }

    /**
     * A process of ours was killed after another app had come to share its
     * loudness enhancer, which keeps our silence on. Only our gain is that low.
     */
    private fun unmute(session: Int) {
        val shared = LoudnessEnhancer(session) // sets nothing
        val ours = shared.targetGain.toInt() == SILENT_MB
        shared.release()
        if (!ours) return
        val effect = open(LOUDNESS, Int.MAX_VALUE, session)
        try {
            neutral(effect)
        } finally {
            effect.release()
        }
    }

    /** Switches an effect of ours off and takes the silence out of it. */
    private fun neutral(effect: AudioEffect) {
        effect.enabled = false
        if (effect is DynamicsProcessing) effect.setInputGainAllChannelsTo(0f) else setGain(effect, 0)
    }

    private fun drop(session: Int) {
        checked.remove(session)
        val effect = effects.remove(session) ?: return
        runCatching { neutral(effect) } // fails when the session has ended
        effect.release()
    }

    private fun silence(session: Int): Boolean = try {
        val now = SystemClock.elapsedRealtime()
        now - (checked[session] ?: -CHECK_MS) < CHECK_MS || works(session).also { if (it) checked[session] = now else drop(session) }
    } catch (_: RuntimeException) {
        // The session has just ended, or the phone does not allow the effect.
        drop(session)
        false
    } catch (_: ReflectiveOperationException) {
        drop(session)
        false
    }

    private fun works(session: Int): Boolean {
        val effect = effects[session] ?: take(session)?.also { effects[session] = it } ?: return false
        if (!effect.enabled) effect.enabled = true
        return effect.enabled && effect.hasControl() && if (effect is DynamicsProcessing) {
            effect.getInputGainByChannelIndex(0) <= SILENT_DB / 2
        } else {
            setGain(effect, SILENT_MB)
        }
    }

    /** A new effect to silence the session with, or null if other apps hold both types. */
    private fun take(session: Int): AudioEffect? {
        // Both are asked, so that nothing of a killed process stays.
        val unheld = TYPES.filter { unheld(it, session) }
        if (LOUDNESS in unheld) loudness(session)?.let { return it }
        return if (DYNAMICS in unheld) DynamicsProcessing(Int.MAX_VALUE, session, silent) else null
    }

    /** A silent loudness enhancer, or null if this phone does not give one. */
    private fun loudness(session: Int): AudioEffect? = try {
        val effect = open(LOUDNESS, Int.MAX_VALUE, session)
        if (setGain(effect, SILENT_MB)) effect else null.also { effect.release() }
    } catch (_: RuntimeException) {
        null
    } catch (_: ReflectiveOperationException) {
        null
    }

    /** Attaches to the effect of a type, or makes it, without setting anything. */
    private fun open(type: UUID, priority: Int, session: Int) =
        attach.newInstance(type, ANY, priority, session) as AudioEffect

    /** Sets the target gain of a loudness enhancer. False if Android refuses. */
    private fun setGain(effect: AudioEffect, millibels: Int): Boolean =
        setParameter.invoke(effect, intArrayOf(TARGET_GAIN), halves(millibels)) == AudioEffect.SUCCESS

    companion object {
        @SuppressLint("StaticFieldLeak") // holds preferences only
        private var one: Silencer? = null

        @Synchronized
        fun of(context: Context): Silencer = one ?: Silencer(context.applicationContext).also { one = it }

        private const val KEY = "sessions"
        private const val CHECK_MS = 500L

        /** Leaves the choice of the effect's maker to Android. */
        private val ANY: UUID = UUID.fromString("ec7178ec-e5e1-4432-a3f4-4657e6795210")

        private val LOUDNESS: UUID = AudioEffect.EFFECT_TYPE_LOUDNESS_ENHANCER
        private val DYNAMICS: UUID = AudioEffect.EFFECT_TYPE_DYNAMICS_PROCESSING

        /** In the order in which they are used. */
        private val TYPES = listOf(LOUDNESS, DYNAMICS)

        /** The public constructors set effects up anew, or cannot ask for priority. */
        private val attach: Constructor<*> = AudioEffect::class.java
            .getConstructor(UUID::class.java, UUID::class.java, Int::class.java, Int::class.java)

        /** Hidden, but the one form of this call that Android leaves open to apps. */
        private val setParameter: Method by lazy {
            AudioEffect::class.java.getMethod("setParameter", IntArray::class.java, ShortArray::class.java)
        }

        /** The loudness enhancer's parameter. */
        private const val TARGET_GAIN = 0

        private const val SILENT_DB = -200f
        private const val SILENT_MB = -20_000
        private val silent: DynamicsProcessing.Config = DynamicsProcessing.Config.Builder(
            DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION, 2, false, 0, false, 0, false, 0, false,
        ).setInputGainAllChannelsTo(SILENT_DB).build()
    }
}

/** Captures one app into one native lane, on a thread of its own. */
@SuppressLint("MissingPermission") // asked for before the projection
private class Lane(val index: Int, uid: Int, projection: MediaProjection) {
    /** When sound other than digital silence last arrived. */
    @Volatile
    var heardAt = 0L
        private set

    @Volatile
    var sounding = false
        private set

    @Volatile
    var failure: String? = null
        private set

    /** Frames captured by Android and not read yet. */
    @Volatile
    private var behind = 0

    @Volatile
    private var ended = false

    private val record: AudioRecord
    private val thread: Thread

    init {
        val config = AudioPlaybackCaptureConfiguration.Builder(projection)
            .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
            .addMatchingUsage(AudioAttributes.USAGE_GAME)
            .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
            .addMatchingUid(uid)
            .build()
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setSampleRate(RATE)
            .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
            .build()
        record = try {
            AudioRecord.Builder().setAudioPlaybackCaptureConfig(config).setAudioFormat(format)
                .setBufferSizeInBytes(RATE / 5 * 8).build()
        } catch (e: UnsupportedOperationException) {
            throw IOException("Android did not start the capture: ${e.message}")
        }
        try {
            Native.laneOpen(index)?.let { throw IOException(it) }
            record.startRecording()
            if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                throw IOException("Android did not start the capture")
            }
        } catch (e: Exception) {
            record.release()
            throw e
        }
        thread = Thread(::capture, "capture-$index").apply { start() }
    }

    private fun capture() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        val block = FloatArray(2 * BLOCK)
        val stamp = AudioTimestamp()
        var frames = 0L
        var stampedAt = 0L
        while (!ended) {
            val got = record.read(block, 0, block.size, AudioRecord.READ_BLOCKING)
            if (got <= 0) {
                if (!ended) failure = "The capture stopped ($got)"
                return
            }
            if (Native.lanePush(index, block, got) > 0f) heardAt = SystemClock.elapsedRealtime()
            frames += got / 2
            if (frames - stampedAt >= RATE / 10) {
                stampedAt = frames
                if (record.getTimestamp(stamp, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) {
                    val since = (System.nanoTime() - stamp.nanoTime) * RATE / 1_000_000_000
                    behind = (stamp.framePosition + since - frames).coerceIn(0, RATE.toLong()).toInt()
                }
            }
        }
    }

    fun sound(on: Boolean) {
        if (on != sounding) Native.laneSound(index, on)
        sounding = on
    }

    fun level(level: Float) = Native.laneLevel(index, level)

    fun delayFrames() = behind + Native.laneWaiting(index)

    fun close() {
        sound(false)
        ended = true
        record.stop() // ends a waiting read
        thread.join()
        Native.laneClose(index)
        record.release()
    }

    private companion object {
        /** 5 ms. */
        const val BLOCK = 240
    }
}

/**
 * Applies Open Headstage's headphone correction and tone sliders directly to
 * the Android audio sessions of apps that block `AudioPlaybackCapture` (apps setting
 * `allowAudioPlaybackCapture="false"`) via Android's built-in `DynamicsProcessing` pre-EQ.
 *
 * Updates existing `DynamicsProcessing` instances in place when the EQ curve
 * changes so the audio stream never blips in volume, leaves sessions owned by
 * another equalizer app untouched, and records active session IDs on disk so a
 * killed process never leaves an orphaned effect behind.
 */
class SessionEq private constructor(context: Context) {
    private val store = context.getSharedPreferences("session_eq", Context.MODE_PRIVATE)
    private val effects = mutableMapOf<Int, DynamicsProcessing>()
    private val applied = mutableMapOf<Int, SessionEqPlan>()
    private var currentPlan: SessionEqPlan? = null

    private val book = SilenceBook(
        load = { store.getStringSet(KEY, null).orEmpty().mapNotNull { it.toIntOrNull() }.toSet() },
        save = ::save,
        silence = ::applySession,
        giveBack = ::drop,
        free = ::free,
    )

    fun claim(by: Any) = book.claim(by)

    @Synchronized
    fun keep(by: Any, sessions: Set<Int>, plan: SessionEqPlan?): Set<Int> {
        currentPlan = plan
        return book.keep(by, if (plan == null) emptySet() else sessions)
    }

    fun end() = book.end()
    fun freeLeft() = book.freeLeft()

    @SuppressLint("ApplySharedPref")
    private fun save(sessions: Set<Int>) {
        store.edit().putStringSet(KEY, sessions.map { "$it" }.toSet()).commit()
    }

    private fun free(session: Int): Boolean {
        repeat(3) {
            val probe = try {
                openProbe(session)
            } catch (_: InvocationTargetException) {
                return@repeat
            } catch (_: RuntimeException) {
                return true
            } catch (_: ReflectiveOperationException) {
                return true
            }
            val alone = probe.hasControl()
            val on = probe.enabled
            if (alone && on) runCatching { probe.enabled = false }
            probe.release()
            if (!alone) return false
            if (!on) return true
        }
        return false
    }

    private fun drop(session: Int) {
        applied.remove(session)
        val dp = effects.remove(session) ?: return
        runCatching {
            dp.setInputGainAllChannelsTo(0f)
            val count = dp.getPreEqByChannelIndex(0).bandCount
            val flat = DynamicsProcessing.Eq(true, true, count)
            for (i in 0 until count) {
                val cutoff = dp.getPreEqBandByChannelIndex(0, i).cutoffFrequency
                flat.setBand(i, DynamicsProcessing.EqBand(true, cutoff, 0f))
            }
            dp.setPreEqAllChannelsTo(flat)
            dp.enabled = false
        }
        runCatching { dp.release() }
    }

    private fun applySession(session: Int): Boolean = try {
        val plan = currentPlan
        if (plan == null) {
            drop(session)
            false
        } else {
            val dp = effects[session] ?: create(session, plan)?.also { effects[session] = it }
            if (dp == null) {
                false
            } else {
                if (applied[session] != plan) {
                    dp.setInputGainAllChannelsTo(plan.preampDb)
                    dp.setPreEqAllChannelsTo(buildEq(plan))
                    applied[session] = plan
                }
                if (!dp.enabled) dp.enabled = true
                (dp.enabled && dp.hasControl()).also { ok -> if (!ok) drop(session) }
            }
        }
    } catch (_: RuntimeException) {
        drop(session)
        false
    } catch (_: ReflectiveOperationException) {
        drop(session)
        false
    }

    private fun create(session: Int, plan: SessionEqPlan): DynamicsProcessing? {
        if (!free(session)) return null
        val eq = buildEq(plan)
        val config = DynamicsProcessing.Config.Builder(
            DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION,
            2,
            true,
            plan.bands.size,
            false,
            0,
            false,
            0,
            false,
        ).setInputGainAllChannelsTo(plan.preampDb).setPreEqAllChannelsTo(eq).build()
        val dp = DynamicsProcessing(PRIORITY, session, config)
        applied[session] = plan
        return dp
    }

    private fun buildEq(plan: SessionEqPlan): DynamicsProcessing.Eq {
        val eq = DynamicsProcessing.Eq(true, true, plan.bands.size)
        for (i in plan.bands.indices) {
            val b = plan.bands[i]
            eq.setBand(i, DynamicsProcessing.EqBand(true, b.cutoffHz, b.gainDb))
        }
        return eq
    }

    private fun openProbe(session: Int) =
        attach.newInstance(DYNAMICS, ANY, Int.MIN_VALUE, session) as AudioEffect

    companion object {
        @SuppressLint("StaticFieldLeak")
        private var one: SessionEq? = null

        @Synchronized
        fun of(context: Context): SessionEq = one ?: SessionEq(context.applicationContext).also { one = it }

        private const val KEY = "sessions"
        private const val PRIORITY = 100
        private val ANY: UUID = UUID.fromString("ec7178ec-e5e1-4432-a3f4-4657e6795210")
        private val DYNAMICS: UUID = AudioEffect.EFFECT_TYPE_DYNAMICS_PROCESSING
        private val attach: Constructor<*> = AudioEffect::class.java
            .getConstructor(UUID::class.java, UUID::class.java, Int::class.java, Int::class.java)
    }
}
