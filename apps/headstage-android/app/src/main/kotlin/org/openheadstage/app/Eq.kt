package org.openheadstage.app

import android.os.Handler
import android.os.Looper
import java.io.File
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/**
 * The headphone correction as the screen sees it. One for the process. The
 * fields are read and written on the main thread; the library is called from
 * background threads only.
 */
object Eq {
    /** A choice on its way: whether something is downloaded, and what the sheet says about it. */
    class Busy(val downloading: Boolean, val words: String)

    /** A target file that waits for the answers about it. */
    class TargetFile(val name: String, val csv: String)

    var state = EqState()
        private set

    @Volatile
    var curve = FloatArray(0)
        private set
    var targets = listOf<EqTarget>()
        private set
    var about = ""
        private set
    var found = listOf<Found>()
        private set
    /** What is typed in the search field, and what [found] belongs to. */
    var query = ""
        private set
    var searched = ""
        private set
    var busy: Busy? = null
        private set
    var error = ""
        private set
    /** That a pick has worked, for somebody who is searching for the next one already. */
    var news = ""
        private set
    var file: TargetFile? = null
    /** Goes up with every change, so that the sheet redraws only then. */
    var version = 0
        private set

    private val main = Handler(Looper.getMainLooper())
    /** What answers at once, in order. */
    private val quick = Executors.newSingleThreadExecutor()
    /** Downloads and fits, each on a thread of its own: a newer pick must not wait for an older one. */
    private val slow = Executors.newCachedThreadPool()
    private val searches = Newest()
    private val choices = Newest()
    private val compares = Newest()
    /** Corrected or not, as last asked for; null when [state] says it. */
    private var asked: Boolean? = null
    private val slides = Newest()
    /** The sliders as last moved; null when [state] says it. */
    private var slid: Pair<Int, Int>? = null
    private var waiting: Runnable? = null

    val plays get() = state.plays
    /** Bass and treble, in steps of half a dB. */
    val tone get() = slid ?: (state.bass to state.treble)
    val words get() = headphonesWords(state, plays, busy?.downloading == true)

    /** For "Details" and the measurement report. */
    val line get() = "Headphone correction: " + when {
        state.path.isEmpty() -> "none"
        !plays || !state.corrected -> "off for ${state.name}"
        else -> "on for ${state.name}"
    } + if (tone == 0 to 0) "" else ", bass ${toneWords(tone.first)}, treble ${toneWords(tone.second)}"

    fun init(folder: File) {
        quick.execute {
            val failed = Native.eqOpen(folder.path, EqFetch())
            val text = Native.eqAbout()
            read()
            main.post {
                about = text
                error = failed.orEmpty()
                changed()
            }
        }
    }

    /** Runs on [quick]. A slider changes no target, and reading them takes longest. */
    private fun read(withTargets: Boolean = true) {
        val nowState = stateRow(Native.eqState())
        val nowCurve = Native.eqCurve()
        val nowTargets = if (withTargets) targetRows(Native.eqTargets(nowState.path.ifEmpty { null })) else null
        main.post {
            state = nowState
            curve = nowCurve
            targets = nowTargets ?: targets
            if (plays) found.firstOrNull { it.path == state.path }?.here = true
            changed()
        }
    }

    private fun changed() {
        version++
        PlatformExt.notifyDspParametersChanged()
        Player.noteChanged()
    }

    /** Searches after a short pause in the typing. */
    fun search(words: String) {
        if (words == query) return
        query = words
        val turn = searches.next()
        waiting?.let(main::removeCallbacks)
        if (words.isBlank()) {
            found = emptyList()
            searched = words
            news = ""
        } else {
            val ask = Runnable {
                quick.execute {
                    val rows = foundRows(Native.eqSearch(words))
                    main.post {
                        if (!searches.isNewest(turn)) return@post
                        found = rows
                        searched = words
                        changed()
                    }
                }
            }
            waiting = ask
            main.postDelayed(ask, PAUSE_MS)
        }
        changed()
    }

    fun pick(one: Found) {
        val typed = query
        val words = if (one.here) {
            "Getting the correction for ${one.name} ready."
        } else {
            "Downloading the correction for ${one.name}. The sound stays as it is until it is here."
        }
        val target = state.target.takeIf { one.path == state.path && it.isNotEmpty() }
        // The results stay until it has worked, to try another one if it has not.
        val done = {
            if (query == typed) search("") else if (state.path == one.path) news = "The correction for ${one.name} is on now."
        }
        choose(Busy(!one.here, words), done) { Native.eqChoose(one.path, target) }
    }

    fun none() = choose(null) { Native.eqChoose(null, null) }

    fun target(name: String) {
        val path = state.path
        choose(Busy(false, "Getting the correction ready. The sound stays as it is until then.")) {
            Native.eqChoose(path, name.ifEmpty { null })
        }
    }

    fun refresh() = choose(Busy(true, "Downloading the correction again.")) { Native.eqRefresh() }

    fun clear() = choose(null) { Native.eqClear() }

    /** A change of the correction. Only the answer to the newest one counts. */
    private fun choose(what: Busy?, done: () -> Unit = {}, call: () -> String?) {
        Measure.cancel("the headphone correction was changed")
        val turn = choices.next()
        busy = what
        error = ""
        news = ""
        changed()
        slow.execute {
            val failed = call()
            quick.execute {
                read()
                main.post {
                    if (!choices.isNewest(turn)) return@post
                    busy = null
                    error = failed.orEmpty()
                    if (failed == null) done()
                    changed()
                }
            }
        }
    }

    fun compare(on: Boolean) {
        if (on == (asked ?: state.corrected)) return
        asked = on
        val turn = compares.next()
        answer(quick, { if (compares.isNewest(turn)) asked = null }) { Native.eqCompare(on) }
    }

    /** Moves the sliders of the picked headphone. */
    fun tone(bass: Int, treble: Int) {
        if (bass to treble == tone) return
        slid = bass to treble
        val turn = slides.next()
        changed()
        answer(quick, { if (slides.isNewest(turn)) slid = null }, withTargets = false) {
            Native.eqTone(bass, treble)
        }
    }

    /** Which headphones and targets are listed. Nothing heard changes, so a measurement goes on. */
    fun inEar(on: Boolean) {
        error = ""
        quick.execute {
            val failed = Native.eqInEar(on)
            read()
            main.post {
                error = failed.orEmpty()
                val typed = query
                if (typed.isNotBlank()) {
                    query = ""
                    search(typed)
                }
                changed()
            }
        }
    }

    fun forget(target: String) = answer(quick) { Native.eqForget(target) }

    fun import(rig: String, form: String) {
        val one = file ?: return
        file = null
        answer(slow) { Native.eqImport(one.name, rig, form, one.csv) }
    }

    private fun answer(on: Executor, done: () -> Unit = {}, withTargets: Boolean = true, call: () -> String?) {
        Measure.cancel("the headphone correction was changed")
        error = ""
        on.execute {
            val failed = call()
            quick.execute {
                read(withTargets)
                main.post {
                    error = failed.orEmpty()
                    done()
                    changed()
                }
            }
        }
    }

    /** The person has moved on: the text of the last failure goes. */
    fun seen() {
        if (error.isNotEmpty()) fail("")
    }

    fun fail(words: String) {
        error = words
        changed()
    }

    private const val PAUSE_MS = 250L
}
