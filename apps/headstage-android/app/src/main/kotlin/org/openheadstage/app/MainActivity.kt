package org.openheadstage.app

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.content.res.Configuration
import android.graphics.drawable.Icon
import android.media.AudioManager
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.view.Menu
import android.view.View
import android.widget.PopupMenu
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream

/** The first `most` bytes, or all there are. InputStream.readNBytes needs Android 13. */
private fun InputStream.readUpTo(most: Int): ByteArray {
    val all = ByteArrayOutputStream()
    val part = ByteArray(1 shl 16)
    while (all.size() < most) {
        val n = read(part, 0, minOf(part.size, most - all.size()))
        if (n < 0) break
        all.write(part, 0, n)
    }
    return all.toByteArray()
}

class MainActivity : Activity(), Actions {
    private lateinit var screen: Screen
    private lateinit var sheets: Sheets
    private lateinit var audio: AudioManager
    private var style = Style.STUDIO
    private var studioScene = StudioScene.MASTERING
    private var idleTab = ActiveSource.STREAM

    val chosenStudioScene: StudioScene
        get() = studioScene

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        Player.init(this)
        HeadTracker.init(this)
        HeadTracker.onUpdate = ::refresh
        audio = getSystemService(AudioManager::class.java)
        // The volume keys move the volume of the sound, playing or not.
        volumeControlStream = AudioManager.STREAM_MUSIC
        sheets = Sheets(this)
        style = styleOf(settings().getString(STYLE, null))
        studioScene = sceneOf(settings().getString(STUDIO_SCENE, null))
        build()
        state?.getString(SHEET)?.let { sheets.show(Sheets.Kind.valueOf(it)) }
        if (state == null) handle(intent)
    }

    override fun onSaveInstanceState(state: Bundle) {
        super.onSaveInstanceState(state)
        sheets.open?.let { state.putString(SHEET, it.name) }
    }

    private fun otherAppPlaysLocally(): Boolean = runCatching {
        val mediaStreams = audio.activePlaybackConfigurations.count { cfg ->
            val u = cfg.audioAttributes.usage
            u == android.media.AudioAttributes.USAGE_MEDIA || u == android.media.AudioAttributes.USAGE_UNKNOWN
        }
        // 1 active AAudio stream is Open Headstage itself; >= 2 means another app plays directly on the phone.
        mediaStreams >= 2
    }.getOrDefault(false)

    private fun settings() = getSharedPreferences("settings", MODE_PRIVATE)

    private fun build() {
        val landscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        screen = Screen(this, style, landscape, this)
        setContentView(screen.root)
        refresh()
    }

    private fun refresh() {
        val feed = Player.feed
        val isExt = PlatformExt.isExtFeed(feed)
        val captures = feed as? CaptureFeed
        val stream = feed as? StreamFeed
        val names = Player.music?.second.orEmpty()
        val activeSource = when {
            isExt -> ActiveSource.EXT
            captures != null -> ActiveSource.APPS
            stream != null -> ActiveSource.STREAM
            feed != null -> ActiveSource.MUSIC
            else -> idleTab
        }
        val track = when {
            isExt -> PlatformExt.track(Player.playing)
            captures != null -> captureTrack(Player.playing, captures.names)
            stream != null -> streamTrack(Player.playing, stream.statusLine)
            feed is TuneFeed -> tuneTrack(Player.playing)
            activeSource == ActiveSource.STREAM -> streamIdleTrack()
            activeSource == ActiveSource.EXT -> PlatformExt.track(false)
            else -> musicTrack(Player.playing, feed != null, names)
        }
        val roomId = if (Player.computedOn) COMPUTED_ROOM_ID else Player.room?.name
        val roomKind = if (Player.computedOn) "nearfield" else roomId?.let { Player.roomMetas[it]?.kind }
        val resolvedScene = resolveStudioScene(studioScene, roomId, roomKind)
        val streamSilentNotice = if (stream != null && Player.playing && stream.silentForOver2s && otherAppPlaysLocally()) {
            Notice(
                "Sound is playing directly on this phone",
                "Your Audio server is connected, but only silence is arriving from it. Open your music player's speaker / Devices menu and pick your Audio server instead of This phone so sound routes through the 3D room and headphone EQ.",
                dimmed = true,
            )
        } else {
            null
        }
        val (bass, treble) = Eq.tone
        screen.show(
            Shown(
                room = roomId,
                rooms = Player.rooms.map { it.name },
                scene = resolvedScene,
                bypass = Player.bypass,
                source = activeSource,
                track = track,
                playing = Player.playing,
                notice = captures?.takeIf { Player.playing }?.notice ?: streamSilentNotice,
                message = Player.message,
                volume = audio.getStreamVolume(AudioManager.STREAM_MUSIC),
                volumeMax = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC),
                preampDb = Player.preampDb,
                limiting = Player.meter.limiting,
                outputClipped = Player.meter.outputClipped,
                truePeakDb = Player.meter.truePeakDb,
                headphones = Eq.words,
                ears = listOfNotNull(
                    earsWords(Player.ears, Player.earChoices, Player.earsFit),
                    HeadTracker.shortBadge(),
                ).joinToString(" · "),
                tone = toneSign(bass, treble),
                toneSpoken = toneSignSpoken(bass, treble),
                covered = sheets.open != null,
            ),
        )
        sheets.refresh()
    }

    // What the screen asks for

    override fun details() = sheets.show(Sheets.Kind.DETAILS)

    override fun allRooms() {
        Player.scanRooms()
        sheets.show(Sheets.Kind.ROOMS)
    }

    override fun headphones() {
        Eq.search("")
        sheets.show(Sheets.Kind.HEADPHONES)
    }

    override fun ears() = sheets.show(Sheets.Kind.EARS)

    override fun tone() {
        sheets.toSliders = true
        headphones()
    }

    /** A CSV file for a new target. Any type: phones do not agree on what a CSV file is. */
    fun pickTarget() {
        val pick = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*")
        startActivityForResult(pick, TARGET)
    }

    fun pickTransient() {
        val pick = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*")
        startActivityForResult(pick, TRANSIENT_PICK)
    }

    private fun readTransient(uri: Uri) {
        val rawTitle = displayName(uri)
        val clean = rawTitle.replace(Regex("[/\\\\:\\u0000]"), "_")
        if (!(clean.endsWith(".irs", true) || clean.endsWith(".wav", true))) {
            say("\"$clean\" must end with .irs or .wav")
            return
        }
        Thread {
            try {
                val bytes = contentResolver.openInputStream(uri)?.use { it.readUpTo((64 shl 20) + 1) }
                if (bytes == null || bytes.size > (64 shl 20)) {
                    runOnUiThread { say("\"$clean\" could not be read or exceeds 64 MB") }
                    return@Thread
                }
                val dest = java.io.File(Player.transientsFolder(), clean)
                dest.writeBytes(bytes)
                runOnUiThread {
                    Player.scanTransients()
                    Player.chooseTransient(dest)
                    sheets.refresh()
                }
            } catch (e: IOException) {
                runOnUiThread { say("\"$clean\" could not be copied: ${e.message}") }
            } catch (e: SecurityException) {
                runOnUiThread { say("\"$clean\" could not be opened") }
            }
        }.start()
    }

    private fun readTarget(uri: Uri) {
        val title = displayName(uri)
        fun refuse(why: String) = runOnUiThread { Eq.fail("\"$title\" cannot be used as a target: $why.") }
        Thread {
            try {
                val bytes = contentResolver.openInputStream(uri)?.use { it.readUpTo(MOST_BYTES + 1) }
                when {
                    bytes == null -> refuse("it cannot be opened")
                    bytes.size > MOST_BYTES -> refuse("it is far too long")
                    else -> runOnUiThread {
                        Eq.file = Eq.TargetFile(targetName(title), String(bytes, Charsets.UTF_8))
                        sheets.show(Sheets.Kind.IMPORT)
                    }
                }
            } catch (e: IOException) {
                refuse("it cannot be read")
            } catch (e: SecurityException) {
                refuse("it cannot be read")
            }
        }.start()
    }

    override fun more(anchor: View) {
        val menu = PopupMenu(this, anchor)
        val items = menu.menu
        items.add(STYLES, STUDIO, Menu.NONE, "Studio seat").isChecked = style == Style.STUDIO
        items.add(STYLES, ABOVE, Menu.NONE, "From above").isChecked = style == Style.ABOVE
        items.setGroupCheckable(STYLES, true, true)
        items.add(Menu.NONE, PRESETS_MENU, Menu.NONE, "Presets (Save / Load)…")
        items.add(Menu.NONE, HEAD_TRACKING_MENU, Menu.NONE, "360° Head tracking (Phone IMU)…")
        items.add(Menu.NONE, SCENE_MENU, Menu.NONE, "Studio picture…")
        items.add(Menu.NONE, STREAM_MENU, Menu.NONE, "Audio server setup…")
        items.add(Menu.NONE, ROOMS, Menu.NONE, "All rooms")
        items.add(Menu.NONE, TRANSIENTS, Menu.NONE, "Transient response (.irs)")
        items.add(Menu.NONE, COMPUTED, Menu.NONE, "Adjustable studio")
        items.add(Menu.NONE, PAPERS_MENU, Menu.NONE, "Papers & mastering guide…")
        items.add(Menu.NONE, CHANGELOG_MENU, Menu.NONE, "What's new (Changelog)…")
        items.add(Menu.NONE, FEEDBACK_MENU, Menu.NONE, "Report bug / Request feature…")
        items.add(Menu.NONE, TUNE, Menu.NONE, "Play the test tune")
        if (getSystemService(ShortcutManager::class.java).isRequestPinShortcutSupported) {
            items.add(Menu.NONE, PIN, Menu.NONE, "Add to home screen")
        }
        if (PlatformExt.available) {
            items.add(Menu.NONE, EXT_MENU, Menu.NONE, PlatformExt.menuTitle)
        }
        items.add(Menu.NONE, ABOUT, Menu.NONE, "About and credits")
        menu.setOnMenuItemClickListener {
            when (it.itemId) {
                STUDIO -> look(Style.STUDIO)
                ABOVE -> look(Style.ABOVE)
                PRESETS_MENU -> sheets.show(Sheets.Kind.PRESETS)
                HEAD_TRACKING_MENU -> sheets.show(Sheets.Kind.HEAD_TRACKING)
                SCENE_MENU -> sheets.show(Sheets.Kind.SCENE)
                PAPERS_MENU -> sheets.show(Sheets.Kind.PAPERS)
                CHANGELOG_MENU -> sheets.show(Sheets.Kind.CHANGELOG)
                FEEDBACK_MENU -> sheets.show(Sheets.Kind.FEEDBACK)
                EXT_MENU -> extSetup()
                ROOMS -> allRooms()
                STREAM_MENU -> streamSettings()
                TRANSIENTS -> sheets.show(Sheets.Kind.TRANSIENTS)
                COMPUTED -> sheets.show(Sheets.Kind.STUDIO)
                TUNE -> {
                    Measure.cancel("another sound was chosen")
                    Player.play(TuneFeed())
                }
                PIN -> pin()
                ABOUT -> sheets.show(Sheets.Kind.ABOUT)
            }
            true
        }
        menu.show()
    }

    fun chooseStudioScene(chosen: StudioScene) {
        studioScene = chosen
        settings().edit().putString(STUDIO_SCENE, chosen.key).apply()
        refresh()
    }

    private fun look(chosen: Style) {
        if (chosen == style) return
        style = chosen
        settings().edit().putString(STYLE, chosen.key).apply()
        build()
    }

    private fun pin() {
        val shortcut = ShortcutInfo.Builder(this, "open")
            .setShortLabel(getString(R.string.app_name))
            .setIcon(Icon.createWithResource(this, R.mipmap.ic_launcher))
            .setIntent(Intent(this, MainActivity::class.java).setAction(Intent.ACTION_MAIN))
            .build()
        getSystemService(ShortcutManager::class.java).requestPinShortcut(shortcut, null)
    }

    override fun room(file: String) {
        Player.rooms.firstOrNull { it.name == file }?.let(Player::chooseRoom)
    }

    override fun step(by: Int) {
        nextRoom(Player.room?.name, Player.rooms.map { it.name }, by)?.let(::room)
    }

    override fun bypass(on: Boolean) {
        Measure.cancel("bypass was changed")
        Player.useBypass(on)
    }

    override fun volume(level: Int) {
        try {
            audio.setStreamVolume(AudioManager.STREAM_MUSIC, level, 0)
        } catch (_: SecurityException) {
            // Do not disturb can forbid it; the slider goes back at the next refresh.
        }
    }

    override fun preamp(db: Int) {
        Player.setPreamp(db)
    }

    override fun clearClip() {
        Player.clearOutputClip()
        refresh()
    }

    override fun dismissMessage() {
        Player.message = ""
        refresh()
    }

    override fun extSource() {
        if (!PlatformExt.available) return
        idleTab = ActiveSource.EXT
        if (PlatformExt.isReady()) {
            if (!PlatformExt.isExtFeed(Player.feed)) {
                Measure.cancel("another sound was chosen")
                Player.playExtSource()
            } else if (!Player.playing) {
                Player.resume()
            } else {
                extSetup()
            }
        } else {
            if (Player.feed != null && !PlatformExt.isExtFeed(Player.feed)) {
                Measure.cancel("another sound was chosen")
                Player.stop()
            }
            refresh()
            extSetup()
        }
    }

    override fun extSetup() {
        if (!PlatformExt.available) return
        PlatformExt.refreshAsync()
        sheets.show(Sheets.Kind.EXT)
    }

    fun exportExtPackage() {
        if (!PlatformExt.available) return
        val save = Intent(Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("application/zip")
            .putExtra(Intent.EXTRA_TITLE, PlatformExt.exportPackageTitle())
        startActivityForResult(save, EXT_PACKAGE_SAVE)
    }

    /** Own files: ends a capture or live stream, and asks for files when none are chosen. */
    override fun music() {
        idleTab = ActiveSource.MUSIC
        if (Player.feed is CaptureFeed || Player.feed is StreamFeed || PlatformExt.isExtFeed(Player.feed)) {
            Measure.cancel("another sound was chosen")
            Player.stop()
        }
        refresh()
        if (Player.music == null) chooseFiles()
    }

    override fun stream() {
        idleTab = ActiveSource.STREAM
        val current = Player.feed as? StreamFeed
        when {
            current == null -> {
                Measure.cancel("another sound was chosen")
                Player.playStream()
            }
            !Player.playing -> Player.resume()
            else -> streamSettings()
        }
    }

    override fun streamSettings() = sheets.show(Sheets.Kind.STREAM)

    override fun otherApps() {
        idleTab = ActiveSource.APPS
        when (onOtherAppsTap(Player.feed?.captures == true, Player.playing)) {
            OtherAppsTap.ASK -> capture()
            OtherAppsTap.RESUME -> Player.resume()
            OtherAppsTap.NOTHING -> {}
        }
    }

    override fun play() {
        val music = Player.music
        when {
            Player.playing -> Player.pause()
            Player.feed != null -> Player.resume()
            idleTab == ActiveSource.STREAM -> Player.playStream()
            idleTab == ActiveSource.EXT -> extSource()
            music != null -> Player.playMusic(music.first, music.second)
            else -> chooseFiles()
        }
    }

    override fun chooseFiles() {
        val pick = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("audio/*")
            .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        startActivityForResult(pick, OPEN)
    }

    /** Sound from other apps: what is missing first, then Android's own question. */
    private fun capture() {
        val has = { name: String -> checkSelfPermission(name) == PackageManager.PERMISSION_GRANTED }
        when (missing(Build.VERSION.SDK_INT, has(Manifest.permission.DUMP), has(Manifest.permission.RECORD_AUDIO))) {
            Missing.ANDROID -> say("Sound from other apps needs Android 12 or newer")
            Missing.DUMP -> AlertDialog.Builder(this)
                .setTitle(R.string.setup)
                .setMessage(getString(R.string.setup_text, getString(R.string.grant)))
                .setPositiveButton(R.string.copy) { _, _ ->
                    getSystemService(ClipboardManager::class.java)
                        .setPrimaryClip(ClipData.newPlainText(null, getString(R.string.grant)))
                }
                .setNegativeButton(R.string.close, null)
                .show()
                .apply {
                    // Sentence case, as everywhere else.
                    getButton(AlertDialog.BUTTON_POSITIVE).isAllCaps = false
                    getButton(AlertDialog.BUTTON_NEGATIVE).isAllCaps = false
                }
            Missing.RECORD -> requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), CAPTURE)
            Missing.NOTHING -> {
                val manager = getSystemService(MediaProjectionManager::class.java)
                // The whole screen, not one app: with one app, Android would
                // end the capture when that app closes.
                val question = if (Build.VERSION.SDK_INT >= 34) {
                    manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
                } else {
                    manager.createScreenCaptureIntent()
                }
                startActivityForResult(question, CAPTURE)
            }
        }
    }

    private fun say(text: String) {
        Player.message = text
        refresh()
    }

    override fun onRequestPermissionsResult(request: Int, names: Array<out String>, results: IntArray) {
        if (request != CAPTURE) return
        if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            capture()
        } else {
            say("Not started: Android lets an app take sound only with the recording permission. If it does not ask again, allow Microphone for Open Headstage in the phone's settings. The microphone is not used.")
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    /** `am start -n <package>/.MeasureStart -a <package>.MEASURE [--ei seconds 15]` */
    private fun handle(intent: Intent) {
        val asked = { command: String -> adbCommand(command, intent.action, intent.component?.className, intent.flags) }
        if (BuildConfig.PROBE) {
            if (asked("PROBE")) Probe.start(this, intent.getIntExtra("seconds", 10).coerceIn(1, 60))
            if (asked("STREAM")) Player.playStream()
            if (asked("ROOM")) {
                val target = intent.getStringExtra("file").orEmpty()
                if (target == "COMPUTED") {
                    Player.applyComputedStudio(true)
                } else {
                    Player.rooms.firstOrNull { it.name == target }?.let(Player::chooseRoom)
                }
            }
            if (asked("BYPASS")) Player.useBypass(intent.getBooleanExtra("on", false))
            if (asked("STOP")) Player.stop()
        }
        if (asked("MEASURE")) {
            val seconds = intent.getIntExtra("seconds", 15)
            // Posted so that the window is up before the service starts.
            window.decorView.post {
                Measure.start(this, seconds)
                details()
            }
        }
        // Used once.
        setIntent(Intent(this, javaClass))
    }

        override fun onStart() {
        super.onStart()
        Player.scanRooms()
        Player.scanTransients()
        Player.screen = ::refresh
        refresh()
    }

    override fun onStop() {
        super.onStop()
        Player.screen = null
    }

    override fun onDestroy() {
        if (HeadTracker.onUpdate != null) HeadTracker.onUpdate = null
        sheets.close()
        super.onDestroy()
    }

    @Deprecated("Activity has no other way without a support library")
    override fun onActivityResult(request: Int, code: Int, data: Intent?) {
        if (request == CAPTURE) {
            if (code == RESULT_OK && data != null) {
                Measure.cancel("another sound was chosen")
                PlaybackService.capture(this, data)
            } else {
                say("Not started: Android's question was not accepted")
            }
            return
        }
        if (request == TARGET) {
            if (code == RESULT_OK) data?.data?.let(::readTarget)
            return
        }
        if (request == TRANSIENT_PICK) {
            if (code == RESULT_OK) data?.data?.let(::readTransient)
            return
        }
        if (request == EXT_PACKAGE_SAVE) {
            if (code == RESULT_OK) data?.data?.let { uri -> PlatformExt.writeExportPackage(this, uri, ::say) }
            return
        }
        if (request != OPEN || code != RESULT_OK || data == null) return
        val clip = data.clipData
        val files = if (clip != null) {
            (0 until clip.itemCount).map { clip.getItemAt(it).uri }
        } else {
            listOfNotNull(data.data)
        }
        if (files.isEmpty()) return
        Measure.cancel("another sound was chosen")
        Player.playMusic(files, files.map(::displayName))
    }

    private fun displayName(uri: Uri): String = try {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    } catch (_: RuntimeException) {
        null
    } ?: uri.lastPathSegment ?: "a file"

    private companion object {
        const val OPEN = 1
        const val CAPTURE = 2
        const val TARGET = 3
        const val TRANSIENT_PICK = 4
        const val EXT_PACKAGE_SAVE = 5
        /** No target file is longer than this many bytes. */
        const val MOST_BYTES = 4 shl 20
        const val STYLE = "style"
        const val STUDIO_SCENE = "studio_scene"
        const val SHEET = "sheet"

        const val STYLES = 1
        const val STUDIO = 1
        const val ABOVE = 2
        const val ROOMS = 3
        const val TUNE = 4
        const val PIN = 5
        const val ABOUT = 6
        const val TRANSIENTS = 7
        const val COMPUTED = 8
        const val STREAM_MENU = 9
        const val EXT_MENU = 10
        const val SCENE_MENU = 11
        const val PAPERS_MENU = 12
        const val FEEDBACK_MENU = 13
        const val PRESETS_MENU = 14
        const val HEAD_TRACKING_MENU = 15
        const val CHANGELOG_MENU = 16
    }
}
