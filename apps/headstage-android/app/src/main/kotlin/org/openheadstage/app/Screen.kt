package org.openheadstage.app

import android.annotation.SuppressLint
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView

/** What the main screen asks of its owner. */
interface Actions {
    fun details()
    fun more(anchor: View)
    fun allRooms()
    fun room(file: String)
    fun step(by: Int)
    fun extSource()
    fun extSetup()
    fun music()
    fun stream()
    fun streamSettings()
    fun otherApps()
    fun chooseFiles()
    fun bypass(on: Boolean)
    fun volume(level: Int)
    fun preamp(db: Int)
    fun clearClip()
    fun headphones()
    /** Whose ears the room is heard with. */
    fun ears()
    /** The bass and treble sliders. */
    fun tone()
    fun play()
    fun dismissMessage()
}

/** Everything the main screen shows. */
data class Shown(
    /** The file name of the room, or null when there is none. */
    val room: String?,
    val rooms: List<String>,
    val scene: StudioScene,
    val bypass: Boolean,
    val source: ActiveSource,
    val track: Track,
    val playing: Boolean,
    val notice: Notice?,
    /** Something went wrong, or changed by itself. */
    val message: String,
    val volume: Int,
    val volumeMax: Int,
    val preampDb: Int = 6,
    val limiting: Boolean = false,
    val outputClipped: Boolean = false,
    val truePeakDb: Float = -120f,
    /** The headphone correction in a few words. */
    val headphones: String,
    /** Whose ears, in a few words. */
    val ears: String,
    /** What the bass and treble sliders do, or null when both are at 0; and the same for TalkBack. */
    val tone: String?,
    val toneSpoken: String?,
    /** A sheet covers this screen, and speaks for what changes. */
    val covered: Boolean,
)

