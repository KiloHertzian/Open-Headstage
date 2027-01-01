package org.openheadstage.app

import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.Future

/** What the screen shows, refreshed each second. */
data class Meter(
    val engine: Double = 0.0,
    val app: Double = 0.0,
    val longest: Double = 0.0,
    val missed: Long = 0,
    val bufferMs: Double = 0.0,
    val coreMask: Long = 0,
    val lastCore: Int = -1,
    val clockMhz: Int? = null,
    /** The limiter is turning peaks down now. */
    val limiting: Boolean = false,
    /** Frames it has turned down since the app started. */
    val limited: Long = 0,
    /** Highest post-output 4x oversampled True Peak (dBTP) since last reset. */
    val truePeakDb: Float = -120f,
    /** Latched true when post-output 4x True Peak crossed -0.1 dBTP (DAC/Bluetooth clip risk). */
    val outputClipped: Boolean = false,
    val gaps: Long = 0,
    val open: Boolean = false,
    /** From the capture of another app's sound to the ear. */
    val delayMs: Double? = null,
    val heard: Boolean = true,
    // Running totals, for averages over longer times.
    val engineNs: Long = 0,
    val cpuMs: Long = 0,
    val wallNs: Long = 0,
)

/**
 * The one player of the process: output, source, room, focus and meters.
 * Everything here runs on the main thread except the source's own thread.
 */
@SuppressLint("StaticFieldLeak") // holds the application context only
object Player {
    private lateinit var app: Context
    private lateinit var audio: AudioManager
    private val main = Handler(Looper.getMainLooper())

    var rooms = listOf<File>()
        private set
    var roomMetas = mapOf<String, RoomMeta>()
        private set
    var room: File? = null
        private set
    var transients = listOf<File>()
        private set
    var transient: File? = null
        private set
    var transientMix = 100
        private set
    var computedOn = false
        private set
    var computedWidth = 4.2f
    var computedDepth = 5.2f
    var computedDistance = 1.6f
    var computedDecay = 0.22f
    /** The ears chosen, by id; null is "Recorded". Kept for every room. */
    var ears: String? = null
        private set
    /** Whether the room of now can take other ears. */
    var earsFit = false
        private set
    /** A room is being read; what plays is still the one before. */
    var loading = false
        private set
    val earChoices: List<EarChoice> by lazy { earRows(Native.earList()) }
    var bypass = false
        private set
    var preampDb: Int = DEFAULT_PREAMP_DB
        private set
    var feed: Feed? = null
        private set
    var playing = false
        private set
    var message = ""

    /** The files chosen last under "My music", and their names. */
    var music: Pair<List<Uri>, List<String>>? = null
        private set
    var streamUrl: String = DEFAULT_STREAM_URL
        private set
    var streamBufferMs: Int = DEFAULT_STREAM_BUFFER_MS
        private set
    var tvLeadMs: Int = DEFAULT_TV_LEAD_MS
        private set
    var meter = Meter()
        private set

    /** The screen, while it is visible. */
    var screen: (() -> Unit)? = null
        set(value) {
            field = value
            if (value != null) tickSoon()
        }
    var service: PlaybackService? = null

    private var run: FeedRun? = null
    private var devices = setOf<Int>()
    private var headphones = false
    private var focus: AudioFocusRequest? = null
    private val focusResume = FocusResume()
    /** The output is open in the way that keeps other apps from capturing it. */
    private var private = false
    private var closedXruns = 0L
    private var longestPermille = 0L
    private var cores = 0L
    private var ticking = false
    private var ticks = 0
    private lateinit var wake: PowerManager.WakeLock
    private var wifiLock: WifiManager.WifiLock? = null
    /** Reads and converts room files, one at a time and in the order asked. */
    private val loader = Executors.newSingleThreadExecutor { Thread(it, "rooms") }
    private var pending: Future<*>? = null
    @Volatile private var turn = 0
    /** What the engine has. */
    private var loaded: File? = null
    private var loadedEars: String? = null
    /** Picked by the owner: saved for the next start once it has loaded. */
    private var toKeep: File? = null

    private val attributes = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
        .build()

