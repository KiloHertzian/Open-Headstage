package org.openheadstage.testsource

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTimestamp
import android.media.AudioTrack
import android.media.audiofx.DynamicsProcessing
import android.media.audiofx.LoudnessEnhancer
import android.media.audiofx.Visualizer
import android.os.IBinder
import android.util.Log
import kotlin.concurrent.thread
import kotlin.math.PI
import kotlin.math.sin

/** Only there so that the app has a screen and an icon. */
class Screen : Activity()

/**
 * Plays known sounds on command.
 *
 * `am start-foreground-service -n <package>/org.openheadstage.testsource.Source -a <command>`
 *
 * play:   --es sound noise|tone|clicks|silence, --ei rate, --ef volume,
 *         --ez refuse true (this track only), --ei channels, --ez own true
 *         (own effect on the track's session), --ef own_left, --ef own_right,
 *         --ez boost true (a volume boost of its own on the session)
 * pause, resume, stop, volume --ef volume: all tracks
 * equalizer: --ei session, holds both effects on that session of any app
 * own:    --ez on true|false, sets enabled on the own effect of every player
 * owns:   logs the state of every own effect
 * renew:  releases and recreates every own effect, as VLC does on resume
 * boost:  every player switches its own volume boost on now
 * boosts: logs the state of every own volume boost
 * meter:  logs the level of everything the device plays, every 50 ms
 */
class Source : Service() {
    private class Player(val track: AudioTrack, val writer: Thread, val channels: Int, val ownLeft: Float, val ownRight: Float) {
        @Volatile var ended = false
        @Volatile var own: DynamicsProcessing? = null
        @Volatile var boost: LoudnessEnhancer? = null
    }

