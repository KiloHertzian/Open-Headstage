package org.openheadstage.app

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.DashPathEffect
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Shader
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.view.View

/**
 * A picture that takes the room it is given. When the screen has to scroll it
 * asks only for its smallest height.
 */
abstract class Picture(context: Context, private val smallest: Int) : View(context) {
    var dimmed = false
        set(value) {
            if (field != value) {
                field = value
                invalidate()
            }
        }

    protected fun dp(value: Float) = value * resources.displayMetrics.density
    protected fun sp(value: Float) = with(Look) { context.sp(value) }

    override fun onMeasure(width: Int, height: Int) {
        val least = dp(smallest.toFloat()).toInt()
        val high = when (MeasureSpec.getMode(height)) {
            MeasureSpec.EXACTLY -> MeasureSpec.getSize(height)
            MeasureSpec.AT_MOST -> minOf(least, MeasureSpec.getSize(height))
            else -> least
        }
        setMeasuredDimension(MeasureSpec.getSize(width), high)
    }
}

/** Style A: the studio from the listener's chair, with the two speakers named. */
@SuppressLint("ViewConstructor")
class StudioView(
    context: Context,
    turned: Boolean,
    initialScene: StudioScene = StudioScene.MASTERING,
) : Picture(context, if (turned) 96 else 170) {
    private var currentScene: StudioScene = initialScene
    private var bitmap = BitmapFactory.decodeResource(resources, drawableForScene(initialScene))

    fun setScene(next: StudioScene) {
        if (next == currentScene) return
        currentScene = next
        bitmap = BitmapFactory.decodeResource(resources, drawableForScene(next))
        invalidate()
    }

    private companion object {
        fun drawableForScene(scene: StudioScene): Int = when (scene) {
            StudioScene.MASTERING, StudioScene.AUTO -> R.drawable.studio_mastering
            StudioScene.LISTENING -> R.drawable.studio_listening
            StudioScene.NEARFIELD -> R.drawable.studio_nearfield
            StudioScene.WALNUT -> R.drawable.studio_walnut
            StudioScene.CLASSIC -> R.drawable.studio
        }
    }
    private val paint = Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG)
    private val fade = Paint()
    private val words = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val grey = ColorMatrixColorFilter(
        ColorMatrix().apply {
            setSaturation(0.1f)
            postConcat(ColorMatrix().apply { setScale(0.5f, 0.5f, 0.5f, 1f) })
        },
    )
    private val where = RectF()

    init {
        contentDescription = "Drawing of a studio. The left speaker is marked blue, the right one orange."
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        // A little wider than the screen, as in the approved picture.
        val wide = w * 460f / 412f
        val high = wide * bitmap.height / bitmap.width
        val x = (w - wide) / 2
        // Too little height cuts the ceiling and the desk, not the speakers.
        val y = if (high <= h) (h - high) / 2 else (h / 2 - 0.47f * high).coerceIn(h - high, 0f)
        where.set(x, y, x + wide, y + high)
        paint.colorFilter = if (dimmed) grey else null
        canvas.drawBitmap(bitmap, null, where, paint)

        val top = maxOf(0f, y)
        val bottom = minOf(h, y + high)
        val depth = minOf(high * 0.24f, (bottom - top) / 3)
        shade(canvas, top, top + depth, Look.studio, Look.studio and 0x00FFFFFF)
        shade(canvas, bottom - depth, bottom, Look.studio and 0x00FFFFFF, Look.studio)

        if (dimmed) return
        val at = y + high * 0.56f
        tag(canvas, "Left", Look.left, at, left = true)
        tag(canvas, "Right", Look.right, at, left = false)
    }

    private fun shade(canvas: Canvas, from: Float, to: Float, first: Int, last: Int) {
        fade.shader = LinearGradient(0f, from, 0f, to, first, last, Shader.TileMode.CLAMP)
        canvas.drawRect(0f, from, width.toFloat(), to, fade)
    }

    private fun tag(canvas: Canvas, name: String, color: Int, middle: Float, left: Boolean) {
        words.textSize = sp(14f)
        val pad = dp(10f)
        val dot = dp(9f)
        val gap = dp(7f)
        val wide = pad + dot + gap + words.measureText(name) + pad
        val high = maxOf(dp(28f), words.textSize * 1.8f)
        val x = if (left) dp(12f) else width - dp(12f) - wide
        val y = (middle - high / 2).coerceIn(0f, maxOf(0f, height - high))
        paint.colorFilter = null
        paint.color = 0xE61A1C1F.toInt()
        canvas.drawRoundRect(x, y, x + wide, y + high, dp(8f), dp(8f), paint)
        paint.color = color
        val dotX = if (left) x + pad + dot / 2 else x + wide - pad - dot / 2
        canvas.drawCircle(dotX, y + high / 2, dot / 2, paint)
        words.color = Look.ink
        val textX = if (left) x + pad + dot + gap else x + pad
        canvas.drawText(name, textX, y + high / 2 - (words.ascent() + words.descent()) / 2, words)
    }
}