/** The main screen in one of its two looks, built from plain views. */
@SuppressLint("ViewConstructor")
class Screen(
    private val context: MainActivity,
    private val style: Style,
    private val landscape: Boolean,
    private val actions: Actions,
) {
    val root: View

    private val seated = style == Style.STUDIO
    private val picture: Picture
    private val card: LinearLayout
    private val cardTitle: TextView
    private val cardBody: TextView
    private val caption: TextView?
    private val roomName: TextView
    private val roomLine: TextView
    private var chips = listOf<TextView>()
    private var chipFiles = arrayOf<String?>(ROOM_1, ROOM_7)
    private var dots: Dots? = null
    private var previous: View? = null
    private var next: View? = null
    private val audioServer: Choice
    private val myMusic: Choice
    private val otherApps: Choice
    private val roomOn: Choice
    private val bypassed: Choice
    private val volume: SeekBar
    private val preampBar: SeekBar
    private val preampText: TextView
    private val guardPill: TextView
    private val headphones: LinearLayout
    private val corrected: TextView
    private lateinit var heardWith: TextView
    private val toneRow: LinearLayout
    private val toneValue: TextView
    private val folder: ImageButton
    private val trackTitle: TextView
    private val trackLine: TextView
    private val play: ImageButton

    init {
        with(Look) {
            with(context) {
                picture = if (seated) StudioView(context, landscape) else PlanView(context, landscape)
                roomName = text("", if (seated && !landscape) 30f else 24f, bold = true).apply { isAccessibilityHeading = true }
                roomLine = text("", if (seated) 16f else 15f, if (seated) warm else muted)
                caption = if (seated) text("", 14f, warm) else null

                cardTitle = text("", 17f, onInk, bold = true)
                cardBody = text("", 15f, onInk)
                val info = ImageView(context).apply {
                    setImageResource(R.drawable.ic_info)
                    imageTintList = ColorStateList.valueOf(onInk)
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                    layoutParams = sized(dp(24), dp(24))
                }
                cardTitle.layoutParams = sized(0, weight = 1f)
                cardTitle.setPadding(dp(8), 0, 0, 0)
                card = column(row(info, cardTitle), cardBody).apply {
                    background = box(ink, 16)
                    setPadding(dp(16), dp(14), dp(16), dp(14))
                    accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
                    elevation = dp(8f)
                }

                val stage = FrameLayout(context).apply {
                    addView(picture, FrameLayout.LayoutParams(-1, -1))
                    addView(
                        card,
                        FrameLayout.LayoutParams(-1, -2, Gravity.CENTER_VERTICAL).apply {
                            setMargins(dp(20), dp(8), dp(20), dp(8))
                        },
                    )
                }

                val top = column(header())
                top.addView(stage, wide(0, 1f))
                if (seated) {
                    top.addView(caption!!.placed(wide()).apply { setPadding(dp(20), 0, dp(20), 0) })
                    top.addView(studioRoom(), wide())
                } else {
                    top.addView(stepper(), wide())
                }

                // Clean 3-tab source bar: Audio server | My music | Other apps.
                audioServer = Choice(context, R.drawable.ic_stream, "Audio server", compact = true)
                myMusic = Choice(context, R.drawable.ic_music, "My music", compact = true)
                otherApps = Choice(context, R.drawable.ic_apps, "Other apps", compact = true)
                roomOn = Choice(context, R.drawable.ic_speaker, "Room on", stacked = !seated)
                bypassed = Choice(context, R.drawable.ic_headphones, "Bypass", stacked = !seated)
                audioServer.setOnClickListener { actions.stream() }
                myMusic.setOnClickListener { actions.music() }
                otherApps.setOnClickListener { actions.otherApps() }
                roomOn.setOnClickListener { actions.bypass(false) }
                bypassed.setOnClickListener { actions.bypass(true) }

                volume = SeekBar(context).apply {
                    contentDescription = "Volume"
                    progressTintList = ColorStateList.valueOf(ink)
                    thumbTintList = ColorStateList.valueOf(ink)
                    progressBackgroundTintList = ColorStateList.valueOf(muted)
                    minimumHeight = dp(48)
                    setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                        override fun onProgressChanged(bar: SeekBar, value: Int, fromUser: Boolean) {
                            if (fromUser) actions.volume(value)
                        }

                        override fun onStartTrackingTouch(bar: SeekBar) {}
                        override fun onStopTrackingTouch(bar: SeekBar) {}
                    })
                }
                val loudness = row(
                    text("Volume", 14f, muted).apply { importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO },
                    volume.placed(sized(0, dp(48), 1f)),
                ).apply { setPadding(dp(4), 0, 0, 0) }
                preampText = text("+6 dB", 13.5f, muted).apply {
                    gravity = Gravity.END
                    minWidth = dp(48)
                }
                guardPill = text("", 11.5f, Color.WHITE, bold = true).apply {
                    gravity = Gravity.CENTER
                    setPadding(dp(8), dp(3), dp(8), dp(3))
                    visibility = View.GONE
                    isClickable = true
                    isFocusable = true
                    setOnClickListener { actions.clearClip() }
                }
                preampBar = SeekBar(context).apply {
                    contentDescription = "Gain boost"
                    max = Player.MAX_PREAMP_DB - Player.MIN_PREAMP_DB
                    progress = Player.DEFAULT_PREAMP_DB - Player.MIN_PREAMP_DB
                    progressTintList = ColorStateList.valueOf(ink)
                    thumbTintList = ColorStateList.valueOf(ink)
                    progressBackgroundTintList = ColorStateList.valueOf(muted)
                    minimumHeight = dp(42)
                    setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                        override fun onProgressChanged(bar: SeekBar, value: Int, fromUser: Boolean) {
                            val db = Player.MIN_PREAMP_DB + value
                            preampText.text = if (db > 0) "+$db dB" else "$db dB"
                            if (fromUser) actions.preamp(db)
                        }

                        override fun onStartTrackingTouch(bar: SeekBar) {}
                        override fun onStopTrackingTouch(bar: SeekBar) {}
                    })
                }
                val preampRow = row(
                    text("Gain", 14f, muted).apply { importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO },
                    preampBar.placed(sized(0, dp(42), 1f)),
                    preampText,
                    guardPill.placed(sized(-2)).apply { margins(left = 6) },
                ).apply { setPadding(dp(4), 0, dp(4), 0) }
                corrected = value()
                headphones = setting("Headphones", corrected) { actions.headphones() }
                toneValue = value()
                toneRow = setting("Tone", toneValue) { actions.tone() }

                folder = iconButton(R.drawable.ic_stream, "Audio server setup", touch(box(Color.TRANSPARENT, 14, 1), box(Color.WHITE, 14)))
                folder.setOnClickListener { actions.streamSettings() }
                trackTitle = text("", 17f, bold = true).oneLine()
                trackLine = text("", 15f, muted).apply { maxLines = 2 }
                val words = column(trackTitle, trackLine)
                val round = if (seated) 80 else 76
                play = iconButton(
                    R.drawable.ic_play,
                    "Play",
                    touch(
                        GradientDrawable().apply {
                            shape = GradientDrawable.OVAL
                            setColor(ink)
                        },
                    ),
                    onInk,
                    size = 34,
                )
                play.setOnClickListener { actions.play() }
                val go = row(
                    folder.placed(sized(dp(56), dp(56))).apply { margins(right = 14) },
                    words.placed(sized(0, weight = 1f)),
                    play.placed(sized(dp(round), dp(round))).apply { margins(left = 14) },
                )

                val source = segments(audioServer, myMusic, otherApps)
                val controls = if (seated) {
                    column(
                        source.placed(wide()),
                        segments(roomOn, bypassed).placed(wide()).apply { margins(top = 12) },
                        loudness.placed(wide()).apply { margins(top = 8) },
                        preampRow.placed(wide()),
                        headphones.placed(wide()),
                        toneRow.placed(wide()),
                        go.placed(wide()).apply { margins(top = 10) },
                    )
                } else {
                    column(
                        big(roomOn, bypassed).placed(wide()),
                        loudness.placed(wide()).apply { margins(top = 8) },
                        preampRow.placed(wide()),
                        headphones.placed(wide()),
                        toneRow.placed(wide()),
                        source.placed(wide()).apply { margins(top = 8) },
                        go.placed(wide()).apply { margins(top = 16) },
                    )
                }
                val sheetTop = if (seated) 22 else 4
                controls.setPadding(dp(20), dp(sheetTop), dp(20), dp(16))
                if (seated) {
                    controls.background = GradientDrawable().apply {
                        setColor(bg)
                        val r = dp(26f)
                        cornerRadii = if (landscape) floatArrayOf(r, r, 0f, 0f, 0f, 0f, r, r) else floatArrayOf(r, r, r, r, 0f, 0f, 0f, 0f)
                    }
                }

                root = frame(top, controls)
            }
        }
    }

    /** One column upright; picture and controls side by side when the phone is turned. */
    private fun frame(top: LinearLayout, controls: LinearLayout): View = with(Look) {
        with(context) {
            fun scroll(child: View) = ScrollView(context).apply {
                isFillViewport = true
                addView(child, ViewGroup.LayoutParams(-1, -2))
            }
            val whole: View = if (landscape) {
                row(scroll(top).placed(sized(0, -1, 1f)), scroll(controls).placed(sized(0, -1, 1f)))
            } else {
                scroll(column(top.placed(wide(weight = 1f)), controls.placed(wide())))
            }
            whole.setBackgroundColor(if (seated) Look.studio else bg)
            val basePadding = controls.paddingBottom
            whole.setOnApplyWindowInsetsListener { view, insets ->
                val (left, up, right, down) = bars(insets)
                view.setPadding(left, up, right, 0)
                controls.setPadding(controls.paddingLeft, controls.paddingTop, controls.paddingRight, basePadding + down)
                if (landscape) top.setPadding(0, 0, 0, down)
                insets
            }
            whole
        }
    }

    private fun bars(insets: WindowInsets): List<Int> = if (Build.VERSION.SDK_INT >= 30) {
        val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
        listOf(bars.left, bars.top, bars.right, bars.bottom)
    } else {
        @Suppress("DEPRECATION")
        listOf(
            insets.systemWindowInsetLeft,
            insets.systemWindowInsetTop,
            insets.systemWindowInsetRight,
            insets.systemWindowInsetBottom,
        )
    }

    private fun header(): View = with(Look) {
        with(context) {
            val name = text(getString(R.string.app_name), 19f, bold = true).apply { isAccessibilityHeading = true }
            val details = iconButton(R.drawable.ic_chip, "Details", null, muted)
            details.setOnClickListener { actions.details() }
            val more = iconButton(R.drawable.ic_more, "More", null, muted)
            more.setOnClickListener { actions.more(more) }
            row(
                name.placed(sized(0, weight = 1f)),
                details.placed(sized(dp(48), dp(48))),
                more.placed(sized(dp(48), dp(48))),
            ).apply {
                minimumHeight = dp(52)
                setPadding(dp(20), 0, dp(8), 0)
                layoutParams = wide()
            }
        }
    }

    private fun value(): TextView = with(Look) {
        context.text("", 16f).apply {
            gravity = Gravity.END
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
    }

    /** A line that opens something: its name, what is chosen and an arrow. */
    private fun setting(name: String, value: TextView, open: () -> Unit): LinearLayout = with(Look) {
        with(context) {
            val arrow = ImageView(context).apply {
                setImageResource(R.drawable.ic_next)
                imageTintList = ColorStateList.valueOf(muted)
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
            row(
                text(name, 14f, muted),
                value.placed(sized(0, weight = 1f)).apply { margins(left = 12, right = 4) },
                arrow.placed(sized(dp(24), dp(24))),
            ).apply {
                minimumHeight = dp(48)
                setPadding(dp(4), dp(2), 0, dp(2))
                isClickable = true
                isFocusable = true
                accessibilityDelegate = asButton
                background = touch(box(Color.TRANSPARENT, 14), box(Color.WHITE, 14))
                setOnClickListener { open() }
            }
        }
    }

    /** The way to the ear chooser, under the room it applies to. */
    private fun earsRow(): LinearLayout = setting("Heard with", value().also { heardWith = it }) { actions.ears() }

    /** Style A: the room's name, the two studios and the way to the others. */
    private fun studioRoom(): View = with(Look) {
        with(context) {
            fun chip(words: String, choose: () -> Unit) = text(words, 16f).apply {
                gravity = Gravity.CENTER
                minHeight = dp(52)
                setPadding(dp(4), dp(6), dp(4), dp(6))
                isClickable = true
                isFocusable = true
                accessibilityDelegate = asButton
                background = selectable(box(stage, 14, 2, ink), box(stage, 14, 1))
                setOnClickListener { choose() }
            }
            chips = listOf(
                chip("Room 1") { chipFiles[0]?.let(actions::room) },
                chip("Room 7") { chipFiles[1]?.let(actions::room) },
                chip("All rooms") { actions.allRooms() },
            )
            val three = row().apply { isBaselineAligned = false }
            chips.forEachIndexed { i, chip ->
                three.addView(chip, sized(0, -1, 1f).apply { if (i > 0) marginStart = dp(8) })
            }
            column(
                roomName,
                roomLine,
                three.placed(wide()).apply { margins(top = 14) },
                earsRow().placed(wide()).apply { margins(top = 6) },
            ).apply {
                setPadding(dp(20), dp(8), dp(20), dp(if (landscape) 4 else 10))
            }
        }
    }

    /** Style B: the room between two arrows, and a dot for each room. */
    private fun stepper(): View = with(Look) {
        with(context) {
            val back = iconButton(R.drawable.ic_prev, "Previous room", null)
            back.setOnClickListener { actions.step(-1) }
            val on = iconButton(R.drawable.ic_next, "Next room", null)
            on.setOnClickListener { actions.step(1) }
            previous = back
            next = on
            roomName.gravity = Gravity.CENTER
            roomLine.gravity = Gravity.CENTER
            val name = column(roomName, roomLine).apply {
                gravity = Gravity.CENTER
                minimumHeight = dp(56)
                isClickable = true
                isFocusable = true
                background = touch(box(Color.TRANSPARENT, 14), box(Color.WHITE, 14))
                tooltipText = "All rooms"
                accessibilityDelegate = asButton
                setOnClickListener { actions.allRooms() }
            }
            val marks = Dots(context).also { dots = it }
            column(
                row(
                    back.placed(sized(dp(56), dp(56))),
                    name.placed(sized(0, weight = 1f)),
                    on.placed(sized(dp(56), dp(56))),
                ).placed(wide()),
                marks.placed(wide(dp(16))),
                earsRow().placed(wide()).apply { margins(left = 8, right = 8) },
            ).apply { setPadding(dp(12), dp(4), dp(12), dp(4)) }
        }
    }

    private fun segments(vararg parts: Choice): LinearLayout = with(Look) {
        with(context) {
            for (part in parts) {
                part.background = selectable(box(ink, 12), box(Color.TRANSPARENT, 12))
                part.minimumHeight = dp(54)
                part.layoutParams = sized(0, -1, 1f)
            }
            row(*parts).apply {
                isBaselineAligned = false
                background = box(track, 14, 1)
                setPadding(dp(1), dp(1), dp(1), dp(1))
            }
        }
    }

    private fun big(first: Choice, second: Choice): LinearLayout = with(Look) {
        with(context) {
            for (part in listOf(first, second)) {
                part.background = selectable(box(ink, 18), box(track, 18, 1))
                part.minimumHeight = dp(if (landscape) 64 else 88)
                part.layoutParams = sized(0, -1, 1f)
            }
            second.margins(left = 10)
            row(first, second).apply { isBaselineAligned = false }
        }
    }

    private fun TextView.say(words: CharSequence) {
        if (text.toString() != words.toString()) text = words
    }

    private fun View.select(on: Boolean) {
        if (isSelected != on) isSelected = on
    }

    fun show(now: Shown) {
        (picture as? StudioView)?.setScene(now.scene)
        val room = now.room
        if (room == null) {
            roomName.say(context.getString(R.string.no_room))
            roomLine.say("No room files in this copy")
        } else if (room == COMPUTED_ROOM_ID) {
            roomName.say("Adjustable studio")
            roomLine.say("Computed room (${String.format(java.util.Locale.US, "%.1f × %.1f m", Player.computedWidth, Player.computedDepth)})")
        } else {
            val meta = Player.roomMetas[room]
            roomName.say(roomTitle(room, meta))
            roomLine.say(roomSubtitle(room, brief = !seated, meta = meta))
        }
        caption?.say(pictureCaption(if (room == COMPUTED_ROOM_ID) null else room, now.scene))
        if (chips.isNotEmpty()) {
            val fav0 = now.rooms.getOrNull(0)
            val fav1 = now.rooms.getOrNull(1)
            chipFiles[0] = fav0
            chipFiles[1] = fav1
            chips[0].say(fav0?.let { roomChipLabel(it, Player.roomMetas[it]) } ?: "Room 1")
            chips[1].say(fav1?.let { roomChipLabel(it, Player.roomMetas[it]) } ?: "Room 7")
            val picked = when {
                room == null || room == COMPUTED_ROOM_ID -> -1
                room == fav0 -> 0
                room == fav1 -> 1
                else -> 2
            }
            chips.forEachIndexed { i, chip ->
                chip.select(i == picked)
                val face = if (i == picked) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                if (chip.typeface != face) chip.typeface = face
            }
            chips[0].isEnabled = fav0 != null
            chips[1].isEnabled = fav1 != null
        }
        dots?.show(now.rooms.size, now.rooms.indexOf(room))
        previous?.isEnabled = now.rooms.size > 1
        next?.isEnabled = now.rooms.size > 1

        audioServer.select(now.source == ActiveSource.STREAM)
        myMusic.select(now.source == ActiveSource.MUSIC)
        otherApps.select(now.source == ActiveSource.APPS)
        roomOn.select(!now.bypass)
        bypassed.select(now.bypass)

        if (volume.max != now.volumeMax) volume.max = now.volumeMax
        if (volume.progress != now.volume) volume.progress = now.volume
        val wantPreamp = (now.preampDb - Player.MIN_PREAMP_DB).coerceIn(0, preampBar.max)
        if (preampBar.progress != wantPreamp) preampBar.progress = wantPreamp
        preampText.say(if (now.preampDb > 0) "+${now.preampDb} dB" else "${now.preampDb} dB")
        when {
            now.outputClipped -> {
                val tp = if (now.truePeakDb > -20f) String.format(java.util.Locale.US, "CLIP %+.1f", now.truePeakDb) else "CLIP"
                guardPill.say(tp)
                guardPill.background = GradientDrawable().apply {
                    cornerRadius = context.resources.displayMetrics.density * 8f
                    setColor(Color.rgb(198, 44, 44))
                }
                guardPill.contentDescription = "Post-output inter-sample True Peak clip warning. Tap to reset."
                guardPill.visibility = View.VISIBLE
            }
            now.limiting -> {
                guardPill.say("LIMIT")
                guardPill.background = GradientDrawable().apply {
                    cornerRadius = context.resources.displayMetrics.density * 8f
                    setColor(Color.rgb(194, 120, 18))
                }
                guardPill.contentDescription = "Peak limiter active"
                guardPill.visibility = View.VISIBLE
            }
            else -> guardPill.visibility = View.GONE
        }

        corrected.say(now.headphones)
        heardWith.say(now.ears)
        toneRow.visibility = if (now.tone == null) View.GONE else View.VISIBLE
        toneValue.say(now.tone.orEmpty())
        if (toneValue.contentDescription?.toString() != now.toneSpoken) toneValue.contentDescription = now.toneSpoken
        val live = if (now.covered) View.ACCESSIBILITY_LIVE_REGION_NONE else View.ACCESSIBILITY_LIVE_REGION_POLITE
        if (corrected.accessibilityLiveRegion != live) corrected.accessibilityLiveRegion = live

        when (now.source) {
            ActiveSource.STREAM -> {
                folder.visibility = View.VISIBLE
                folder.setImageResource(R.drawable.ic_stream)
                folder.contentDescription = "Audio server setup"
                folder.tooltipText = "Audio server setup"
                folder.setOnClickListener { actions.streamSettings() }
            }
            ActiveSource.MUSIC -> {
                folder.visibility = View.VISIBLE
                folder.setImageResource(R.drawable.ic_folder)
                folder.contentDescription = "Choose files"
                folder.tooltipText = "Choose files"
                folder.setOnClickListener { actions.chooseFiles() }
            }
            ActiveSource.APPS -> folder.visibility = View.GONE
            ActiveSource.EXT -> {
                folder.visibility = View.VISIBLE
                folder.setImageResource(PlatformExt.iconRes())
                folder.contentDescription = PlatformExt.sheetHeading
                folder.tooltipText = PlatformExt.sheetHeading
                folder.setOnClickListener { actions.extSetup() }
            }
        }
        trackTitle.say(now.track.title)
        trackLine.say(now.track.line)
        val label = if (now.playing) "Pause" else "Play"
        if (play.contentDescription != label) {
            play.contentDescription = label
            play.tooltipText = label
            play.setImageResource(if (now.playing) R.drawable.ic_pause else R.drawable.ic_play)
        }

        val notice = now.notice
        val dimmed = notice?.dimmed == true
        picture.dimmed = dimmed
        when {
            now.message.isNotEmpty() -> {
                cardTitle.say(now.message)
                cardBody.say("Tap to close.")
                card.isClickable = true
                card.setOnClickListener { actions.dismissMessage() }
            }
            notice != null -> {
                cardTitle.say(notice.title)
                cardBody.say(notice.body)
                card.setOnClickListener(null)
                card.isClickable = false
            }
        }
        card.visibility = if (now.message.isNotEmpty() || notice != null) View.VISIBLE else View.GONE
    }
}

/** Which room of how many, as dots. Said in words by the room's name, so hidden from TalkBack. */
@SuppressLint("ViewConstructor")
private class Dots(context: MainActivity) : View(context) {
    private var count = 0
    private var at = -1
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    fun show(count: Int, at: Int) {
        if (count == this.count && at == this.at) return
        this.count = count
        this.at = at
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        if (count < 2) return
        val density = resources.displayMetrics.density
        val step = minOf(15 * density, width.toFloat() / count)
        val start = (width - step * (count - 1)) / 2
        for (i in 0 until count) {
            paint.color = if (i == at) Look.ink else Look.line
            canvas.drawCircle(start + i * step, height / 2f, minOf(3.5f * density, step / 3), paint)
        }
    }
}
