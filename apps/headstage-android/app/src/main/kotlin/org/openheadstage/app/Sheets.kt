package org.openheadstage.app

import android.app.Dialog
import android.content.ClipData
import android.content.Intent
import android.graphics.Color
import android.text.util.Linkify
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.io.IOException

private val roomMetaCache = java.util.concurrent.ConcurrentHashMap<String, Pair<Long, RoomMeta>>()

/** What the JSON file beside a room says, as far as there is one (cached in RAM by mtime to avoid FUSE UI stalls). */
fun roomMeta(room: File): RoomMeta = try {
    val jf = File(room.parentFile, room.nameWithoutExtension + ".json")
    val key = jf.absolutePath
    val mtime = jf.lastModified()
    if (mtime == 0L) {
        RoomMeta()
    } else {
        val hit = roomMetaCache[key]
        if (hit != null && hit.first == mtime) {
            hit.second
        } else {
            val json = JSONObject(jf.readText())
            fun size(k: String) = json.optDouble(k).takeIf { !it.isNaN() }?.toFloat()
            val guessed = json.optJSONArray("approximate")
            val parsed = RoomMeta(
                name = json.optString("name").ifEmpty { null },
                chip = json.optString("chip").ifEmpty { null },
                subtitle = json.optString("subtitle").ifEmpty { null },
                priority = if (json.has("priority")) json.optInt("priority") else null,
                kind = json.optString("kind").ifEmpty { null },
                width = size("width_m"),
                depth = size("depth_m"),
                height = size("height_m"),
                approximate = guessed != null &&
                    (0 until guessed.length()).any { guessed.optString(it) in setOf("width_m", "depth_m", "height_m") },
                credit = json.optString("credit").ifEmpty { null },
                angle = size("speaker_angle_deg"),
            )
            roomMetaCache[key] = mtime to parsed
            parsed
        }
    }
} catch (_: IOException) {
    RoomMeta()
} catch (_: JSONException) {
    RoomMeta()
}

/** The sheets that come up over the main screen. One at a time. */
class Sheets(internal val context: MainActivity) {
    enum class Kind {
        EXT, ROOMS, DETAILS, ABOUT, HEADPHONES, TARGETS, IMPORT, LICENCE, EARS, TRANSIENTS, STUDIO, STREAM, SCENE, PAPERS, FEEDBACK, PRESETS, HEAD_TRACKING, CHANGELOG;

        /** Where "Back" goes; null for a sheet that opens from the main screen. */
        val parent
            get() = when (this) {
                TARGETS, LICENCE -> HEADPHONES
                IMPORT -> TARGETS
                else -> null
            }
    }

    var open: Kind? = null
        private set
    /** The next headphone sheet opens at its bass and treble sliders. */
    var toSliders = false
    private var dialog: Dialog? = null

    /** Refreshes what moves in the open sheet. */
    private var update: (() -> Unit)? = null

    fun refresh() {
        update?.invoke()
    }

    fun close() {
        dialog?.setOnDismissListener(null)
        dialog?.dismiss()
        dialog = null
        update = null
        open = null
    }

    fun show(asked: Kind) {
        close()
        // The file that was to be imported is gone after Android has ended the app.
        val kind = if (asked == Kind.IMPORT && Eq.file == null) Kind.TARGETS else asked
        val body = with(Look) { context.column() }
        val heading = when (kind) {
            Kind.EXT -> PlatformExt.sheetHeading.also { update = PlatformExt.buildSheet(this, body) }
            Kind.ROOMS -> rooms(body).let { "All rooms" }
            Kind.DETAILS -> details(body).let { "Details" }
            Kind.ABOUT -> about(body).let { "About and credits" }
            Kind.HEADPHONES -> "Headphones".also { update = headphones(body) }
            Kind.TARGETS -> "Target".also { update = targets(body) }
            Kind.IMPORT -> "Import a target".also { update = importing(body) }
            Kind.LICENCE -> "Licence of AutoEq".also { update = licence(body) }
            Kind.EARS -> "Ears".also { update = ears(body) }
            Kind.TRANSIENTS -> "Custom transient (.irs / .wav)".also { update = transients(body) }
            Kind.STUDIO -> "Adjustable computed studio".also { update = computedStudio(body) }
            Kind.STREAM -> "Audio server".also { update = streamSheet(body) }
            Kind.SCENE -> "Studio picture".also { update = studioSceneSheet(body) }
            Kind.PAPERS -> papersSheet(body).let { "Papers & mastering guide" }
            Kind.FEEDBACK -> "Report a bug / Request a feature".also { update = feedbackSheet(body) }
            Kind.PRESETS -> "Presets & flagship room".also { update = presetsSheet(body) }
            Kind.HEAD_TRACKING -> "360° Head tracking (Phone IMU)".also { update = headTrackingSheet(body) }
            Kind.CHANGELOG -> changelogSheet(body).let { "What's new (Changelog)" }
        }
        dialog = Dialog(context, R.style.Sheet).apply {
            setContentView(frame(heading, body, kind.parent))
            // Back and a tap beside the sheet go one step back.
            kind.parent?.let { parent -> setOnCancelListener { back(parent) } }
            setOnDismissListener {
                // A newer sheet may be up by now.
                if (dialog !== it) return@setOnDismissListener
                update = null
                open = null
                dialog = null
            }
            window?.apply {
                setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
                setGravity(Gravity.BOTTOM)
                // The sheet shrinks above the keyboard, so that the results can be scrolled.
                setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
            }
            show()
        }
        open = kind
        refresh()
    }

    private fun back(to: Kind) {
        Eq.seen()
        show(to)
    }

    private fun frame(heading: String, body: LinearLayout, parent: Kind?): View = with(Look) {
        with(context) {
            val title = text(heading, 19f, bold = true).apply { isAccessibilityHeading = true }
            val done = button(if (parent == null) "Close" else "Back") { parent?.let(::back) ?: close() }
            val scroll = ScrollView(context).apply { addView(body) }
            body.setPadding(dp(20), 0, dp(20), dp(20))
            column(
                row(title.placed(sized(0, weight = 1f)), done.placed(sized(-2))).apply {
                    setPadding(dp(20), dp(12), dp(12), dp(8))
                    layoutParams = wide()
                },
                scroll.placed(wide(weight = 1f)),
            ).apply {
                background = android.graphics.drawable.GradientDrawable().apply {
                    setColor(bg)
                    val r = dp(26f)
                    cornerRadii = floatArrayOf(r, r, r, r, 0f, 0f, 0f, 0f)
                }
            }
        }
    }

    internal fun button(words: String, click: () -> Unit): Button = with(Look) {
        with(context) {
            Button(context).apply {
                text = words
                isAllCaps = false
                textSize = 16f
                setTextColor(ink)
                minHeight = dp(48)
                minimumHeight = dp(48)
                setPadding(dp(16), dp(8), dp(16), dp(8))
                background = touch(box(track, 14, 1))
                stateListAnimator = null
                setOnClickListener { click() }
            }
        }
    }

    /** A box in a list that can be picked, and says so when it is. */
    internal fun entry(vararg views: View): LinearLayout = with(Look) {
        with(context) {
            column(*views).apply {
                setPadding(dp(14), dp(12), dp(14), dp(12))
                minimumHeight = dp(56)
                gravity = Gravity.CENTER_VERTICAL
                isClickable = true
                isFocusable = true
                accessibilityDelegate = asButton
                background = selectable(box(stage, 14, 2, ink), box(stage, 14, 1))
            }
        }
    }