    fun init(context: Context) {
        if (::app.isInitialized) return
        app = context.applicationContext
        Silencer.of(app).freeLeft()
        SessionEq.of(app).freeLeft()
        val last = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            // An error here must not leave another app silent or equalised.
            try {
                Silencer.of(app).end()
                SessionEq.of(app).end()
            } finally {
                last?.uncaughtException(thread, error)
            }
        }
        audio = app.getSystemService(AudioManager::class.java)
        wake = app.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "headstage:playback")
        wake.setReferenceCounted(false)
        wifiLock = runCatching {
            app.applicationContext.getSystemService(WifiManager::class.java)
                ?.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "headstage:stream")
                ?.apply { setReferenceCounted(false) }
        }.getOrNull()
        copyRooms()
        scanRooms()
        scanTransients()

        val noisy = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) = interrupted("Headphones unplugged: paused")
        }
        val filter = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
        if (Build.VERSION.SDK_INT >= 33) {
            app.registerReceiver(noisy, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            app.registerReceiver(noisy, filter)
        }
        readDevices()
        audio.registerAudioDeviceCallback(
            object : AudioDeviceCallback() {
                override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = routeChanged()
                override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = routeChanged()
            },
            main,
        )
        if (Build.VERSION.SDK_INT >= 31) audio.addOnModeChangedListener(app.mainExecutor, ::modeChanged)
        // Kept, not cached: the correction must be there without a network.
        Eq.init(File(app.filesDir, "eq"))
        PlatformExt.init(app)
        val rawSavedStream = settings().getString(STREAM_URL, DEFAULT_STREAM_URL)
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: DEFAULT_STREAM_URL
        val defaultCandidates = parseCandidateUrls(DEFAULT_STREAM_URL)
        // Auto-upgrade legacy single-endpoint preference when the build provides a dual-path LAN+VPN list containing it.
        streamUrl = if (defaultCandidates.size > 1 && ',' !in rawSavedStream && rawSavedStream in defaultCandidates) {
            settings().edit().putString(STREAM_URL, DEFAULT_STREAM_URL).apply()
            DEFAULT_STREAM_URL
        } else {
            rawSavedStream
        }
        val savedBuf = settings().getInt(STREAM_BUFFER_MS, DEFAULT_STREAM_BUFFER_MS).coerceIn(60, 800)
        // Reset the one-off 450 ms diagnostic buffer back to snappy 180 ms on upgrade to dual-path v0.9.7.
        streamBufferMs = if (savedBuf >= 400 && settings().getInt("dual_path_migrated_ver", 0) < 21) {
            settings().edit().putInt(STREAM_BUFFER_MS, DEFAULT_STREAM_BUFFER_MS).putInt("dual_path_migrated_ver", 21).apply()
            DEFAULT_STREAM_BUFFER_MS
        } else {
            savedBuf
        }
        tvLeadMs = settings().getInt(TV_LEAD_MS, DEFAULT_TV_LEAD_MS).coerceIn(-1500, 2500)
        preampDb = settings().getInt(PREAMP_DB, DEFAULT_PREAMP_DB).coerceIn(MIN_PREAMP_DB, MAX_PREAMP_DB)
        Native.setPreampDb(preampDb.toFloat())
        bypass = settings().getBoolean(BYPASS, false)
        Native.setBypass(bypass)
        computedWidth = settings().getFloat(COMP_WIDTH, 4.2f).coerceIn(2.5f, 15.0f)
        computedDepth = settings().getFloat(COMP_DEPTH, 5.2f).coerceIn(2.5f, 15.0f)
        computedDistance = settings().getFloat(COMP_DIST, 1.6f).coerceIn(0.7f, 4.5f)
        computedDecay = settings().getFloat(COMP_DECAY, 0.22f).coerceIn(0.10f, 1.20f)
        val wantComputed = settings().getBoolean(COMP_ON, false)
        val saved = settings().getString(EARS, null)
        ears = earChoices.firstOrNull { it.id == saved }?.id
        transientMix = settings().getInt(TRANSIENT_MIX, 100).coerceIn(0, 100)
        val savedTr = settings().getString(TRANSIENT, null)
        savedTr?.let { trName -> transients.firstOrNull { it.name == trName }?.let { chooseTransient(it, transientMix) } }
        val chosen = settings().getString(ROOM, null)
        startRoom(chosen, rooms.map { it.name }, roomMetas)?.let { name -> selectRoom(rooms.first { it.name == name }) }
        if (wantComputed) {
            applyComputedStudio(true)
        }
    }

    private fun settings() = app.getSharedPreferences("settings", Context.MODE_PRIVATE)

    // Rooms

    private fun roomsFolder(): File =
        app.getExternalFilesDir("rooms") ?: File(app.filesDir, "rooms").apply { mkdirs() }

    /** Room files built into the app go to the rooms folder without blocking the UI thread on FUSE writes. */
    private fun copyRooms() {
        val folder = roomsFolder()
        val names = app.assets.list("rooms").orEmpty()
        if (names.isEmpty()) return
        val copiedVer = settings().getInt(BUNDLED_ROOMS_VER, 0)
        val missingOrUpgrade = copiedVer != BuildConfig.VERSION_CODE ||
            names.any { !File(folder, it).exists() }
        if (!missingOrUpgrade) return
        loader.submit {
            var allOk = true
            for (name in names) {
                val dst = File(folder, name)
                if (copiedVer == BuildConfig.VERSION_CODE && dst.exists() && dst.length() > 0L) continue
                try {
                    app.assets.open("rooms/$name").use { from ->
                        dst.outputStream().use { from.copyTo(it) }
                    }
                } catch (e: java.io.IOException) {
                    allOk = false
                    main.post { message = "Cannot copy room $name: ${e.message}" }
                }
            }
            if (allOk) {
                settings().edit().putInt(BUNDLED_ROOMS_VER, BuildConfig.VERSION_CODE).apply()
            }
            main.post {
                scanRooms()
                if (room == null) {
                    val chosen = settings().getString(ROOM, null)
                    startRoom(chosen, rooms.map { it.name }, roomMetas)
                        ?.let { rName -> rooms.firstOrNull { it.name == rName }?.let(::selectRoom) }
                }
                changed()
            }
        }
    }

    fun scanRooms() {
        val folder = roomsFolder()
        File(folder, "turns").mkdirs()
        val files = folder.listFiles { f -> f.isFile && f.name.endsWith(".wav", ignoreCase = true) }
            .orEmpty().associateBy { it.name }
        val metas = files.mapValues { roomMeta(it.value) }
        roomMetas = metas
        rooms = roomOrder(files.keys.toList(), metas).map { files.getValue(it) }
    }

    fun transientsFolder(): File =
        (app.getExternalFilesDir("transients") ?: File(app.filesDir, "transients")).apply { mkdirs() }

    fun scanTransients() {
        transients = transientsFolder().listFiles { f ->
            f.isFile && (f.name.endsWith(".irs", ignoreCase = true) || f.name.endsWith(".wav", ignoreCase = true))
        }.orEmpty().sortedBy { it.name.lowercase() }
    }

    fun chooseTransient(file: File?, mixPercent: Int = transientMix) {
        val cleanMix = mixPercent.coerceIn(0, 100)
        transient = file
        transientMix = cleanMix
        loader.submit {
            val err = Native.setTransient(file?.path, cleanMix / 100f)
            main.post {
                if (err != null) {
                    message = "${file?.name ?: "Transient"}: $err"
                    transient = null
                } else {
                    settings().edit()
                        .putString(TRANSIENT, file?.name)
                        .putInt(TRANSIENT_MIX, cleanMix)
                        .apply()
                    PlatformExt.notifyDspParametersChanged()
                }
                changed()
            }
        }
        changed()
    }

    fun applyComputedStudio(on: Boolean) {
        computedOn = on
        settings().edit()
            .putBoolean(COMP_ON, on)
            .putFloat(COMP_WIDTH, computedWidth)
            .putFloat(COMP_DEPTH, computedDepth)
            .putFloat(COMP_DIST, computedDistance)
            .putFloat(COMP_DECAY, computedDecay)
            .apply()
        if (!on) {
            selectRoom(room)
            return
        }
        val w = computedWidth
        val d = computedDepth
        val dist = computedDistance
        val dec = computedDecay
        val whose = ears
        loader.submit {
            val err = Native.setComputedRoom(w, d, dist, dec, whose)
            main.post {
                if (err != null) {
                    message = "Adjustable studio: $err"
                    computedOn = false
                } else {
                    PlatformExt.notifyDspParametersChanged()
                }
                changed()
            }
        }
        changed()
    }

    fun name(file: File?): String = if (file == null) app.getString(R.string.no_room) else roomLabel(file.name)

    /** A room the owner picked: loaded, and kept for the next start. */
    fun chooseRoom(file: File) {
        Measure.cancel("another room was chosen")
        computedOn = false
        settings().edit().putBoolean(COMP_ON, false).apply()
        toKeep = file
        selectRoom(file)
    }

    /** Whose ears to hear the rooms with; null is "Recorded". */
    fun chooseEars(id: String?) {
        // Also "Recorded" in a room that takes no others: the choice stays for the other rooms.
        if (id == heardEars(ears, earsFit)) return
        Measure.cancel("other ears were chosen")
        keepEars(id)
        selectRoom(room)
    }

    private fun keepEars(id: String?) {
        ears = id
        settings().edit().putString(EARS, id).apply()
    }

    private fun fits(file: File?) =
        file != null && Native.earsFit(file.name, roomMeta(file).angle ?: Float.NaN)

    /**
     * Shows [file] at once and reads it on the loading thread; the sound changes
     * over when it is ready. When the file cannot be used, the old room stays,
     * with a message. [done] hears which, unless another room was asked for
     * in the meantime.
     */
    fun selectRoom(file: File?, done: (Boolean) -> Unit = {}) {
        val mine = ++turn
        val whose = ears
        room = file
        earsFit = fits(file)
        loading = true
        message = ""
        pending = loader.submit {
            // A later request makes this one useless.
            if (mine != turn) return@submit
            val angle = file?.let { roomMeta(it).angle } ?: Float.NaN
            val error = Native.setRoom(file?.path, whose, angle)
            main.post {
                if (error == null) {
                    loaded = file
                    loadedEars = whose
                    PlatformExt.notifyDspParametersChanged()
                }
                if (mine != turn) return@post
                loading = false
                if (error != null) {
                    message = "${name(file)}: $error"
                    room = loaded
                    earsFit = fits(loaded)
                    keepEars(earsAfterFailure(ears, loadedEars, earsFit))
                    scanRooms()
                } else if (file != null && file == toKeep) {
                    settings().edit().putString(ROOM, file.name).apply()
                }
                // Another room may have been asked for since, by the measuring.
                if (file == toKeep) toKeep = null
                done(error == null)
                changed()
            }
        }
        changed()
    }

    fun useBypass(on: Boolean) {
        bypass = on
        Native.setBypass(on)
        settings().edit().putBoolean(BYPASS, on).apply()
        PlatformExt.notifyDspParametersChanged()
        changed()
    }

    fun clearOutputClip() {
        Native.clearOutputClip()
        meter = meter.copy(outputClipped = false, truePeakDb = -120f)
        changed()
    }

    fun hasSavedPreset(): Boolean = settings().getBoolean(PRESET_SAVED, false)

    fun savedPresetSummary(): String {
        if (!hasSavedPreset()) return "No snapshot saved yet (your active setup still auto-saves across restarts)."
        val p = settings()
        val comp = p.getBoolean("preset_comp_on", false)
        val rName = if (comp) "Adjustable studio" else p.getString("preset_room", null)?.let { n -> roomTitle(n, roomMetas[n]) } ?: "Default KU100 room"
        val gain = p.getInt("preset_preamp", DEFAULT_PREAMP_DB)
        val gStr = if (gain > 0) "+$gain dB" else "$gain dB"
        val earId = p.getString("preset_ears", null)
        val earStr = earChoices.firstOrNull { it.id == earId }?.name ?: "Recorded ears"
        return "$rName · $earStr · Gain $gStr"
    }

    fun saveUserPreset(sceneKey: String) {
        settings().edit()
            .putBoolean(PRESET_SAVED, true)
            .putString("preset_room", room?.name)
            .putString("preset_ears", ears)
            .putInt("preset_preamp", preampDb)
            .putBoolean("preset_bypass", bypass)
            .putString("preset_transient", transient?.name)
            .putInt("preset_transient_mix", transientMix)
            .putBoolean("preset_comp_on", computedOn)
            .putFloat("preset_comp_w", computedWidth)
            .putFloat("preset_comp_d", computedDepth)
            .putFloat("preset_comp_dist", computedDistance)
            .putFloat("preset_comp_dec", computedDecay)
            .putInt("preset_buf_ms", streamBufferMs)
            .putString("preset_scene", sceneKey)
            .apply()
        changed()
    }

    fun loadUserPreset(): String? {
        if (!hasSavedPreset()) return null
        val p = settings()
        setPreamp(p.getInt("preset_preamp", DEFAULT_PREAMP_DB))
        useBypass(p.getBoolean("preset_bypass", false))
        keepEars(p.getString("preset_ears", null))
        saveStreamBufferMs(p.getInt("preset_buf_ms", DEFAULT_STREAM_BUFFER_MS))
        val trName = p.getString("preset_transient", null)
        val trMix = p.getInt("preset_transient_mix", 100)
        val trFile = trName?.let { n -> transients.firstOrNull { it.name == n } }
        chooseTransient(trFile, trMix)
        computedWidth = p.getFloat("preset_comp_w", 4.2f)
        computedDepth = p.getFloat("preset_comp_d", 5.2f)
        computedDistance = p.getFloat("preset_comp_dist", 1.6f)
        computedDecay = p.getFloat("preset_comp_dec", 0.22f)
        val comp = p.getBoolean("preset_comp_on", false)
        val rName = p.getString("preset_room", null)
        rName?.let { n -> rooms.firstOrNull { it.name == n } }?.let { chooseRoom(it) }
        if (comp) applyComputedStudio(true)
        return p.getString("preset_scene", null)
    }

    fun loadFlagshipPreset(withH12Ears: Boolean = false) {
        useBypass(false)
        if (withH12Ears && earChoices.any { it.id == "H12" }) {
            keepEars("H12")
        } else {
            keepEars(null)
        }
        val ku100Default = rooms.firstOrNull { f ->
            val title = roomMetas[f.name]?.name.orEmpty()
            title.contains("KU100", ignoreCase = true) && title.contains("Listening", ignoreCase = true)
        } ?: rooms.firstOrNull()
        if (ku100Default != null) {
            chooseRoom(ku100Default)
        }
    }

    fun loadCr7TightPreset() {
        useBypass(false)
        val cr7 = rooms.firstOrNull { it.name.equals("CR7-Tight.wav", ignoreCase = true) } ?: rooms.firstOrNull()
        if (cr7 != null) {
            chooseRoom(cr7)
        }
    }

    fun setPreamp(db: Int) {
        val clean = db.coerceIn(MIN_PREAMP_DB, MAX_PREAMP_DB)
        if (preampDb == clean) return
        preampDb = clean
        Native.setPreampDb(clean.toFloat())
        settings().edit().putInt(PREAMP_DB, clean).apply()
        changed()
    }

    // Playback

    fun playMusic(files: List<Uri>, names: List<String>) {
        music = files to names
        play(FileFeed(app, files, names, ::report))
    }

    fun saveStreamUrl(url: String) {
        val clean = url.trim().ifEmpty { DEFAULT_STREAM_URL }
        streamUrl = clean
        settings().edit().putString(STREAM_URL, clean).apply()
        changed()
    }

    fun saveStreamBufferMs(ms: Int) {
        val clean = ms.coerceIn(60, 800)
        if (streamBufferMs == clean) return
        streamBufferMs = clean
        settings().edit().putInt(STREAM_BUFFER_MS, clean).apply()
        if (feed is StreamFeed && playing) {
            playStream(streamUrl)
        } else {
            changed()
        }
    }

    fun playStream(url: String = streamUrl) {
        saveStreamUrl(url)
        play(StreamFeed(streamUrl, bufferMs = streamBufferMs, onStatus = ::noteChanged))
    }

    private fun tvBaseUrls(): List<String> =
        parseCandidateUrls(DEFAULT_TV_STREAM_URL).map { raw ->
            val idx = raw.indexOf("/stream")
            if (idx > 0) raw.substring(0, idx) else raw.trimEnd('/')
        }.ifEmpty { listOf("http://127.0.0.1:39532") }

    fun playTvCompanionStream() {
        // Sync saved read-ahead offset before/while opening dual-path LAN + VPN 7.1 stream
        updateTvLeadMs(tvLeadMs)
        playStream(DEFAULT_TV_STREAM_URL)
    }

    fun updateTvLeadMs(ms: Int, onDone: ((String) -> Unit)? = null) {
        val clean = ms.coerceIn(-1500, 2500)
        tvLeadMs = clean
        settings().edit().putInt(TV_LEAD_MS, clean).apply()
        changed()
        val bases = tvBaseUrls()
        Thread {
            var finalMsg: String? = null
            for ((idx, base) in bases.withIndex()) {
                try {
                    val conn = (java.net.URL("$base/offset").openConnection() as java.net.HttpURLConnection).apply {
                        requestMethod = "POST"
                        connectTimeout = if (idx < bases.lastIndex) 800 else 1_800
                        readTimeout = 2_000
                        doOutput = true
                        setRequestProperty("Content-Type", "application/json")
                    }
                    val payload = "{\"lead_ms\":$clean}".toByteArray(Charsets.UTF_8)
                    conn.outputStream.use { it.write(payload) }
                    val code = conn.responseCode
                    conn.disconnect()
                    val sign = if (clean >= 0) "+$clean ms read-ahead" else "$clean ms delay"
                    finalMsg = if (code == 200) "Lip-sync locked: $sign" else "Saved locally ($sign); TV relay HTTP $code"
                    break
                } catch (_: Exception) {
                    continue
                }
            }
            val msg = finalMsg ?: run {
                val sign = if (clean >= 0) "+$clean ms" else "$clean ms"
                "Saved locally ($sign)"
            }
            if (onDone != null) main.post { onDone(msg) }
        }.start()
    }

    fun fetchTvStatus(onDone: (String) -> Unit) {
        val bases = tvBaseUrls()
        Thread {
            var summary: String? = null
            for ((idx, base) in bases.withIndex()) {
                try {
                    val conn = (java.net.URL("$base/status").openConnection() as java.net.HttpURLConnection).apply {
                        requestMethod = "GET"
                        connectTimeout = if (idx < bases.lastIndex) 800 else 1_800
                        readTimeout = 2_000
                    }
                    val text = conn.inputStream.bufferedReader().use { it.readText() }
                    conn.disconnect()
                    val obj = org.json.JSONObject(text)
                    val title = obj.optString("title", "")
                    val playingTv = obj.optBoolean("playing", false)
                    val pausedTv = obj.optBoolean("paused", false)
                    val codec = obj.optString("audio_codec", "")
                    val ch = obj.optInt("audio_channels", 0)
                    val posS = obj.optDouble("tv_position_s", 0.0).toInt()
                    val mm = posS / 60
                    val ss = posS % 60
                    val chLabel = when (ch) {
                        8 -> "7.1"
                        6 -> "5.1"
                        2 -> "2.0"
                        else -> "${ch}ch"
                    }
                    summary = when {
                        title.isNotEmpty() && playingTv ->
                            "Playing on TV: $title · $codec $chLabel → Discrete 7.1 (${"%d:%02d".format(java.util.Locale.US, mm, ss)})"
                        title.isNotEmpty() && pausedTv ->
                            "Paused on TV: $title · $codec $chLabel (${"%d:%02d".format(java.util.Locale.US, mm, ss)})"
                        else ->
                            "TV relay ready · Start any movie/show on Jellyfin TV and mute TV speakers"
                    }
                    break
                } catch (_: Exception) {
                    continue
                }
            }
            main.post { onDone(summary ?: "TV relay offline (${bases.first()})") }
        }.start()
    }

    fun playExtSource() {
        if (PlatformExt.available) {
            play(PlatformExt.createFeed(::noteChanged))
        }
    }

    fun play(source: Feed) {
        stopFeed()
        feed?.close()
        message = ""
        feed = source
        if (!source.takesFocus) dropFocus()
        val wantPrivate = !source.takesFocus
        if (Native.isOpen() && private != wantPrivate) {
            closeOutput()
        }
        playing = false
        resume()
    }

    private fun startFeed(source: Feed) {
        run = FeedRun(source, ::QueueSink, Native::finish) { mine, e ->
            main.post {
                if (run === mine) {
                    message = e.message ?: e.javaClass.simpleName
                    stop()
                }
            }
        }
    }

    private fun stopFeed() {
        run?.end()
        run = null
        Native.flush() // fades out first
    }

    /** A note from a source that carries on. */
    fun report(text: String) {
        main.post {
            message = text
            changed()
        }
    }

    fun resume() {
        val source = feed ?: return
        if (playing) return
        val free = if (!source.takesFocus) audio.mode == AudioManager.MODE_NORMAL else takeFocus()
        if (!free) {
            message = if (!source.takesFocus) "Not during a call. Tap Play after it." else "Another app holds the sound"
            changed()
            return
        }
        if (!source.usesNativeOutput) {
            closeOutput()
        } else if (!startOutput(!source.takesFocus)) {
            return
        }
        if (run == null) startFeed(source)
        Native.setPlaying(true)
        message = ""
        playing = true
        focusResume.forget()
        wake.acquire()
        if (source is StreamFeed) {
            runCatching { wifiLock?.acquire() }
        } else {
            runCatching { if (wifiLock?.isHeld == true) wifiLock?.release() }
        }
        if (service == null) {
            app.startForegroundService(Intent(app, PlaybackService::class.java))
        }
        tickSoon()
        changed()
    }

    private fun startOutput(captures: Boolean): Boolean {
        if (Native.isOpen() && private == captures && Native.start() == null) return true
        closeOutput()
        private = captures
        // Never block the main UI thread on pending?.get(): the lock-free Rust mixer smoothly
        // crossfades the room in as soon as the background 'rooms' loader publishes FilterSet.
        val error = Native.open(private) ?: Native.start()
        if (error != null) {
            message = error
            closeOutput()
            changed()
        }
        return error == null
    }

    private fun closeOutput() {
        closedXruns += Native.xruns()
        Native.close()
    }

    fun pause() {
        focusResume.forget()
        hold()
    }

    private fun hold() {
        if (!playing) return
        playing = false
        Native.setPlaying(false)
        // Ends the capture or live socket and gives other apps their own sound back.
        if (feed?.stopOnPause == true) stopFeed()
        // Give the fade time to be heard before the stream stops.
        main.postDelayed({
            if (!playing) {
                Native.pause()
                wake.release()
                runCatching { if (wifiLock?.isHeld == true) wifiLock?.release() }
            }
        }, 100)
        changed()
    }

    /** `hurry`: Android may kill the app at any moment. */
    fun stop(hurry: Boolean = false) {
        if (hurry) feed?.hurry()
        pause()
        stopFeed()
        feed?.close()
        feed = null
        // The faded end is still in the output buffer: let it be heard.
        main.postDelayed({
            if (feed == null) {
                closeOutput()
                wake.release()
                runCatching { if (wifiLock?.isHeld == true) wifiLock?.release() }
            }
        }, 100)
        dropFocus()
        service?.finish()
        changed()
    }

    private fun interrupted(why: String) {
        if (!focusResume.unplugged(playing)) return
        message = why
        feed?.unplugged()
        pause()
        changed()
    }

    // Focus and routes

    /** Sound without focus (capture or live stream) notices a phone call here. */
    private fun modeChanged(mode: Int) {
        if (feed?.takesFocus != false) return
        when (onMode(mode == AudioManager.MODE_NORMAL, playing, focusResume.pending)) {
            CallAction.HOLD -> {
                focusResume.lostForAWhile(playing)
                hold()
            }
            CallAction.RESUME -> resume()
            CallAction.NOTHING -> {}
        }
    }

    /** Android or the user ended the capture. */
    fun captureEnded(source: Feed) {
        if (feed !== source) return
        message = "The capture was ended. Tap Other apps to start it again."
        stop()
    }

    fun noteChanged() {
        main.post(::changed)
    }

    private fun takeFocus(): Boolean {
        if (focus != null) return true
        val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(attributes)
            .setOnAudioFocusChangeListener({ change ->
                when (change) {
                    AudioManager.AUDIOFOCUS_LOSS -> {
                        dropFocus()
                        pause()
                    }
                    AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                        focusResume.lostForAWhile(playing)
                        hold()
                    }
                    AudioManager.AUDIOFOCUS_GAIN -> if (focusResume.pending) resume()
                }
            }, main)
            .build()
        if (audio.requestAudioFocus(request) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return false
        focus = request
        return true
    }

    private fun dropFocus() {
        focus?.let { audio.abandonAudioFocusRequest(it) }
        focus = null
    }

    private fun readDevices() {
        val now = audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
        devices = now.map { it.id }.toSet()
        headphones = now.any { it.type in HEADPHONES }
    }

    private fun routeChanged() {
        val before = devices
        val had = headphones
        readDevices()
        if (devices == before) return
        if (had && !headphones) interrupted("Headphones unplugged: paused")
        if (Native.isOpen()) main.postDelayed({ reopen() }, 200)
    }

    private fun reopen() {
        if (!Native.isOpen()) return
        closeOutput()
        val error = Native.open(private) ?: if (playing) Native.start() else null
        if (error != null) {
            message = error
            closeOutput()
            pause()
        }
        changed()
    }

    // Meters

    private fun tickSoon() {
        if (ticking) return
        ticking = true
        ticks = 0
        main.postDelayed(::tick, TICK_MS)
    }

    private fun tick() {
        ticking = false
        var stats = takeStats()
        if (stats.lost) {
            reopen()
            stats = takeStats()
        }
        if (++ticks % (1000 / TICK_MS.toInt()) == 0) {
            read(stats)
            Measure.tick()
            changed()
        }
        if (playing || screen != null) {
            ticking = true
            main.postDelayed(::tick, TICK_MS)
        }
    }

    /** A reading resets the native maxima, so every reading is kept here. */
    private fun takeStats() = Stats().also {
        longestPermille = maxOf(longestPermille, it.maxPermille)
        cores = cores or it.coreMask
    }

    private fun read(stats: Stats) {
        val wall = SystemClock.elapsedRealtimeNanos()
        val cpu = Process.getElapsedCpuTime()
        val last = meter
        // After a gap in the readings the previous one is too old to use.
        val span = (wall - last.wallNs).takeIf { last.wallNs != 0L && it < 3_000_000_000L }
        meter = Meter(
            engine = span?.let { 100.0 * (stats.engineNs - last.engineNs) / it } ?: 0.0,
            app = span?.let { 100.0 * (cpu - last.cpuMs) * 1e6 / it } ?: 0.0,
            longest = longestPermille / 10.0,
            missed = closedXruns + stats.xruns,
            bufferMs = stats.bufferFrames / 48.0,
            coreMask = cores,
            lastCore = if (cores == 0L) -1 else stats.lastCore,
            clockMhz = if (cores == 0L) null else clock(stats.lastCore),
            limiting = Native.limiterActive(),
            limited = Native.limitedFrames(),
            truePeakDb = Native.outputTruePeakDb(),
            outputClipped = Native.outputClipped(),
            gaps = stats.starved,
            open = stats.open,
            delayMs = feed?.delayFrames?.let { (it + Native.outputDelay()) / 48.0 },
            heard = feed?.heard ?: true,
            engineNs = stats.engineNs,
            cpuMs = cpu,
            wallNs = wall,
        )
        longestPermille = 0
        cores = 0
    }

    private fun clock(core: Int): Int? = try {
        val khz = File("/sys/devices/system/cpu/cpu$core/cpufreq/scaling_cur_freq").readText().trim().toInt()
        // Some kernels, the emulator's among them, answer 0.
        (khz / 1000).takeIf { it > 0 }
    } catch (_: java.io.IOException) {
        null
    } catch (_: NumberFormatException) {
        null
    }

    private fun changed() {
        screen?.invoke()
        service?.show()
    }

    private const val TICK_MS = 200L
    private const val ROOM = "room"
    private const val EARS = "ears"
    private const val TRANSIENT = "transient"
    private const val TRANSIENT_MIX = "transient_mix"
    private const val STREAM_URL = "stream_url"
    private const val STREAM_BUFFER_MS = "stream_buffer_ms"
    private const val PREAMP_DB = "preamp_db"
    private const val BYPASS = "bypass"
    private const val COMP_ON = "comp_on"
    private const val COMP_WIDTH = "comp_width"
    private const val COMP_DEPTH = "comp_depth"
    private const val COMP_DIST = "comp_dist"
    private const val COMP_DECAY = "comp_decay"
    private const val PRESET_SAVED = "user_preset_saved"
    private const val TV_LEAD_MS = "tv_lead_ms"
    private const val BUNDLED_ROOMS_VER = "bundled_rooms_ver"
    const val MIN_PREAMP_DB = -6
    const val MAX_PREAMP_DB = 12
    const val DEFAULT_PREAMP_DB = 6
    const val DEFAULT_STREAM_BUFFER_MS = 180
    const val DEFAULT_TV_LEAD_MS = 260
    const val DEFAULT_STREAM_URL: String = BuildConfig.DEFAULT_STREAM_URL
    const val DEFAULT_TV_STREAM_URL: String = BuildConfig.DEFAULT_TV_STREAM_URL
    const val LOCAL_STREAM_URL = "http://127.0.0.1:47902/stream"
    private val HEADPHONES = setOf(
        AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
        AudioDeviceInfo.TYPE_WIRED_HEADSET,
        AudioDeviceInfo.TYPE_USB_HEADSET,
        AudioDeviceInfo.TYPE_USB_DEVICE,
        AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
        26, // TYPE_BLE_HEADSET, named from Android 12
    )
}