    private val players = mutableListOf<Player>()
    private var meter: Visualizer? = null
    private var effect: DynamicsProcessing? = null
    private var loudness: LoudnessEnhancer? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel("test", "Test", NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, "test")
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle("Test source")
            .build()
        startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        when (intent?.action) {
            "play" -> play(intent)
            "pause" -> players.forEach { it.track.pause() }
            "resume" -> players.forEach { it.track.play() }
            "volume" -> players.forEach { it.track.setVolume(intent.getFloatExtra("volume", 1f)) }
            "stop" -> stopAll()
            "own" -> own(intent.getBooleanExtra("on", true))
            "owns" -> owns()
            "renew" -> renew()
            "boost" -> players.forEach(::boost)
            "boosts" -> boosts()
            "meter" -> startMeter()
            "equalizer" -> hold(intent.getIntExtra("session", 0))
        }
        return START_NOT_STICKY
    }

    private fun play(intent: Intent) {
        val rate = intent.getIntExtra("rate", 48_000)
        val channels = intent.getIntExtra("channels", 2)
        val sound = make(intent.getStringExtra("sound") ?: "noise", rate, channels)
        val attributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
        if (intent.getBooleanExtra("refuse", false)) {
            attributes.setAllowedCapturePolicy(AudioAttributes.ALLOW_CAPTURE_BY_NONE)
        }
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setSampleRate(rate)
            .setChannelMask(if (channels == 1) AudioFormat.CHANNEL_OUT_MONO else AudioFormat.CHANNEL_OUT_STEREO)
            .build()
        val track = AudioTrack.Builder()
            .setAudioAttributes(attributes.build())
            .setAudioFormat(format)
            .setBufferSizeInBytes(rate / 5 * channels * 4)
            .build()
        val ownLeft = intent.getFloatExtra("own_left", -3f)
        val ownRight = intent.getFloatExtra("own_right", -2f)
        val ownEffect = if (intent.getBooleanExtra("own", false)) createOwn(track.audioSessionId, channels, ownLeft, ownRight) else null
        track.setVolume(intent.getFloatExtra("volume", 1f))
        track.play()
        Log.i(TAG, "playing session ${track.audioSessionId}")
        lateinit var player: Player
        val writer = thread(start = false) {
            var stamped = 0L
            val stamp = AudioTimestamp()
            while (!player.ended) {
                var at = 0
                while (at < sound.size && !player.ended) {
                    val n = track.write(sound, at, minOf(rate / 50 * channels, sound.size - at), AudioTrack.WRITE_BLOCKING)
                    if (n <= 0) {
                        // Paused, or gone.
                        Thread.sleep(20)
                        continue
                    }
                    at += n
                    val now = System.nanoTime()
                    if (now - stamped > 500_000_000 && track.getTimestamp(stamp)) {
                        stamped = now
                        // When frame 0 of the sound reached, or would have reached, the ears.
                        Log.i(TAG, "start ${stamp.nanoTime - stamp.framePosition * 1_000_000_000 / rate} rate $rate")
                    }
                }
            }
        }
        player = Player(track, writer, channels, ownLeft, ownRight)
        player.own = ownEffect
        if (intent.getBooleanExtra("boost", false)) boost(player)
        players.add(player)
        writer.start()
    }

    /** The own effect: a DynamicsProcessing on the track's session, with per-channel input gains. */
    private fun createOwn(session: Int, channels: Int, left: Float, right: Float): DynamicsProcessing {
        val config = DynamicsProcessing.Config.Builder(DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION, channels, false, 0, false, 0, false, 0, false).build()
        val own = DynamicsProcessing(0, session, config)
        own.setInputGainbyChannel(0, left)
        if (channels == 2) own.setInputGainbyChannel(1, right)
        own.setControlStatusListener { _, granted -> Log.i(TAG, "own control $session $granted") }
        own.enabled = true
        return own
    }

    /** What an equalizer app does: an effect that is on, and changes nothing. */
    private fun hold(session: Int) {
        effect = DynamicsProcessing(Int.MAX_VALUE, session, null).apply { enabled = true }
        loudness = LoudnessEnhancer(session).apply { enabled = true }
    }

    /** --ez on: sets enabled on the own effect of every player that has one. */
    private fun own(on: Boolean) {
        for (p in players) {
            val e = p.own ?: continue
            try {
                e.enabled = on
            } catch (ex: RuntimeException) {
                Log.i(TAG, "own failed ${p.track.audioSessionId} ${ex.message}")
            }
        }
    }

    /** --owns: logs the state of every own effect. */
    private fun owns() {
        for (p in players) {
            val e = p.own ?: continue
            try {
                val left = e.getInputGainByChannelIndex(0)
                val right = if (p.channels == 1) "none" else e.getInputGainByChannelIndex(1).toString()
                Log.i(TAG, "own state ${p.track.audioSessionId} enabled ${e.enabled} control ${e.hasControl()} left $left right $right")
            } catch (ex: RuntimeException) {
                Log.i(TAG, "own failed ${p.track.audioSessionId} ${ex.message}")
            }
        }
    }

    /** --renew: releases and recreates every own effect, with the same gains, as VLC does on resume. */
    private fun renew() {
        for (p in players) {
            val e = p.own ?: continue
            try {
                e.release()
                p.own = createOwn(p.track.audioSessionId, p.channels, p.ownLeft, p.ownRight)
            } catch (ex: RuntimeException) {
                Log.i(TAG, "own failed ${p.track.audioSessionId} ${ex.message}")
            }
        }
    }

    /** What a player with a volume boost does: a loudness enhancer on its session, 3 dB up. */
    private fun boost(p: Player) {
        try {
            val boost = LoudnessEnhancer(p.track.audioSessionId)
            p.boost = boost
            boost.setTargetGain(300)
            boost.enabled = true
            Log.i(TAG, "boost on ${p.track.audioSessionId}")
        } catch (ex: RuntimeException) {
            Log.i(TAG, "boost failed ${p.track.audioSessionId} ${ex.message}")
        }
    }

    /** --boosts: logs the state of every own volume boost. */
    private fun boosts() {
        for (p in players) {
            val e = p.boost ?: continue
            Log.i(TAG, "boost state ${p.track.audioSessionId} enabled ${e.enabled} control ${e.hasControl()} gain ${e.targetGain.toInt()}")
        }
    }

    private fun stopAll() {
        for (p in players) {
            p.ended = true
            p.track.pause()
            p.track.flush()
            p.writer.join(1000)
            p.own?.release()
            p.boost?.release()
            p.track.release()
        }
        players.clear()
    }

    private fun startMeter() {
        if (meter != null) return
        val visualizer = Visualizer(0)
        visualizer.scalingMode = Visualizer.SCALING_MODE_AS_PLAYED
        visualizer.measurementMode = Visualizer.MEASUREMENT_MODE_PEAK_RMS
        visualizer.enabled = true
        meter = visualizer
        thread {
            val m = Visualizer.MeasurementPeakRms()
            while (true) {
                Thread.sleep(50)
                if (visualizer.getMeasurementPeakRms(m) == Visualizer.SUCCESS) {
                    Log.i(TAG, "level ${System.nanoTime()} peak ${m.mPeak} rms ${m.mRms}")
                }
            }
        }
    }

    override fun onDestroy() = stopAll()

    /** Two seconds, repeated. tools/check_capture.py makes the same noise. */
    private fun make(sound: String, rate: Int, channels: Int): FloatArray {
        val out = FloatArray(rate * 2 * channels)
        val last = FloatArray(channels)
        var state = 1L
        fun random(): Float {
            state = (state * 1664525 + 1013904223) and 0xFFFFFFFFL
            return state / 2147483648f - 1f
        }
        for (i in 0 until rate * 2) {
            for (c in 0 until channels) {
                out[i * channels + c] = when (sound) {
                    // Nothing at half the sample rate, which no music has either:
                    // Android's DynamicsProcessing lets that one frequency through.
                    "noise" -> 0.25f * random().let { now -> (now + last[c]).also { last[c] = now } }
                    "tone" -> (0.5 * sin(2 * PI * (if (c == 0) 440 else 660) * i / rate)).toFloat()
                    "clicks" -> if (i % rate < 48) 0.5f * random() else 0f
                    else -> 0f
                }
            }
        }
        return out
    }

    private companion object {
        const val TAG = "TestSource"
    }
}