    internal fun LinearLayout.line(words: CharSequence, size: Float = 16f, color: Int = Look.ink, top: Int = 0, bold: Boolean = false): TextView =
        with(Look) {
            val view = this@Sheets.context.text(words, size, color, bold)
            addView(view, wide())
            view.margins(top = top)
            view
        }

    // All rooms

    private fun rooms(body: LinearLayout) = with(Look) {
        with(context) {
            var lastTier: RoomTier? = null
            for (file in Player.rooms) {
                val meta = roomMeta(file)
                val ms = shortenedMs(file.name)
                val tier = roomTier(file.name, meta)
                if (tier != lastTier) {
                    val heading = when (tier) {
                        RoomTier.TOP_LISTENING -> "Best listening & control rooms"
                        RoomTier.STUDIOS_AND_CUSTOM -> "Studios & reflective rooms"
                        RoomTier.HALLS -> "Everyday rooms & large halls"
                        RoomTier.SHORTENED -> "Shorter, for less battery"
                    }
                    body.line(heading, 17f, top = if (lastTier == null) 4 else 18, bold = true).isAccessibilityHeading = true
                    lastTier = tier
                }
                val name = if (ms == null) roomTitle(file.name, meta) else "${roomTitle(file.name, meta)}, $ms ms"
                val entry = entry(
                    text(name, 17f, bold = true),
                    text(roomFacts(file.name, meta), 15f),
                    text(meta.credit ?: "No credit given with this file", 14f, muted),
                ).apply {
                    isSelected = file == Player.room
                    setOnClickListener {
                        Player.chooseRoom(file)
                        close()
                    }
                }
                body.addView(entry, wide())
                entry.margins(top = 8)
            }
            if (Player.rooms.isEmpty()) body.line("No room files in this copy of the app.")
        }
    }

    // Details

    private fun details(body: LinearLayout) = with(Look) {
        with(context) {
            val headphones = body.line("", 15f)
            val meter = body.line("", 15f, top = 10)
            val limiter = body.line("", 15f, top = 10)
            val clearClipBtn = button("Reset output clip / peak hold") {
                Player.clearOutputClip()
                refresh()
            }
            body.addView(clearClipBtn, wide())
            clearClipBtn.margins(top = 8)
            val source = body.line("", 15f, top = 10)
            val measure = button("") {
                if (Measure.running) {
                    Measure.cancel("you stopped it", stopTune = true)
                } else {
                    Measure.start(context, 15)
                }
                refresh()
            }
            body.addView(measure, wide())
            measure.margins(top = 14)
            val result = body.line("", 14f, top = 10)
            result.setTextIsSelectable(true)
            val share = button("Share result", ::share)
            body.addView(share, wide())
            share.margins(top = 8)
            body.line(getString(R.string.clock_note), 14f, muted, top = 14)
            body.line(getString(R.string.capture_note), 14f, muted, top = 10)

            update = {
                headphones.text = Eq.line
                meter.text = meterLines(Player.meter)
                val tpWords = if (Player.meter.truePeakDb > -100f) {
                    val warn = if (Player.meter.outputClipped) " (CLIP risk >= -0.1 dBTP — lower Gain slightly)" else " (clean)"
                    "\nPost-output 4x True Peak: %.1f dBTP%s".format(java.util.Locale.US, Player.meter.truePeakDb, warn)
                } else {
                    "\nPost-output 4x True Peak: - (silent)"
                }
                limiter.text = limiterLines(Player.meter.limiting, Player.meter.limited) + tpWords
                clearClipBtn.visibility = if (Player.meter.outputClipped || Player.meter.truePeakDb > -90f) View.VISIBLE else View.GONE
                val note = if (Player.playing) Player.feed?.note.orEmpty() else ""
                source.text = listOf(note, Player.message).filter { it.isNotEmpty() }.joinToString("\n")
                source.visibility = if (source.text.isEmpty()) View.GONE else View.VISIBLE
                measure.text = getString(if (Measure.running) R.string.measure_stop else R.string.measure)
                // Setting it again would drop what the owner has selected.
                if (result.text.toString() != Measure.text) result.text = Measure.text
                result.visibility = if (Measure.text.isEmpty()) View.GONE else View.VISIBLE
                share.visibility = if (!Measure.running && Measure.saved != null) View.VISIBLE else View.GONE
            }
        }
    }

    private fun meterLines(m: Meter): String {
        val clock = when {
            m.lastCore < 0 -> "Audio thread: not running"
            m.clockMhz == null -> "Audio thread on core ${m.lastCore}, clock not available"
            else -> "Audio thread on core ${m.lastCore} at ${m.clockMhz} MHz"
        }
        return listOf(
            "Sound engine: %.2f%% of one core".format(m.engine),
            "Whole app: %.1f%% of one core".format(m.app),
            "Longest callback: %.0f%% of its time limit".format(m.longest),
            "Missed deadlines: ${m.missed}" + if (m.open) "    Buffer: %.1f ms".format(m.bufferMs) else "",
            clock,
            "Delay from the other app to your ears: " + (m.delayMs?.let { "%.0f ms".format(it) } ?: "-"),
            "Feed gaps: ${m.gaps}",
        ).joinToString("\n")
    }

    private fun share() {
        val uri = Measure.saved ?: return
        val send = Intent(Intent.ACTION_SEND)
            .setType("text/plain")
            .putExtra(Intent.EXTRA_STREAM, uri)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        send.clipData = ClipData.newRawUri(null, uri)
        context.startActivity(Intent.createChooser(send, context.getString(R.string.share)))
    }

    // About and credits

    private fun about(body: LinearLayout) = with(Look) {
        with(context) {
            fun heading(words: String) {
                body.line(words, 17f, top = 18, bold = true).isAccessibilityHeading = true
            }
            fun paragraph(words: String, color: Int = ink) {
                val view = body.line(words, 15f, color, top = 8)
                view.setLinkTextColor(Look.left)
                Linkify.addLinks(view, Linkify.WEB_URLS)
            }
            val version = packageManager.getPackageInfo(packageName, 0).versionName
            body.line("${getString(R.string.app_name)} $version", 16f, bold = true)
            paragraph(getString(R.string.licence))

            val changelogJump = button("View dated changelog (What's new)") {
                show(Kind.CHANGELOG)
            }
            body.addView(changelogJump, wide())
            changelogJump.margins(top = 10)

            heading("Project story & how to support Open Headstage")
            paragraph(
                "Open Headstage started in Sherbrooke, Quebec as a solo open-source passion project built by Tim Chaikhraziev at Telos Machina (https://telosmachina.ai), a bootstrapped engineering and automation company co-founded by Tim and David. We are self-funded and are not asking for donations or financial backing right now — if Open Headstage makes your headphones more enjoyable to listen or mix on, the support we appreciate most is sharing it on audio blogs or headphone and home-theater forums, starring https://github.com/KiloHertzian/Open-Headstage, or posting a short listening report.",
                muted,
            )
            heading("Hearing safety and no-warranty notice")
            paragraph(Native.safetyNotice(), muted)
            heading("Personal experimentation and how to use on Android")
            paragraph(
                "Open Headstage is an independent, non-commercial psychoacoustic research and personal listening tool. It processes only unencrypted PCM/WAV audio or Android apps that explicitly allow AudioPlaybackCapture, and respects Android's allowAudioPlaybackCapture=false flag without modifying or decrypting third-party content.\n\n" +
                    "• Audio server: Streams unencrypted WAV or PCM over your own private Wi-Fi LAN, private VPN, or localhost (127.0.0.1) straight through 3D studio rooms, SADIE II human ears, custom .irs filters, and AutoEq.\n" +
                    "• My music: Plays your own local FLAC, WAV, Opus, AAC, or MP3 files.\n" +
                    "• Other apps: Plays apps that permit Android audio capture through the 3D room, or applies standard Android session EQ when an app opts out of capture.",
                muted,
            )
            heading("Headphones")
            markdownParagraphs(Eq.about).forEach { paragraph(it, muted) }
            heading("Studio picture")
            paragraph(getString(R.string.picture_credit))

            val credits = Player.rooms.mapNotNull { file -> roomMeta(file).credit?.let { it to roomTitle(file.name) } }
                .groupBy({ it.first }, { it.second })
            if (credits.isNotEmpty()) heading("Rooms")
            for ((credit, rooms) in credits) {
                body.line(rooms.distinct().joinToString(), 15f, top = 10, bold = true)
                paragraph(credit)
            }

            heading("Ears")
            markdownParagraphs(Native.earsAbout()).forEach { paragraph(it, muted) }

            heading("Sources and licences of the room files")
            val sources = try {
                assets.open("rooms/SOURCES.md").bufferedReader().use { it.readText() }
            } catch (_: IOException) {
                null
            }
            if (sources == null) {
                paragraph("No room files are built into this copy of the app.", muted)
            } else {
                // One view for each paragraph, so that TalkBack can stop at each.
                markdownParagraphs(sources).forEach { paragraph(it, muted) }
            }
            body.setBackgroundColor(Color.TRANSPARENT)
        }
    }

