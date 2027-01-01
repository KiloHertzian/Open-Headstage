package org.openheadstage.app

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min

// The pages of the sheet "Headphones". Each builds its views once and returns
// what brings them up to date.

private const val NONE = "No correction: my headphones or amp already correct this"
private const val NETWORK = "Downloads come from GitHub, when you pick a headphone. " +
    "GitHub then sees your network address and which headphone it is."
private const val OWN = "AutoEq's own"
private const val SEAL = "Lists in-ear models and targets only. Push the tips in until the bass is full; " +
    "a loose tip loses bass."
private const val ROOM = "A boost is made by turning everything else down, so that nothing distorts."

private fun TextView.say(words: String) {
    if (text.toString() != words) text = words
}

private fun View.showIf(on: Boolean) {
    val now = if (on) View.VISIBLE else View.GONE
    if (visibility != now) visibility = now
}

/** What is on its way, what went wrong, or what is wrong with the files. */
private fun Sheets.status(body: LinearLayout, quiet: () -> Boolean = { false }): () -> Unit = with(Look) {
    with(context) {
        val words = body.line("", 15f, top = 10)
        words.background = box(stage, 14, 1)
        words.setPadding(dp(14), dp(12), dp(14), dp(12))
        words.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        return@with {
            val now = Eq.busy?.words ?: Eq.error.ifEmpty { Eq.news }.ifEmpty { Eq.state.note }
            words.say(now)
            words.showIf(now.isNotEmpty() && (!quiet() || Eq.error.isNotEmpty()))
        }
    }
}

/** A button that does nothing until it is tapped a second time. The update puts its first words back. */
private fun Sheets.twice(sure: String, act: () -> Unit): Pair<Button, (String) -> Unit> {
    var armed = false
    lateinit var button: Button
    button = button("") {
        if (armed) {
            act()
        } else {
            armed = true
            button.text = sure
        }
    }
    return button to { words ->
        armed = false
        button.text = words
    }
}

/** Runs `update` when the correction has changed since it last ran. */
private fun onChange(update: () -> Unit): () -> Unit {
    var seen = -1
    return {
        if (seen != Eq.version) {
            seen = Eq.version
            update()
        }
    }
}

private fun View.hideKeyboard() {
    context.getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(windowToken, 0)
    clearFocus()
}