/** Style B: you and the two speakers seen from above, drawn on a 412 by 392 sheet. */
@SuppressLint("ViewConstructor")
class PlanView(context: Context, turned: Boolean) : Picture(context, if (turned) 150 else 250) {
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
    }
    private val words = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val room = Path().apply {
        moveTo(52f, 26f)
        lineTo(360f, 26f)
        lineTo(388f, 108f)
        lineTo(388f, 338f)
        quadTo(388f, 366f, 360f, 366f)
        lineTo(52f, 366f)
        quadTo(24f, 366f, 24f, 338f)
        lineTo(24f, 108f)
        close()
    }
    private val nose = Path().apply {
        moveTo(197f, 243f)
        lineTo(206f, 227f)
        lineTo(215f, 243f)
        close()
    }

    init {
        contentDescription = "Drawing seen from above, not to scale. You face two speakers, " +
            "the left one blue and the right one orange. Each speaker reaches both ears."
    }

    override fun onDraw(canvas: Canvas) {
        var scale = minOf(width / 372f, height / 348f)
        var high = height.toFloat()
        var note = note((340f * scale).toInt())
        // The note sits in the room, in the 54 units under the head. When large
        // text does not fit there, it goes under the room, which gets smaller.
        val under = note.height + dp(6f) > 54f * scale
        if (under) {
            note = note(width - dp(16f).toInt())
            high = height - note.height - dp(6f)
            scale = minOf(width / 372f, high / 348f)
        }
        val x = width / 2f - 206f * scale
        val y = high / 2f - 196f * scale
        canvas.save()
        canvas.translate(x, y)
        canvas.scale(scale, scale)
        fill.color = Look.stage
        canvas.drawPath(room, fill)
        line(canvas, room, Look.line, 1.5f)

        val alpha = if (dimmed) 31 else 255
        ray(canvas, 103f, 98f, 172f, 257f, Look.left, 5f, alpha, dotted = false)
        ray(canvas, 309f, 98f, 240f, 257f, Look.right, 5f, alpha, dotted = false)
        ray(canvas, 116f, 92f, 233f, 249f, Look.right, 2.5f, alpha, dotted = true)
        ray(canvas, 296f, 92f, 179f, 249f, Look.left, 2.5f, alpha, dotted = true)

        speaker(canvas, 98f, 74f, -27f)
        speaker(canvas, 314f, 74f, 27f)
        fill.color = Look.line
        canvas.drawPath(nose, fill)
        line(canvas, nose, Look.muted, 1.5f)
        fill.color = Look.line
        canvas.drawOval(175f, 236f, 237f, 308f, fill)
        stroke.pathEffect = null
        stroke.color = Look.muted
        stroke.strokeWidth = 1.5f
        canvas.drawOval(175f, 236f, 237f, 308f, stroke)
        fill.color = Look.left
        canvas.drawRoundRect(166f, 257f, 179f, 289f, 6f, 6f, fill)
        fill.color = Look.right
        canvas.drawRoundRect(233f, 257f, 246f, 289f, 6f, 6f, fill)
        canvas.restore()

        canvas.save()
        val foot = if (under) height.toFloat() else y + 362f * scale
        canvas.translate(x + 206f * scale - note.width / 2f, foot - note.height - dp(6f))
        note.draw(canvas)
        canvas.restore()

        // Words keep the size the owner chose, however small the drawing is.
        words.textSize = maxOf(sp(14f), sp(15f) * minOf(1f, scale / resources.displayMetrics.density))
        words.color = Look.ink
        // In a small drawing they go beside the room, when there is space.
        val ear = words.measureText("Right ear")
        val tight = words.measureText("Left") + words.measureText("Right") + dp(12f) > 134f * scale ||
            ear + dp(6f) > 132f * scale
        val beside = tight && ear + dp(16f) <= x + 24f * scale
        val left = x + 24f * scale - dp(8f)
        val right = x + 388f * scale + dp(8f)
        val speakers = y + 68f * scale
        val ears = y + 279f * scale
        if (beside) {
            word(canvas, "Left", left, speakers, Paint.Align.RIGHT)
            word(canvas, "Right", right, speakers, Paint.Align.LEFT)
            word(canvas, "Left ear", left, ears, Paint.Align.RIGHT)
            word(canvas, "Right ear", right, ears, Paint.Align.LEFT)
        } else {
            word(canvas, "Left", x + 139f * scale, speakers, Paint.Align.LEFT)
            word(canvas, "Right", x + 273f * scale, speakers, Paint.Align.RIGHT)
            word(canvas, "Left ear", x + 156f * scale, ears, Paint.Align.RIGHT)
            word(canvas, "Right ear", x + 256f * scale, ears, Paint.Align.LEFT)
        }
    }

    private fun word(canvas: Canvas, text: String, x: Float, y: Float, align: Paint.Align) {
        words.textAlign = align
        canvas.drawText(text, x, y, words)
    }

    /** The line at the foot of the picture; it wraps when it has to. */
    private fun note(wide: Int): StaticLayout {
        words.textAlign = Paint.Align.LEFT
        words.textSize = sp(14f)
        words.color = Look.muted
        val text = "You, seen from above. Not to scale."
        return StaticLayout.Builder.obtain(text, 0, text.length, words, wide.coerceAtLeast(1))
            .setAlignment(Layout.Alignment.ALIGN_CENTER)
            .build()
    }

    private fun line(canvas: Canvas, path: Path, color: Int, thick: Float) {
        stroke.pathEffect = null
        stroke.color = color
        stroke.strokeWidth = thick
        canvas.drawPath(path, stroke)
    }

    private fun ray(canvas: Canvas, x0: Float, y0: Float, x1: Float, y1: Float, color: Int, thick: Float, alpha: Int, dotted: Boolean) {
        stroke.color = color
        stroke.alpha = alpha
        stroke.strokeWidth = thick
        stroke.pathEffect = if (dotted) DashPathEffect(floatArrayOf(1f, 8f), 0f) else null
        val path = Path().apply {
            moveTo(x0, y0)
            lineTo(x1, y1)
        }
        canvas.drawPath(path, stroke)
        stroke.alpha = 255
    }

    private fun speaker(canvas: Canvas, x: Float, y: Float, turn: Float) {
        canvas.save()
        canvas.translate(x, y)
        canvas.rotate(turn)
        fill.color = 0xFF3A3D42.toInt()
        canvas.drawRoundRect(-27f, -18f, 27f, 18f, 5f, 5f, fill)
        stroke.pathEffect = null
        stroke.color = Look.muted
        stroke.strokeWidth = 1.5f
        canvas.drawRoundRect(-27f, -18f, 27f, 18f, 5f, 5f, stroke)
        stroke.color = Look.ink
        stroke.strokeWidth = 4f
        canvas.drawLine(-17f, 18f, 17f, 18f, stroke)
        canvas.restore()
    }
}