    private fun transients(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            Player.scanTransients()
            body.line(
                "Adds a local speaker or transient impulse response (.irs or .wav) to the chain. Kept private on this phone, loudness-matched and peak-capped.",
                14f,
                muted,
            )
            val addBtn = button("Import .irs or .wav file…") { pickTransient() }
            body.addView(addBtn, wide())
            addBtn.margins(top = 12)

            val mixLabel = body.line("Mix: ${Player.transientMix}%", 15f, top = 14, bold = true)
            val bar = android.widget.SeekBar(context).apply {
                max = 100
                progress = Player.transientMix
                setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
                    override fun onProgressChanged(s: android.widget.SeekBar, v: Int, fromUser: Boolean) {
                        mixLabel.text = "Mix: $v%"
                    }
                    override fun onStartTrackingTouch(s: android.widget.SeekBar) {}
                    override fun onStopTrackingTouch(s: android.widget.SeekBar) {
                        Player.chooseTransient(Player.transient, s.progress)
                    }
                })
            }
            body.addView(bar, wide())
            bar.margins(top = 6)

            val list = column()
            body.addView(list, wide())
            list.margins(top = 10)

            return {
                mixLabel.text = "Mix: ${Player.transientMix}%"
                bar.progress = Player.transientMix
                list.removeAllViews()
                val noneEntry = entry(
                    text("No transient response", 16f, bold = true),
                    text("Bypass custom transient stage", 14f, muted),
                ).apply {
                    isSelected = Player.transient == null
                    setOnClickListener {
                        Player.chooseTransient(null)
                        refresh()
                    }
                }
                list.addView(noneEntry, wide())
                for (file in Player.transients) {
                    val item = entry(
                        text(file.name, 16f, bold = true),
                        text("Local private impulse response", 14f, muted),
                    ).apply {
                        isSelected = Player.transient?.name == file.name
                        setOnClickListener {
                            Player.chooseTransient(file)
                            refresh()
                        }
                    }
                    list.addView(item, wide())
                    item.margins(top = 8)
                }
            }
        }
    }

    private fun computedStudio(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            body.line(
                "Synthesizes a live image-source + diffuse-tail studio room of custom dimensions using Apache-2.0 SADIE II ears.",
                14f,
                muted,
            )
            val toggle = entry(
                text("Enable adjustable computed studio", 16f, bold = true),
                text("Overrides measured WAV preset while active", 14f, muted),
            ).apply {
                isSelected = Player.computedOn
                setOnClickListener {
                    Player.applyComputedStudio(!Player.computedOn)
                    refresh()
                }
            }
            body.addView(toggle, wide())
            toggle.margins(top = 12)

            fun slider(title: String, min: Float, max: Float, get: () -> Float, set: (Float) -> Unit): () -> Unit {
                val lbl = body.line("", 15f, top = 12, bold = true)
                val sb = android.widget.SeekBar(context).apply {
                    this.max = 100
                    progress = (((get() - min) / (max - min)) * 100f).toInt().coerceIn(0, 100)
                    setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
                        override fun onProgressChanged(s: android.widget.SeekBar, p: Int, u: Boolean) {
                            val v = min + (max - min) * (p / 100f)
                            lbl.text = "$title: %.2f".format(v)
                        }
                        override fun onStartTrackingTouch(s: android.widget.SeekBar) {}
                        override fun onStopTrackingTouch(s: android.widget.SeekBar) {
                            set(min + (max - min) * (s.progress / 100f))
                            if (Player.computedOn) Player.applyComputedStudio(true)
                        }
                    })
                }
                body.addView(sb, wide())
                return { lbl.text = "$title: %.2f".format(get()) }
            }

            val u1 = slider("Room width (m)", 2.5f, 15.0f, { Player.computedWidth }, { Player.computedWidth = it })
            val u2 = slider("Room depth (m)", 2.5f, 15.0f, { Player.computedDepth }, { Player.computedDepth = it })
            val u3 = slider("Speaker distance (m)", 0.7f, 4.5f, { Player.computedDistance }, { Player.computedDistance = it })
            val u4 = slider("Decay RT60 (s)", 0.10f, 1.20f, { Player.computedDecay }, { Player.computedDecay = it })

            return {
                toggle.isSelected = Player.computedOn
                u1(); u2(); u3(); u4()
            }
        }
    }

    private fun papersSheet(body: LinearLayout) = with(Look) {
        with(context) {
            fun section(words: String) {
                body.line(words, 16.5f, top = 16, bold = true).isAccessibilityHeading = true
            }
            fun note(words: String, color: Int = muted) {
                val v = body.line(words, 14f, color, top = 6)
                v.setLinkTextColor(Look.left)
                Linkify.addLinks(v, Linkify.WEB_URLS)
            }

            body.line(
                "Simple on the surface, in-depth when you want to dig further: how Open Headstage fits listening vs DAW production, and the peer-reviewed acoustic research behind its binaural room impulse responses (BRIRs).",
                14f,
                warm,
            )

            section("Listening on phone vs producing & mastering in a DAW")
            note(
                "• Phone & system-wide apps (Listener quality): Tuned for music listening using full zero-delay partitioned FFT convolution, BS.1770 loudness matching, and 8,054 AutoEq headphone curves. (Not aimed at competitive low-latency mobile gaming.)\n" +
                    "• DAW CLAP plug-in (Tracking / Mixing / Mastering): Offers 0.0 ms minimum-phase modes (zero pre-ringing, with a 14 ms tight early-cue option for live MIDI/vocal tracking) and a 21.3 ms PDC-compensated Linear-Phase FIR Mastering mode (0° phase shift).\n" +
                    "• Mastering Chain Rule — DO NOT BAKE IN: Always keep Open Headstage on REAPER's Monitoring FX bus (View → Monitoring FX) or leave Auto-Bypass on Offline Render ON when exporting a standard stereo or mono master. Baking virtual room reflections + personal headphone EQ into a speaker master causes double-room comb filtering on speakers and wrong EQ on other headphones. Only bake the room (with Headphone EQ OFF) when intentionally releasing a dedicated headphone-only binaural track.",
            )

            section("1. WDR Broadcast Control Rooms (CR1 & CR7) — TH Köln")
            note(
                "P. Stade, B. Bernschütz & M. Rühl (Audio Group Cologne / Tonmeistertagung, 2012 · https://zenodo.org/records/3930833). Neumann KU100 binaural measurements of Westdeutscher Rundfunk studios. Because raw studio sub-160 Hz modes can cause slow bass overhang on headphones, tightened presets apply minimum-phase excess-group-delay cleanup below 160 Hz while preserving interaural imaging.",
            )

            section("2. ITU-R BS.1116 Critical Listening Rooms — Salford / BBC R&D")
            note(
                "C. Pike, F. Melchior & T. Tew (BBC R&D White Paper WHP 284 / AES, 2014). Reference loudspeaker measurements inside an ITU-R BS.1116 critical listening room with controlled ~0.25 s decay and no mixing-desk comb reflections.",
            )

            section("3. IoSR Real Room BRIRs — University of Surrey")
            note(
                "J. Francombe, R. Mason et al. (Institute of Sound Recording, Univ. of Surrey, 2016 · MIT). Multi-room Cortex Mk.2 measurements across office, classroom, seminar, and auditorium spaces studying externalization ('out-of-head' soundstage) versus room reverberation.",
            )

            section("4. SADIE II Human HRTFs & Outer-Ear Pinna Cues — Univ. of York")
            note(
                "C. Armstrong, L. Thresh, D. Murphy & G. Kearney (Applied Sciences 8(11):2029, 2018 · Apache-2.0). High-resolution human and dummy-head HRIRs explaining why 3–12 kHz pinna notches govern front-back and elevation cues when swapping ears under 'Heard with'.",
            )

            section("5. Low-Frequency Group Delay, Tail Windowing & Target Curves")
            note(
                "S. Pearce et al. (ASH-IR / ASH Toolset technical notes, 2019–2025). Shows why synchronous low-frequency modal control (100–200 Hz), coherent high-vs-low RT60 tail windowing, and un-boosted room curves avoid double-counting Harman headphone bass shelves.",
            )

            section("6. AutoEq & LTI Convolution Ordering")
            note(
                "J. Pasanen (AutoEq, MIT) & S. Olive, T. Welti, E. McMullin (JAES, 2013–2018). Because BRIR convolution and headphone EQ are linear time-invariant (LTI), applying stereo headphone EQ after 4-channel speaker-to-ear summing is mathematically identical at half the CPU cost.",
            )
        }
    }

    private fun sanitizeRoomForPublicReport(file: java.io.File?): String {
        if (file == null) return if (Player.computedOn) "Adjustable computed studio" else "None"
        val stem = file.nameWithoutExtension
        val publicPrefixes = listOf("CR1", "CR7", "WDR", "Hannover", "Surrey", "Spirit", "Auditorium", "TU-Studio")
        return if (publicPrefixes.any { stem.startsWith(it, ignoreCase = true) }) {
            stem
        } else {
            "Custom local measured room"
        }
    }

    private fun buildOptInDiagnostics(): String {
        val abi = android.os.Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"
        val activeSource = when {
            Player.feed is StreamFeed -> "Audio server (${if ((Player.feed as StreamFeed).statusLine.contains("7.1")) "7.1 discrete" else "PCM/WAV"})"
            Player.feed is CaptureFeed -> "Other apps (AudioPlaybackCapture)"
            PlatformExt.isExtFeed(Player.feed) -> PlatformExt.diagnosticsName
            Player.feed == null -> "Idle"
            else -> "Local music file"
        }
        val tpDb = Native.outputTruePeakDb()
        val tpWords = if (tpDb <= -99f) "silent" else "%.1f dBTP".format(java.util.Locale.US, tpDb)
        val clipped = if (Native.outputClipped()) "yes" else "no"
        val eqState = if (Eq.words.isBlank() || Eq.words.equals("Off", ignoreCase = true)) "Off" else "Active (AutoEq / target)"
        val gainSign = if (Player.preampDb >= 0) "+${Player.preampDb} dB" else "${Player.preampDb} dB"
        return buildString {
            appendLine("App: Open Headstage v${BuildConfig.VERSION_NAME} (build ${BuildConfig.VERSION_CODE}, Android)")
            appendLine("System: Android ${android.os.Build.VERSION.RELEASE} (SDK ${android.os.Build.VERSION.SDK_INT}, $abi) · ${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}")
            appendLine("Audio pipeline: 48 kHz · Source: $activeSource · Buffer: ${Player.streamBufferMs} ms · Gain: $gainSign")
            appendLine("Active DSP: Room=${sanitizeRoomForPublicReport(Player.room)} · Bypass=${Player.bypass} · Ears=${Player.ears ?: "Recorded"} · EQ=$eqState · 360° IMU=${HeadTracker.enabled}")
            append("Output health: Limiter=${Player.meter.limiting} · Max True-Peak=$tpWords (Clipped=$clipped) · Missed/Xruns=${Player.meter.missed}")
        }
    }

    private fun changelogSheet(body: LinearLayout) = with(Look) {
        with(context) {
            body.line(
                "Release history across the shared Rust engine, Desktop/CLAP plug-in, and Android app. Public repository: https://github.com/KiloHertzian/Open-Headstage",
                14f,
                muted,
            ).also {
                it.setLinkTextColor(Look.left)
                Linkify.addLinks(it, Linkify.WEB_URLS)
            }
            fun release(ver: String, date: String, items: List<String>) {
                body.line("$ver — $date", 16f, top = 16, bold = true).isAccessibilityHeading = true
                body.line(items.joinToString("\n") { "• $it" }, 14f, muted, top = 5)
            }
            release(
                "v0.9.8",
                "2026-12-31",
                listOf(
                    "Published clean public edition across Windows, macOS, Linux, and Android with automated 4-platform GitHub Release binary packaging and neutral localhost defaults.",
                ),
            )
            release(
                "v0.9.7",
                "2026-12-31",
                listOf(
                    "Added dual-path Direct LAN + private VPN stream failover (comma-separated endpoints try local Wi-Fi first in 900 ms for zero VPN/relay jitter and fail over automatically to VPN when away from home).",
                    "Eliminated false Wi-Fi packet-burst re-buffering stutters by checking native Rust DSP queue depth (Native.queuedFrames) before re-priming and enlarging the stream read buffer to 64 KB.",
                ),
            )
            release(
                "v0.9.6",
                "2026-12-31",
                listOf(
                    "Eliminated Android main-thread UI stalls by caching room JSON metadata in RAM, skipping redundant FUSE asset copies on launch, and making playback/output startup non-blocking while rooms load in the background.",
                    "Eliminated audio-server false-idle zero-splicing under high CPU load, cut server pre-roll lag from 280 ms to 40 ms, enabled POSIX SCHED_RR real-time priority & DSCP CS5 Wi-Fi WMM audio QoS, and disabled headless Chromium timer throttling.",
                    "Expanded Android 7.1 surround lock-free DSP queue to 1.0 s (48,000 frames) and clarified the developer CPU/battery benchmark button label.",
                ),
            )
            release(
                "v0.9.5",
                "2026-12-31",
                listOf(
                    "Added in-app dated Changelog across Android, Desktop, and CLAP.",
                    "Added abuse-proof GitHub Bug Report & Feature Request composer with explicit opt-in system & DSP diagnostics preview (off by default, zero telemetry or open webhooks).",
                    "Hardened native PipeWire silent-sink isolation and 1.0x real-time idle silence pacing for self-hosted audio servers.",
                    "Documented dataset licensing boundaries, solo passion-project story (Tim Chaikhraziev · Telos Machina), and media-server 7.1 roadmap (Jellyfin today; Plex, Kodi, and ADM/IAMF next).",
                ),
            )
            release(
                "v0.9.0",
                "2026-12-30",
                listOf(
                    "Discrete 7-speaker 7.1 surround convolution + 360° IMU head-tracking on Android.",
                    "Added self-hosted Jellyfin TV 7.1 Companion WAV relay with 4.4 s PCM timeline buffer and live negative-lag ('read-ahead') lip-sync controls.",
                ),
            )
            release(
                "v0.8.0",
                "2026-12-30",
                listOf(
                    "360° sub-sample onset-aligned HRTF angle interpolation ('TurnRenderer') for stereo and 7.1 surround with 0 audio-thread allocations.",
                    "Phone 6-axis IMU head tracker (disabled by default; local on-phone rotation + 60 Hz OpenTrack UDP :4242 to Desktop).",
                    "Causal minimum-phase low-frequency room bass transfer (< 260 Hz, 0.00 dB >= 320 Hz) for multi-speaker surround studios.",
                ),
            )
            release(
                "v0.7.5",
                "2026-12-30",
                listOf(
                    "4x oversampled ITU-R BS.1770 True-Peak (dBTP) meter & inter-sample DAC clip indicator.",
                    "Auto-saved last setup + 1-tap Save / Load user preset snapshots.",
                    "Cross-platform Windows WASAPI & macOS CoreAudio Hermite clock-drift servo and hot-plug recovery.",
                ),
            )
            release(
                "v0.7.3",
                "2026-12-29",
                listOf(
                    "Four DAW CLAP workflow modes (Tracking 0 ms EQ-only, Producing 14 ms tight cue, Mixing full room, Mastering linear-phase FIR) + automatic offline-render bypass guard.",
                    "Built-in academic BRIR & psychoacoustics papers reading room and 4 Apache-2.0 studio scenes.",
                ),
            )
            release(
                "v0.7.0",
                "2026-12-28",
                listOf(
                    "Self-hosted LAN / private VPN WAV/PCM Audio server player with anti-jitter pre-buffer and +6 dB limiter-protected makeup Gain slider.",
                    "Private local custom speaker transient (.irs / .wav) convolution slot and minimum-phase < 160 Hz excess-group-delay room tightener.",
                ),
            )
            release(
                "v0.6.0",
                "2026-12-27",
                listOf(
                    "Cached offline AutoEq headphone compensation (8,054 measured models), SADIE II mirror-symmetrized human ear profiles, and adjustable computed studio.",
                ),
            )
        }
    }

    private fun feedbackSheet(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            body.line(
                "Open Headstage collects zero background analytics or telemetry, and exposes no open webhook that bots could spam. Reports open directly as a pre-filled GitHub issue where you review every line before submitting.",
                14f,
                muted,
            )

            var isBug = true
            var attachDiagnostics = false
            var copyFeedback = ""

            val bugChoice = entry(
                text("Bug report", 15f, bold = true),
                text("Audio glitch, crash, UI or routing issue", 12.5f, muted),
            ).apply {
                gravity = Gravity.CENTER
                setOnClickListener {
                    isBug = true
                    refresh()
                }
            }
            val featChoice = entry(
                text("Feature / Listening", 15f, bold = true),
                text("Idea, media player, or room impression", 12.5f, muted),
            ).apply {
                gravity = Gravity.CENTER
                setOnClickListener {
                    isBug = false
                    refresh()
                }
            }
            val kindRow = row(
                bugChoice.placed(sized(0, weight = 1f)).apply { margins(right = 6) },
                featChoice.placed(sized(0, weight = 1f)),
            )
            body.addView(kindRow, wide())
            kindRow.margins(top = 12)

            val summaryInput = android.widget.EditText(context).apply {
                hint = "Short title (e.g., Crackling after Bluetooth reconnect)"
                textSize = 14.5f
                setTextColor(ink)
                setHintTextColor(muted)
                isSingleLine = true
                background = box(stage, 12, 1)
                setPadding(dp(14), dp(11), dp(14), dp(11))
            }
            body.addView(summaryInput, wide())
            summaryInput.margins(top = 10)

            val detailsInput = android.widget.EditText(context).apply {
                hint = "Steps to reproduce, what you expected, or how a room sounded on your headphones…"
                textSize = 14f
                setTextColor(ink)
                setHintTextColor(muted)
                minLines = 3
                maxLines = 6
                gravity = Gravity.TOP or Gravity.START
                background = box(stage, 12, 1)
                setPadding(dp(14), dp(11), dp(14), dp(11))
            }
            body.addView(detailsInput, wide())
            detailsInput.margins(top = 8)

            val consentSwitch = android.widget.CheckBox(context).apply {
                text = "Include anonymised app & audio diagnostics (opt-in — previewed below)"
                textSize = 14f
                setTextColor(ink)
                isChecked = false
                setOnCheckedChangeListener { _, checked ->
                    attachDiagnostics = checked
                    refresh()
                }
            }
            body.addView(consentSwitch, wide())
            consentSwitch.margins(top = 10)

            val diagHeader = body.line("", 13f, muted, top = 8, bold = true)
            val diagPreview = body.line("", 12.5f, muted, top = 4).apply {
                setTextIsSelectable(true)
                background = box(stage, 10, 1)
                setPadding(dp(12), dp(10), dp(12), dp(10))
            }

            fun composeIssuePayload(): Pair<String, String> {
                val kindTag = if (isBug) "[Bug]" else "[Feature]"
                val userTitle = summaryInput.text.toString().trim().ifEmpty {
                    if (isBug) "Bug report from Open Headstage v${BuildConfig.VERSION_NAME}"
                    else "Feature request / listening note (v${BuildConfig.VERSION_NAME})"
                }
                val fullTitle = if (userTitle.startsWith("[")) userTitle else "$kindTag $userTitle"
                val userNotes = detailsInput.text.toString().trim().ifEmpty {
                    "(Describe what happened or what you would like to see)"
                }
                val bodyText = buildString {
                    appendLine("### Description")
                    appendLine(userNotes)
                    appendLine()
                    appendLine("### App Version")
                    appendLine("Open Headstage v${BuildConfig.VERSION_NAME} (Android)")
                    if (attachDiagnostics) {
                        appendLine()
                        appendLine("### Opt-In System & DSP Diagnostics (user-approved)")
                        appendLine("```text")
                        appendLine(buildOptInDiagnostics())
                        appendLine("```")
                    }
                }
                return fullTitle to bodyText
            }

            val statusNote = body.line("", 13.5f, left, top = 8)

            val submitBtn = button("Review & Submit on GitHub") {
                val (title, issueBody) = composeIssuePayload()
                val label = if (isBug) "bug" else "enhancement"
                val ghUri = android.net.Uri.parse("https://github.com/KiloHertzian/Open-Headstage/issues/new")
                    .buildUpon()
                    .appendQueryParameter("labels", label)
                    .appendQueryParameter("title", title.take(140))
                    .appendQueryParameter("body", issueBody.take(2800))
                    .build()
                runCatching {
                    startActivity(Intent(Intent.ACTION_VIEW, ghUri))
                }.onFailure {
                    copyFeedback = "Could not open browser — use 'Copy report to clipboard' below."
                    refresh()
                }
            }
            body.addView(submitBtn, wide())
            submitBtn.margins(top = 12)

            val copyBtn = button("Copy report to clipboard (offline)") {
                val (title, issueBody) = composeIssuePayload()
                val cm = getSystemService(android.content.ClipboardManager::class.java)
                cm?.setPrimaryClip(ClipData.newPlainText("Open Headstage Report", "$title\n\n$issueBody"))
                copyFeedback = "Copied report to clipboard. Paste at github.com/KiloHertzian/Open-Headstage/issues"
                refresh()
            }
            body.addView(copyBtn, wide())
            copyBtn.margins(top = 8)

            return {
                bugChoice.isSelected = isBug
                featChoice.isSelected = !isBug
                val diag = buildOptInDiagnostics()
                diagHeader.text = if (attachDiagnostics) {
                    "Diagnostics WILL be included in your GitHub draft (zero IPs, paths, or serials):"
                } else {
                    "Diagnostics NOT included unless you check the box above (preview of what would be shared):"
                }
                diagPreview.text = diag
                if (copyFeedback.isNotEmpty()) {
                    statusNote.visibility = View.VISIBLE
                    statusNote.text = copyFeedback
                } else {
                    statusNote.visibility = View.GONE
                }
            }
        }
    }

    private fun presetsSheet(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            body.line(
                "Your active setup (room, ears, headphone EQ, gain, custom transient, and studio scene) automatically saves across app restarts. You can also save a dedicated snapshot preset below or jump straight to the flagship bass-cleaned studio:",
                14f,
                muted,
            )
            val currentSummary = body.line("", 14.5f, warm, top = 12, bold = true)
            val savedSummary = body.line("", 14f, muted, top = 6)
            val feedbackNote = body.line("", 14f, left, top = 8)

            val saveBtn = button("Save current setup as my preset") {
                Player.saveUserPreset(this@Sheets.context.chosenStudioScene.key)
                feedbackNote.text = "Saved current setup as your preset."
                feedbackNote.visibility = View.VISIBLE
                refresh()
            }
            body.addView(saveBtn, wide())
            saveBtn.margins(top = 12)

            val loadBtn = button("Load saved preset") {
                val sceneKey = Player.loadUserPreset()
                if (sceneKey != null) {
                    this@Sheets.context.chooseStudioScene(sceneOf(sceneKey))
                }
                feedbackNote.text = "Restored your saved preset."
                feedbackNote.visibility = View.VISIBLE
                refresh()
            }
            body.addView(loadBtn, wide())
            loadBtn.margins(top = 8)

            val topRoomTitle = Player.rooms.firstOrNull()?.let { roomTitle(it.name, Player.roomMetas[it.name]) } ?: "Top Reference Studio"
            body.line("Default & flagship studios", 16f, top = 18, bold = true).isAccessibilityHeading = true
            val ku100Entry = entry(
                text("$topRoomTitle (Pure Recorded) — Default", 16f, bold = true),
                text("Highest-priority reference studio room with unmodified dummy-head ears", 14f, muted),
            ).apply {
                setOnClickListener {
                    Player.loadFlagshipPreset(withH12Ears = false)
                    feedbackNote.text = "Loaded $topRoomTitle (Pure Recorded)."
                    feedbackNote.visibility = View.VISIBLE
                    refresh()
                }
            }
            body.addView(ku100Entry, wide())
            ku100Entry.margins(top = 8)

            val ku100H12Entry = entry(
                text("$topRoomTitle + Ears 3 (SADIE H12)", 16f, bold = true),
                text("Mirror-symmetrized, diffuse-field-equalized SADIE H12 ear-exchange on #1 studio", 14f, muted),
            ).apply {
                setOnClickListener {
                    Player.loadFlagshipPreset(withH12Ears = true)
                    feedbackNote.text = "Loaded $topRoomTitle + Ears 3 (SADIE H12)."
                    feedbackNote.visibility = View.VISIBLE
                    refresh()
                }
            }
            body.addView(ku100H12Entry, wide())
            ku100H12Entry.margins(top = 8)

            val cr7Entry = entry(
                text("Control Room 7 (Tight) — Mastering", 16f, bold = true),
                text("WDR Cologne · <160 Hz minimum-phase modal & excess-group-delay bass cleanup", 14f, muted),
            ).apply {
                setOnClickListener {
                    Player.loadCr7TightPreset()
                    feedbackNote.text = "Loaded Control Room 7 (Tight)."
                    feedbackNote.visibility = View.VISIBLE
                    refresh()
                }
            }
            body.addView(cr7Entry, wide())
            cr7Entry.margins(top = 8)

            return {
                val activeRoom = if (Player.computedOn) "Adjustable studio" else Player.room?.let { roomTitle(it.name, Player.roomMetas[it.name]) } ?: "None"
                val g = if (Player.preampDb > 0) "+${Player.preampDb} dB" else "${Player.preampDb} dB"
                currentSummary.text = "Active now: $activeRoom · ${earsWords(Player.ears, Player.earChoices, Player.earsFit)} · Gain $g"
                savedSummary.text = "Saved snapshot: ${Player.savedPresetSummary()}"
                loadBtn.isEnabled = Player.hasSavedPreset()
                val curTitle = Player.room?.let { Player.roomMetas[it.name]?.name ?: it.name }.orEmpty()
                val isKu100Room = !Player.computedOn && curTitle.contains("KU100", ignoreCase = true) && curTitle.contains("Listening", ignoreCase = true)
                ku100Entry.isSelected = isKu100Room && Player.ears == null
                ku100H12Entry.isSelected = isKu100Room && Player.ears == "H12"
                cr7Entry.isSelected = !Player.computedOn && Player.room?.name.equals("CR7-Tight.wav", ignoreCase = true)
                if (feedbackNote.text.isNullOrEmpty()) feedbackNote.visibility = View.GONE
            }
        }
    }

    private fun headTrackingSheet(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            body.line(
                "Turn your phone left, right, or all the way around (360°) to interpolate directional HRTFs between measured studio angles. Disabled by default so normal pocket listening stays centered.",
                14f,
                muted,
            )

            val angleCard = body.line("", 17f, warm, top = 12, bold = true)
            val detailLine = body.line("", 13.5f, muted, top = 4)

            val toggleBtn = button("Enable 360° Phone IMU Head Tracking") {
                HeadTracker.setEnabled(!HeadTracker.enabled)
                refresh()
            }
            body.addView(toggleBtn, wide())
            toggleBtn.margins(top = 12)

            val centerBtn = button("Center head (set current direction to 0°)") {
                HeadTracker.recenter()
                refresh()
            }
            body.addView(centerBtn, wide())
            centerBtn.margins(top = 8)

            val invertBtn = entry(
                text("Invert left / right rotation", 15.5f, bold = true),
                text("Flip yaw direction depending on whether the phone faces you or away from you", 13.5f, muted),
            ).apply {
                setOnClickListener {
                    HeadTracker.updateInvertYaw(!HeadTracker.invertYaw)
                    refresh()
                }
            }
            body.addView(invertBtn, wide())
            invertBtn.margins(top = 10)

            body.line("Stream IMU to Desktop / 7.1 Cinema (OpenTrack UDP :4242)", 16f, top = 18, bold = true).isAccessibilityHeading = true
            body.line(
                "Also sends 60 Hz 6-DOF OpenTrack UDP packets over private Wi-Fi LAN or VPN so you can hold or wear your phone to steer 7.1 surround movies and stereo rooms on your computer (enable Head tracking in Desktop's Sound chain & studio).",
                13.5f,
                muted,
                top = 4,
            )

            val udpToggleEntry = entry(
                text("Send UDP :4242 pose to Desktop", 15.5f, bold = true),
                text("Streams yaw, pitch & roll while Phone IMU Head Tracking is active", 13.5f, muted),
            ).apply {
                setOnClickListener {
                    HeadTracker.updateSendUdp(!HeadTracker.sendUdp)
                    refresh()
                }
            }
            body.addView(udpToggleEntry, wide())
            udpToggleEntry.margins(top = 8)

            val targetInput = android.widget.EditText(context).apply {
                setText(HeadTracker.udpTarget)
                hint = "192.168.1.x:4242"
                textSize = 15f
                setTextColor(ink)
                setHintTextColor(muted)
                isSingleLine = true
                background = box(stage, 12, 1)
                setPadding(dp(14), dp(12), dp(14), dp(12))
            }
            body.addView(targetInput, wide())
            targetInput.margins(top = 8)

            val saveTargetBtn = button("Save Desktop UDP target") {
                HeadTracker.updateUdpTarget(targetInput.text.toString())
                refresh()
            }
            body.addView(saveTargetBtn, wide())
            saveTargetBtn.margins(top = 8)

            return {
                val on = HeadTracker.enabled
                val yaw = HeadTracker.turnLeftDeg
                val sign = if (yaw > 0f) "+" else ""
                toggleBtn.text = if (on) "Disable 360° Phone IMU Head Tracking (On)" else "Enable 360° Phone IMU Head Tracking (Off)"
                centerBtn.isEnabled = on
                invertBtn.isSelected = HeadTracker.invertYaw
                udpToggleEntry.isSelected = HeadTracker.sendUdp
                angleCard.text = if (!HeadTracker.sensorAvailable) {
                    "No rotation sensor detected on this device"
                } else if (on) {
                    "Live yaw: $sign${"%.1f".format(yaw)}°  (pitch ${"%.0f".format(HeadTracker.pitchDeg)}°, roll ${"%.0f".format(HeadTracker.rollDeg)}°)"
                } else {
                    "Head tracking is Off (default — speakers centered)"
                }
                val udpInfo = if (!HeadTracker.sendUdp) {
                    "On-phone HRTF interpolation only (UDP streaming off)"
                } else if (HeadTracker.lastUdpError != null) {
                    "UDP ${HeadTracker.udpTarget}: ${HeadTracker.lastUdpError}"
                } else {
                    "UDP target: ${HeadTracker.udpTarget} · ${HeadTracker.packetsSent} pose packets sent"
                }
                detailLine.text = udpInfo
            }
        }
    }

    private fun studioSceneSheet(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            body.line(
                "Choose any generic studio illustration (or automatic matching by room type). Each option carries acoustic and licence meta tags below; changing the picture does not alter the audio signal.",
                14f,
                muted,
            )
            val rows = StudioScene.values().map { option ->
                val item = entry(
                    text(option.title, 16f, bold = true),
                    text(option.metaTags, 13f, left),
                    text(option.description, 13.5f, muted),
                ).apply {
                    setOnClickListener {
                        this@Sheets.context.chooseStudioScene(option)
                        refresh()
                    }
                }
                body.addView(item, wide())
                item.margins(top = 8)
                option to item
            }
            return {
                val chosen = this@Sheets.context.chosenStudioScene
                for ((option, view) in rows) {
                    view.isSelected = option == chosen
                }
            }
        }
    }

    private fun streamSheet(body: LinearLayout): () -> Unit = with(Look) {
        with(context) {
            body.line(
                "For personal acoustic experimentation and private, non-commercial listening. Streams unencrypted stereo WAV or PCM from an audio server you run yourself straight through Open Headstage's 3D rooms, SADIE II human ears, custom .irs filters, and AutoEq. Open Headstage runs no external cloud servers.",
                14f,
                muted,
            )

            val input = android.widget.EditText(context).apply {
                setText(Player.streamUrl)
                hint = "http://192.168.1.x:47902/stream"
                textSize = 15f
                setTextColor(ink)
                setHintTextColor(muted)
                isSingleLine = true
                inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_URI
                background = box(stage, 12, 1)
                setPadding(dp(14), dp(12), dp(14), dp(12))
            }
            body.addView(input, wide())
            input.margins(top = 12)

            val playBtn = button("Play from Audio server") {
                Measure.cancel("another sound was chosen")
                Player.playStream(input.text.toString())
                close()
            }
            body.addView(playBtn, wide())
            playBtn.margins(top = 10)

            body.line("Anti-jitter buffer", 16f, top = 16, bold = true).isAccessibilityHeading = true
            body.line(
                "Cushions Wi-Fi / private VPN packet bursts so playback stays smooth without chop.",
                13.5f,
                muted,
                top = 4,
            )
            fun bufferChip(label: String, sub: String, ms: Int) = entry(
                text(label, 15f, bold = true),
                text(sub, 12.5f, muted),
            ).apply {
                gravity = Gravity.CENTER
                setOnClickListener {
                    Player.saveStreamBufferMs(ms)
                    refresh()
                }
            }
            val bufTight = bufferChip("120 ms", "Tight", 120)
            val bufBalanced = bufferChip("240 ms", "Balanced", 240)
            val bufSmooth = bufferChip("450 ms", "Smooth", 450)
            val bufBar = row(
                bufTight.placed(sized(0, weight = 1f)).apply { margins(right = 6) },
                bufBalanced.placed(sized(0, weight = 1f)).apply { margins(right = 6) },
                bufSmooth.placed(sized(0, weight = 1f)),
            )
            body.addView(bufBar, wide())
            bufBar.margins(top = 8)

            body.line("Saved private server presets", 16f, top = 16, bold = true).isAccessibilityHeading = true

            var tvLiveNote = "Checking Jellyfin TV status…"
            var tvSyncFeedback = ""
            val tvPresetSub = text(tvLiveNote, 13.5f, left)
            val tvPreset = entry(
                text("Jellyfin TV 7.1 Companion (Living Room TV / Media Player)", 16f, bold = true),
                tvPresetSub,
            ).apply {
                setOnClickListener {
                    input.setText(Player.DEFAULT_TV_STREAM_URL)
                    Measure.cancel("another sound was chosen")
                    Player.playTvCompanionStream()
                    close()
                }
            }
            body.addView(tvPreset, wide())
            tvPreset.margins(top = 8)

            val lipSyncHeading = body.line("", 14.5f, top = 10, bold = true)
            val lipSyncHint = body.line(
                "Reads ahead of the TV so Wi-Fi, buffer, and wired/Bluetooth delay land in exact lip-sync. Adjust live without interrupting audio:",
                13f,
                muted,
                top = 2,
            )
            fun nudgeChip(label: String, deltaMs: Int) = button(label) {
                Player.updateTvLeadMs(Player.tvLeadMs + deltaMs) { msg ->
                    tvSyncFeedback = msg
                    refresh()
                }
                refresh()
            }
            val nudgeBar = row(
                nudgeChip("−50", -50).placed(sized(0, weight = 1f)).apply { margins(right = 5) },
                nudgeChip("−10", -10).placed(sized(0, weight = 1f)).apply { margins(right = 5) },
                nudgeChip("+10", 10).placed(sized(0, weight = 1f)).apply { margins(right = 5) },
                nudgeChip("+50", 50).placed(sized(0, weight = 1f)),
            )
            body.addView(nudgeBar, wide())
            nudgeBar.margins(top = 6)

            val presetLeadWired = entry(
                text("Wired / USB-C", 14f, bold = true),
                text("+260 ms lead", 12f, muted),
            ).apply {
                gravity = Gravity.CENTER
                setOnClickListener {
                    Player.updateTvLeadMs(260) { msg ->
                        tvSyncFeedback = msg
                        refresh()
                    }
                    refresh()
                }
            }
            val presetLeadBt = entry(
                text("Bluetooth", 14f, bold = true),
                text("+420 ms lead", 12f, muted),
            ).apply {
                gravity = Gravity.CENTER
                setOnClickListener {
                    Player.updateTvLeadMs(420) { msg ->
                        tvSyncFeedback = msg
                        refresh()
                    }
                    refresh()
                }
            }
            val leadPresetBar = row(
                presetLeadWired.placed(sized(0, weight = 1f)).apply { margins(right = 6) },
                presetLeadBt.placed(sized(0, weight = 1f)),
            )
            body.addView(leadPresetBar, wide())
            leadPresetBar.margins(top = 6)

            Player.fetchTvStatus { summary ->
                tvLiveNote = summary
                tvPresetSub.text = summary
            }

            val endpointSummary = parseCandidateUrls(Player.DEFAULT_STREAM_URL).joinToString(" → ")
            val lanPreset = entry(
                text("My PC / Mac / Home Server (Desktop silent virtual sink)", 16f, bold = true),
                text("$endpointSummary · Direct LAN first, auto-VPN fallback · computer speakers muted", 14f, muted),
            ).apply {
                setOnClickListener {
                    input.setText(Player.DEFAULT_STREAM_URL)
                    Measure.cancel("another sound was chosen")
                    Player.playStream(Player.DEFAULT_STREAM_URL)
                    close()
                }
            }
            body.addView(lanPreset, wide())
            lanPreset.margins(top = 10)

            var localCheckNote = ""
            val status = body.line("", 14f, muted, top = 14)
            val speakerAssurance = body.line("", 13.5f, left, top = 6)

            val localPreset = entry(
                text("On-phone Termux stream (advanced)", 16f, bold = true),
                text("${Player.LOCAL_STREAM_URL} · requires a Termux WAV/MPD daemon already running on this phone", 14f, muted),
            ).apply {
                setOnClickListener {
                    localCheckNote = "Checking 127.0.0.1:47902 on this phone…"
                    refresh()
                    Thread {
                        val listening = try {
                            java.net.Socket().use { sock ->
                                sock.connect(java.net.InetSocketAddress("127.0.0.1", 47902), 350)
                                true
                            }
                        } catch (_: IOException) {
                            false
                        }
                        runOnUiThread {
                            if (listening) {
                                localCheckNote = ""
                                input.setText(Player.LOCAL_STREAM_URL)
                                Measure.cancel("another sound was chosen")
                                Player.playStream(Player.LOCAL_STREAM_URL)
                                close()
                            } else {
                                localCheckNote = "No local server is running on 127.0.0.1:47902 on this phone. Open Headstage is the stream player — Android apps cannot host an internal capture server for other apps on their own. Keep using 'My PC / Mac / Home Server' above (or start a Termux WAV stream on port 47902 first)."
                                refresh()
                            }
                        }
                    }.start()
                }
            }
            body.addView(localPreset, wide())
            localPreset.margins(top = 8)

            body.line("Loudness & gain staging", 16f, top = 16, bold = true).isAccessibilityHeading = true
            body.line(
                "Open Headstage reserves -7 dB base headroom (plus any AutoEq preamp cut) on both Room on and Bypass so A/B comparisons stay equal-loudness without clipping. Use the Gain slider (+6 dB default, up to +12 dB) right under Volume to match normal phone loudness — protected by the -1.0 dBFS look-ahead peak limiter.",
                13.5f,
                muted,
                top = 4,
            )

            body.line("3 ways to run your own Audio server", 16f, top = 18, bold = true).isAccessibilityHeading = true
            body.line(
                "1. Your own PC, Mac, or Home Server (Recommended — Silent virtual sink over private LAN or VPN):\n" +
                    "Run `python3 tools/personal_stream_relay.py --auto --isolated-sink` on your computer. It routes audio into a silent virtual null sink (never outputting through your physical computer speakers!) and serves `http://<your-ip>:47902/stream` strictly to your private LAN or VPN.\n\n" +
                    "2. On-phone localhost (`http://127.0.0.1:47902/stream` via Termux):\n" +
                    "For your own unencrypted Termux streams (`mpd`, `ffmpeg`, or `personal_stream_relay.py --stdin`). Sandboxed Android apps cannot capture other apps into localhost on an unrooted phone, so use Option 1 for desktop Connect playback.\n\n" +
                    "3. Home LAN / Raspberry Pi Audio Receiver:\n" +
                    "Point the address above at any private-LAN HTTP WAV/PCM endpoint (PipeWire network sink, MPD HTTP WAV output, or Snapcast/Icecast WAV stream).",
                14f,
                muted,
                top = 8,
            )

            return {
                val active = Player.feed as? StreamFeed
                val bms = Player.streamBufferMs
                bufTight.isSelected = bms < 180
                bufBalanced.isSelected = bms in 180..340
                bufSmooth.isSelected = bms > 340
                val leadSign = if (Player.tvLeadMs >= 0) "+${Player.tvLeadMs} ms (audio reads ahead)" else "${Player.tvLeadMs} ms (audio delayed)"
                lipSyncHeading.text = if (tvSyncFeedback.isNotEmpty()) "TV Lip-Sync: $leadSign · $tvSyncFeedback" else "TV Lip-Sync: $leadSign"
                lipSyncHint.visibility = View.VISIBLE
                presetLeadWired.isSelected = Player.tvLeadMs in 230..290
                presetLeadBt.isSelected = Player.tvLeadMs in 390..460
                tvPreset.isSelected = Player.streamUrl.startsWith(Player.DEFAULT_TV_STREAM_URL.substringBefore("/stream"))
                lanPreset.isSelected = Player.streamUrl == Player.DEFAULT_STREAM_URL
                localPreset.isSelected = Player.streamUrl == Player.LOCAL_STREAM_URL
                if (localCheckNote.isNotEmpty()) {
                    status.setTextColor(warm)
                    status.text = localCheckNote
                } else {
                    status.setTextColor(muted)
                    status.text = if (active != null) {
                        "Status: ${active.statusLine} · Buffer: ${Player.streamBufferMs} ms · Gain: ${if (Player.preampDb > 0) "+${Player.preampDb}" else "${Player.preampDb}"} dB"
                    } else {
                        "Saved address: ${Player.streamUrl} · Buffer: ${Player.streamBufferMs} ms"
                    }
                }
                if (active?.speakersMutedOnServer == true) {
                    speakerAssurance.visibility = View.VISIBLE
                    speakerAssurance.text = "Verified: isolated silent virtual sink on server — zero audio plays on your computer speakers."
                } else {
                    speakerAssurance.visibility = View.GONE
                }
            }
        }
    }
}