internal fun Sheets.headphones(body: LinearLayout): () -> Unit = with(Look) {
    with(context) {
        val none = entry(text(NONE, 16f))
        none.setOnClickListener { Eq.none() }
        body.addView(none, wide())
        body.line(NETWORK, 14f, muted, top = 12)

        val all = part("All headphones") { Eq.inEar(false) }
        val inEar = part("In-ear only") { Eq.inEar(true) }
        val kinds = halves(all, inEar)
        body.addView(kinds, wide())
        kinds.margins(top = 12)
        val seal = body.line(SEAL, 14f, muted, top = 8)

        val field = EditText(context).apply {
            textSize = 16f
            setTextColor(ink)
            setHintTextColor(muted)
            isSingleLine = true
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            // In a turned phone the keyboard would otherwise cover the whole screen.
            imeOptions = EditorInfo.IME_ACTION_SEARCH or EditorInfo.IME_FLAG_NO_EXTRACT_UI or
                EditorInfo.IME_FLAG_NO_FULLSCREEN
            background = box(track, 14, 1)
            setPadding(dp(14), dp(10), dp(14), dp(10))
            minHeight = dp(48)
            setText(Eq.query)
            setOnEditorActionListener { view, _, _ ->
                view.hideKeyboard()
                true
            }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable) {
                    Eq.seen()
                    Eq.search(s.toString())
                }
            })
        }
        val clear = button("Clear") { field.setText("") }
        val search = row(field.placed(sized(0, weight = 1f)), clear.placed(sized(-2)).apply { margins(left = 8) })
        body.addView(search, wide())
        search.margins(top = 8)
        // A turned phone with the keyboard up has room for the field and one result:
        // the heading goes and the field moves to the top.
        var cramped = false
        var top = false
        val status = status(body) { cramped && Eq.query.isNotBlank() }
        body.viewTreeObserver.addOnGlobalLayoutListener {
            val scroll = body.parent as? ScrollView ?: return@addOnGlobalLayoutListener
            val sheet = scroll.parent as ViewGroup
            // The sheet itself may shrink only at a later layout, or not until something else asks for one.
            @Suppress("DEPRECATION") // What replaces it is not in Android 10.
            val keyboard = body.rootWindowInsets?.systemWindowInsetBottom ?: 0
            val room = min(sheet.height, resources.displayMetrics.heightPixels - keyboard)
            val now = field.isFocused && room < dp(220)
            if (now != cramped) {
                cramped = now
                top = now
                sheet.getChildAt(0).showIf(!now)
                status()
            } else if (top) {
                top = false
                scroll.scrollTo(0, search.top)
            }
        }

        val results = column()
        results.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        body.addView(results, wide())

        // The picked headphone.
        val picked = column()
        body.addView(picked, wide())
        val name = picked.line("", 19f, top = 18, bold = true)
        name.isAccessibilityHeading = true
        val who = picked.line("", 15f, muted, top = 2)
        // The curve and the sliders are there without a headphone too.
        val curve = CurveView(context)
        body.addView(curve, wide())
        curve.margins(top = 10)
        val compared = column()
        body.addView(compared, wide())
        val on = part("Corrected") { Eq.compare(true) }
        val off = part("Not corrected") { Eq.compare(false) }
        val switch = halves(on, off)
        compared.addView(switch, wide())
        switch.margins(top = 10)
        val level = compared.line("", 14f, muted, top = 8)

        val sliders = column()
        body.addView(sliders, wide())
        val bass = slider(sliders, "Bass") { Eq.tone(it, Eq.tone.second) }
        val treble = slider(sliders, "Treble") { Eq.tone(Eq.tone.first, it) }
        val reset = button("Reset bass and treble") { Eq.tone(0, 0) }
        sliders.addView(reset, wide())
        reset.margins(top = 4)
        val boost = sliders.line(ROOM, 14f, muted, top = 8)
        var jump = toSliders
        toSliders = false
        body.viewTreeObserver.addOnGlobalLayoutListener {
            if (jump && sliders.height > 0) {
                jump = false
                (body.parent as? ScrollView)?.scrollTo(0, sliders.top)
            }
        }

        // What else there is for the picked headphone.
        val more = column()
        body.addView(more, wide())
        val target = text("", 16f).apply { gravity = Gravity.END }
        val arrow = ImageView(context).apply {
            setImageResource(R.drawable.ic_next)
            imageTintList = android.content.res.ColorStateList.valueOf(muted)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val targetRow = row(
            text("Target", 16f, muted),
            target.placed(sized(0, weight = 1f)).apply { margins(left = 12, right = 4) },
            arrow.placed(sized(dp(24), dp(24))),
        ).apply {
            minimumHeight = dp(52)
            setPadding(dp(14), dp(6), dp(10), dp(6))
            isClickable = true
            isFocusable = true
            accessibilityDelegate = asButton
            background = touch(box(stage, 14, 1))
            setOnClickListener { show(Sheets.Kind.TARGETS) }
        }
        more.addView(targetRow, wide())
        targetRow.margins(top = 14)
        val credit = more.line("", 14f, muted, top = 6)
        val again = button("Download again") { Eq.refresh() }
        more.addView(again, wide())
        again.margins(top = 14)

        val (remove, removeWords) = twice("Tap again to remove them and your choice") { Eq.clear() }
        body.addView(remove, wide())
        remove.margins(top = 8)
        val by = body.line("", 14f, muted, top = 14)
        val licence = button("Licence") { show(Sheets.Kind.LICENCE) }
        body.addView(licence, wide())
        licence.margins(top = 8)

        var listed: List<Found>? = null
        var asked = ""
        val marks = mutableListOf<() -> Unit>()
        return@with onChange {
            val state = Eq.state
            none.isSelected = state.path.isEmpty()
            val hint = "Search %,d headphones".format(Locale.US, state.listed)
            if (field.hint?.toString() != hint) field.hint = hint
            if (field.text.toString() != Eq.query) field.setText(Eq.query)
            val typing = Eq.query.isNotBlank()
            clear.showIf(Eq.query.isNotEmpty())
            status()

            val fresh = Eq.searched == Eq.query
            if (!typing) {
                results.removeAllViews()
                marks.clear()
                listed = null
            } else if (Eq.found !== listed || (fresh && asked != Eq.searched)) {
                listed = Eq.found
                asked = Eq.searched
                results.removeAllViews()
                marks.clear()
                for (one in Eq.found) {
                    val (entry, mark) = found(one)
                    marks += mark
                    results.addView(entry, wide())
                    entry.margins(top = 8)
                }
                if (Eq.found.isEmpty() && fresh) {
                    results.line("Nothing found. Try fewer words, such as the model alone.", 15f, top = 12)
                }
                top = cramped
            }
            marks.forEach { it() }

            all.isSelected = !state.inEar
            inEar.isSelected = state.inEar
            seal.showIf(state.inEar)

            picked.showIf(!typing && state.path.isNotEmpty())
            more.showIf(!typing && state.path.isNotEmpty())
            name.say(state.name)
            who.say(measuredLine(state.form, state.measurer, state.rig))
            val (low, high) = Eq.tone
            curve.show(Eq.curve)
            curve.showIf(!typing && (Eq.plays || low != 0 || high != 0))
            compared.showIf(!typing && state.path.isNotEmpty() && Eq.plays)
            sliders.showIf(!typing)
            bass(low)
            treble(high)
            reset.isEnabled = low != 0 || high != 0
            boost.showIf(low > 0 || high > 0)
            on.isSelected = state.corrected
            off.isSelected = !state.corrected
            level.say(levelWords(state.levelDb))
            target.say(state.target.ifEmpty { OWN })
            val chosen = Eq.targets.firstOrNull { it.chosen && it.name.isNotEmpty() }
            credit.say(chosen?.let { listOf(it.credit, it.terms, it.warning).filter(String::isNotEmpty).joinToString("\n") }.orEmpty())
            credit.showIf(chosen != null)

            remove.showIf(state.bytes > 0 && !typing)
            removeWords("Remove downloads (${sizeWords(state.bytes)})")
            by.say(Eq.about.lineSequence().first())
        }
    }
}

