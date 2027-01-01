package org.openheadstage.app

import android.content.Intent

/** When sound may start by itself. No Android objects here, so that tests can run it. */
class FocusResume {
    /** True if the return of audio focus should start the sound again. */
    var pending = false
        private set

    fun lostForAWhile(playing: Boolean) {
        if (playing) pending = true
    }

    /** A resume, a pause the owner asked for, or focus lost for good. */
    fun forget() {
        pending = false
    }

    /** Headphones are gone: nothing may resume. True if there was anything to stop. */
    fun unplugged(playing: Boolean): Boolean {
        val had = playing || pending
        pending = false
        return had
    }
}

/**
 * Only the MeasureStart alias takes the commands MEASURE and PROBE, as it
 * requires a permission that adb has and ordinary apps do not. A start repeated
 * from Recents is ignored.
 */
fun adbCommand(command: String, action: String?, component: String?, flags: Int): Boolean =
    action == "org.openheadstage.app.$command" &&
        component == "org.openheadstage.app.MeasureStart" &&
        flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0
