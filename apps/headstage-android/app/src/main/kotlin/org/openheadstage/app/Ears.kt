package org.openheadstage.app

import android.view.View
import android.widget.LinearLayout

/**
 * Whose ears to hear the room with: "Recorded", then the people by number. The
 * sheet stays up after a choice, so that one can be compared with another.
 */
internal fun Sheets.ears(body: LinearLayout): () -> Unit = with(Look) {
    with(context) {
        val unfit = body.line(EARS_UNFIT, 16f, bold = true)
        body.line(EARS_WHY, 16f, top = 4)
        body.line(EARS_WHOSE, 14f, muted, top = 8)

        val entries = mutableListOf<Pair<String?, View>>()
        fun choice(id: String?, name: String, note: String? = null): View {
            val words = listOfNotNull(text(name, 17f, bold = true), note?.let { text(it, 14f, muted) })
            val entry = entry(*words.toTypedArray())
            entry.setOnClickListener { Player.chooseEars(id) }
            entries += id to entry
            return entry
        }
        val recorded = choice(null, "Recorded", "The ears of the dummy head that recorded the room")
        body.addView(recorded, wide())
        recorded.margins(top = 14)
        for (two in Player.earChoices.chunked(2)) {
            val pair = row().apply { isBaselineAligned = false }
            two.forEachIndexed { i, one ->
                pair.addView(choice(one.id, one.name), sized(0, -1, 1f).apply { if (i > 0) marginStart = dp(8) })
            }
            body.addView(pair, wide())
            pair.margins(top = 8)
        }

        return@with {
            unfit.visibility = if (Player.earsFit) View.GONE else View.VISIBLE
            val heard = heardEars(Player.ears, Player.earsFit)
            for ((id, entry) in entries) {
                entry.isSelected = id == heard
                entry.isEnabled = Player.earsFit || id == null
                entry.alpha = if (entry.isEnabled) 1f else 0.45f
            }
        }
    }
}