/** One result, and what brings its marks up to date. TalkBack stops at it once. */
private fun Sheets.found(one: Found): Pair<View, () -> Unit> = with(Look) {
    with(context) {
        val words = column(text(one.name, 17f, bold = true), text(measuredLine(one.form, one.measurer, one.rig), 15f, muted))
        val here = text("On this phone", 14f)
        words.addView(here)
        val entry = entry(words).apply {
            setOnClickListener {
                hideKeyboard()
                Eq.pick(one)
                // What happens next is said under the search field.
                var up: android.view.ViewParent? = parent
                while (up != null && up !is ScrollView) up = up.parent
                (up as? ScrollView)?.smoothScrollTo(0, 0)
            }
        }
        entry to {
            entry.isSelected = one.path == Eq.state.path
            here.showIf(one.here)
        }
    }
}

/** The two parts of a switch, side by side. */
private fun Sheets.halves(first: View, second: View): LinearLayout = with(Look) {
    with(context) {
        row(first.placed(sized(0, -1, 1f)), second.placed(sized(0, -1, 1f))).apply {
            isBaselineAligned = false
            background = box(track, 14, 1)
            setPadding(dp(1), dp(1), dp(1), dp(1))
        }
    }
}

/**
 * A slider from -6 to +6 dB with its name and value above it, and what moves it
 * to a value. TalkBack reads the name and the value from the slider itself.
 */
