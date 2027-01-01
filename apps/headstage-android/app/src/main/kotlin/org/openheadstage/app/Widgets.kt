package org.openheadstage.app

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.graphics.drawable.StateListDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.Button
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/** The colours and shapes of the approved pictures. */
object Look {
    val bg = Color.parseColor("#282a2e")
    val studio = Color.parseColor("#141210")
    val ink = Color.parseColor("#eceef0")
    val onInk = Color.parseColor("#1a1c1f")
    val muted = Color.parseColor("#a9aeb5")
    val warm = Color.parseColor("#c4c0b8")
    val line = Color.parseColor("#4b5057")
    val track = Color.parseColor("#15171a")
    val stage = Color.parseColor("#1a1c1f")
    val left = Color.parseColor("#62c6ec")
    val right = Color.parseColor("#f58f72")
    private val ripple = ColorStateList.valueOf(Color.parseColor("#40888888"))

    /** Ink on the selected part, light on the rest. */
    val onChoice = ColorStateList(
        arrayOf(intArrayOf(android.R.attr.state_selected), intArrayOf()),
        intArrayOf(onInk, ink),
    )

    fun Context.dp(value: Float) = value * resources.displayMetrics.density
    fun Context.dp(value: Int) = Math.round(dp(value.toFloat()))
    fun Context.sp(value: Float) =
        TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, value, resources.displayMetrics)

    fun Context.box(fill: Int, radius: Int, stroke: Int = 0, strokeColor: Int = line) = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(radius.toFloat())
        if (stroke > 0) setStroke(dp(stroke), strokeColor)
    }

    fun touch(content: Drawable, mask: Drawable? = null): Drawable = RippleDrawable(ripple, content, mask)

    fun selectable(selected: Drawable, other: Drawable): Drawable = touch(
        StateListDrawable().apply {
            addState(intArrayOf(android.R.attr.state_selected), selected)
            addState(intArrayOf(), other)
        },
    )

    /** For a row or a box that is tapped: TalkBack calls it a button. */
    val asButton = object : View.AccessibilityDelegate() {
        override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
            super.onInitializeAccessibilityNodeInfo(host, info)
            info.className = Button::class.java.name
        }
    }

    fun Context.text(value: CharSequence, size: Float, color: Int = ink, bold: Boolean = false) =
        TextView(this).apply {
            text = value
            textSize = size
            setTextColor(color)
            if (bold) typeface = android.graphics.Typeface.create("sans-serif-medium", android.graphics.Typeface.BOLD)
        }

    /** One line that ends in dots when it is too long. */
    fun TextView.oneLine() = apply {
        isSingleLine = true
        ellipsize = TextUtils.TruncateAt.END
    }

    fun Context.column(vararg views: View) = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        views.forEach { addView(it) }
    }

    fun Context.row(vararg views: View) = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        views.forEach { addView(it) }
    }

    fun wide(height: Int = ViewGroup.LayoutParams.WRAP_CONTENT, weight: Float = 0f) =
        LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, height, weight)

    fun sized(width: Int, height: Int = ViewGroup.LayoutParams.WRAP_CONTENT, weight: Float = 0f) =
        LinearLayout.LayoutParams(width, height, weight)

    fun <T : View> T.placed(params: ViewGroup.LayoutParams) = apply { layoutParams = params }

    fun <T : View> T.margins(left: Int = 0, top: Int = 0, right: Int = 0, bottom: Int = 0) = apply {
        (layoutParams as ViewGroup.MarginLayoutParams).setMargins(
            context.dp(left), context.dp(top), context.dp(right), context.dp(bottom),
        )
    }

    /** A round or square button that is only an icon; `label` is what TalkBack says. */
    fun Context.iconButton(icon: Int, label: String, back: Drawable?, color: Int = ink, size: Int = 24) =
        ImageButton(this).apply {
            setImageResource(icon)
            imageTintList = ColorStateList.valueOf(color)
            scaleType = ImageView.ScaleType.FIT_CENTER
            contentDescription = label
            tooltipText = label
            background = back ?: touch(box(Color.TRANSPARENT, 24), box(Color.WHITE, 24))
            minimumWidth = dp(48)
            minimumHeight = dp(48)
            icon(size, size)
        }

    /** Keeps the icon at this size whatever the size of the button. */
    fun ImageButton.icon(width: Int, size: Int) = apply {
        addOnLayoutChangeListener { view, l, t, r, b, _, _, _, _ ->
            val side = ((r - l) - view.context.dp(size)).coerceAtLeast(0) / 2
            val top = ((b - t) - view.context.dp(size)).coerceAtLeast(0) / 2
            if (view.paddingLeft != side || view.paddingTop != top) {
                view.post { view.setPadding(side, top, side, top) }
            }
        }
    }
}

/**
 * A button with an icon beside or above its words, both in the middle. TalkBack
 * reads it as one button, and says when it is the selected one.
 */
class Choice(
    context: Context,
    icon: Int,
    label: String,
    stacked: Boolean = false,
    compact: Boolean = false,
) : LinearLayout(context) {
    init {
        with(Look) {
            orientation = if (stacked) VERTICAL else HORIZONTAL
            gravity = Gravity.CENTER
            isClickable = true
            isFocusable = true
            val padH = context.dp(if (compact) 5 else 8)
            val padV = context.dp(8)
            setPadding(padH, padV, padH, padV)
            val iconPx = context.dp(if (compact) 20 else 24)
            addView(
                ImageView(context).apply {
                    setImageResource(icon)
                    imageTintList = onChoice
                    isDuplicateParentStateEnabled = true
                    importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
                },
                LayoutParams(iconPx, iconPx),
            )
            addView(
                context.text(label, if (compact) 14.5f else 16f).apply {
                    setTextColor(onChoice)
                    gravity = Gravity.CENTER
                    isDuplicateParentStateEnabled = true
                    if (compact) oneLine()
                },
                LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply {
                    if (stacked) topMargin = context.dp(6) else marginStart = context.dp(if (compact) 5 else 8)
                },
            )
        }
    }

    override fun getAccessibilityClassName(): CharSequence = Button::class.java.name
}