private fun Sheets.slider(into: LinearLayout, name: String, move: (Int) -> Unit): (Int) -> Unit = with(Look) {
    with(context) {
        val label = text(name, 16f)
        val value = text("", 16f).apply { gravity = Gravity.END }
        val words = row(label.placed(sized(0, weight = 1f)), value.placed(sized(-2)))
        for (one in listOf(label, value)) one.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        into.addView(words, wide())
        words.margins(top = 14)
        val bar = ZeroBar(context).apply {
            max = 2 * TONE_STEPS
            keyProgressIncrement = 1
            progress = TONE_STEPS
            thumbTintList = android.content.res.ColorStateList.valueOf(ink)
            // No filled part: zero is in the middle, not at the left end.
            progressTintList = android.content.res.ColorStateList.valueOf(android.graphics.Color.TRANSPARENT)
            // The theme draws this one faintly.
            progressBackgroundTintList = android.content.res.ColorStateList.valueOf(muted)
            minimumHeight = dp(48)
            setPadding(dp(16), dp(14), dp(16), dp(14))
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(bar: SeekBar, progress: Int, fromUser: Boolean) {
                    if (fromUser) move(progress - TONE_STEPS)
                }
                override fun onStartTrackingTouch(bar: SeekBar) {}
                override fun onStopTrackingTouch(bar: SeekBar) {}
            })
        }
        into.addView(bar, wide())
        return@with { steps: Int ->
            if (bar.progress != steps + TONE_STEPS) bar.progress = steps + TONE_STEPS
            value.say(toneWords(steps))
            val spoken = toneSpoken(steps)
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                bar.contentDescription = name
                if (bar.stateDescription?.toString() != spoken) bar.stateDescription = spoken
            } else {
                bar.contentDescription = "$name, $spoken"
            }
        }
    }
}

/** One half of a switch. */
private fun Sheets.part(words: String, choose: () -> Unit): TextView = with(Look) {
    with(context) {
        text(words, 16f).apply {
            setTextColor(onChoice)
            gravity = Gravity.CENTER
            minHeight = dp(52)
            setPadding(dp(8), dp(8), dp(8), dp(8))
            isClickable = true
            isFocusable = true
            accessibilityDelegate = asButton
            background = selectable(box(ink, 12), box(android.graphics.Color.TRANSPARENT, 12))
            setOnClickListener { choose() }
        }
    }
}

internal fun Sheets.targets(body: LinearLayout): () -> Unit = with(Look) {
    with(context) {
        val status = status(body)
        val list = column()
        body.addView(list, wide())
        var shown: Pair<List<EqTarget>, EqState>? = null
        return@with onChange {
            status()
            val state = Eq.state
            if (shown?.first === Eq.targets && shown?.second == state) return@onChange
            shown = Eq.targets to state
            list.removeAllViews()
            if (!state.measured) {
                list.line(
                    "AutoEq has no published measurement of this headphone, so its own correction is the only one. " +
                        "Another measurement of the same headphone may be in the list.",
                    15f, top = 8,
                )
            } else if (state.form == "over-ear") {
                list.line("No over-ear target comes with the app. To use another one, import it from a file.", 15f, top = 8)
                if (state.inEar) list.line("Over-ear targets are not listed while \"In-ear only\" is on.", 15f, top = 8)
            }
            for (one in Eq.targets) {
                val words = column(text(one.name.ifEmpty { OWN }, 17f, bold = true))
                for (more in listOf(one.credit, one.terms)) {
                    if (more.isNotEmpty()) words.addView(text(more, 14f, muted))
                }
                if (one.warning.isNotEmpty()) words.addView(text(one.warning, 15f).apply { setPadding(0, dp(6), 0, 0) })
                val entry = entry(words)
                entry.isSelected = one.chosen
                entry.setOnClickListener {
                    Eq.target(one.name)
                    show(Sheets.Kind.HEADPHONES)
                }
                list.addView(entry, wide())
                entry.margins(top = 8)
                if (one.imported) {
                    val (remove, say) = twice("Tap again to remove ${one.name}") { Eq.forget(one.name) }
                    say("Remove ${one.name}")
                    list.addView(remove, wide())
                    remove.margins(top = 6)
                }
            }
            if (state.measured) {
                val pick = button("Import from a file") { context.pickTarget() }
                list.addView(pick, wide())
                pick.margins(top = 14)
            }
        }
    }
}

/** The questions about a target file. */
internal fun Sheets.importing(body: LinearLayout): () -> Unit = with(Look) {
    with(context) {
        val file = Eq.file ?: return@with {}
        body.line("New target: ${file.name}", 17f, bold = true)
        var rig: String? = null
        var form = Eq.state.form.ifEmpty { if (Eq.state.inEar) "in-ear" else "over-ear" }
        lateinit var use: Button
        fun question(words: String, answers: List<Pair<String, String>>, first: String?, take: (String) -> Unit) {
            body.line(words, 17f, top = 18, bold = true).isAccessibilityHeading = true
            val entries = answers.map { (label, value) -> entry(text(label, 16f)).apply { isSelected = value == first } }
            entries.forEachIndexed { i, entry ->
                entry.setOnClickListener {
                    entries.forEach { it.isSelected = it === entry }
                    take(answers[i].second)
                }
                body.addView(entry, wide())
                entry.margins(top = 8)
            }
        }
        question("What was it measured on?", RIGS, null) {
            rig = it
            use.isEnabled = true
            use.text = "Use this target"
        }
        question("Which headphones is it for?", FORMS, form) { form = it }
        use = button("Choose a device first") {
            rig?.let {
                Eq.import(it, form)
                show(Sheets.Kind.TARGETS)
            }
        }
        use.isEnabled = false
        body.addView(use, wide())
        use.margins(top = 14)
        return@with {}
    }
}

internal fun Sheets.licence(body: LinearLayout): () -> Unit {
    for (paragraph in markdownParagraphs(Eq.about)) body.line(paragraph, 15f, top = 10)
    return {}
}

/** What correction and sliders add and take away, from 20 Hz to 20 kHz. */
private class CurveView(context: Context) : View(context) {
    private var curve = FloatArray(0)
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val path = Path()

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
    }

    fun show(now: FloatArray) {
        if (now === curve) return
        curve = now
        contentDescription = curveWords(now)
        invalidate()
    }

    private fun dp(value: Float) = value * resources.displayMetrics.density

    override fun onMeasure(width: Int, height: Int) {
        setMeasuredDimension(MeasureSpec.getSize(width), dp(190f).toInt())
    }

    override fun onDraw(canvas: Canvas) {
        if (curve.size < 2) return
        paint.textSize = with(Look) { context.sp(14f) }
        val most = max(12f, 6 * ceil(curve.maxOf { abs(it) } / 6))
        val left = paint.measureText("+00") + dp(8f)
        val right = width - dp(4f)
        val top = paint.textSize / 2
        val bottom = height - paint.textSize - dp(10f)
        fun x(hz: Float) = left + (right - left) * ln(hz / 20) / ln(1000f)
        fun y(db: Float) = (top + bottom) / 2 - (bottom - top) / 2 * db / most

        paint.style = Paint.Style.FILL
        paint.strokeWidth = dp(1f)
        paint.textAlign = Paint.Align.RIGHT
        // A step of 6 dB, or 12 where the labels would run into each other.
        val step = if (y(0f) - y(6f) < paint.textSize * 1.3f) 12 else 6
        var db = -(most.toInt() / step * step)
        while (db <= most) {
            paint.color = if (db == 0) Look.muted else Look.line
            canvas.drawLine(left, y(db.toFloat()), right, y(db.toFloat()), paint)
            paint.color = Look.muted
            val label = if (db > 0) "+$db" else "$db".replace('-', '−')
            canvas.drawText(label, left - dp(8f), y(db.toFloat()) - (paint.ascent() + paint.descent()) / 2, paint)
            db += step
        }
        paint.textAlign = Paint.Align.CENTER
        for ((hz, label) in listOf(100f to "100 Hz", 1000f to "1 kHz", 10000f to "10 kHz")) {
            paint.color = Look.line
            canvas.drawLine(x(hz), top, x(hz), bottom, paint)
            paint.color = Look.muted
            canvas.drawText(label, x(hz), height - paint.descent() - dp(2f), paint)
        }

        path.rewind()
        curve.forEachIndexed { i, value ->
            val at = x(curveHz(i, curve.size))
            if (i == 0) path.moveTo(at, y(value)) else path.lineTo(at, y(value))
        }
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = dp(2f)
        paint.color = Look.ink
        canvas.drawPath(path, paint)
    }
}

/** A slider with a small mark in its middle, where nothing is changed. */
private class ZeroBar(context: Context) : SeekBar(context) {
    private val mark = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Look.muted }

    override fun onDraw(canvas: Canvas) {
        val dp = resources.displayMetrics.density
        val middle = paddingLeft + (width - paddingLeft - paddingRight) / 2f
        // Under the thumb, and long enough to show above and below it.
        canvas.drawRect(middle - dp, height / 2f - 14 * dp, middle + dp, height / 2f + 14 * dp, mark)
        super.onDraw(canvas)
    }

    // TalkBack must still take it for a slider.
    override fun getAccessibilityClassName(): CharSequence = SeekBar::class.java.name
}
