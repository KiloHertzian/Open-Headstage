package org.openheadstage.app

import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FeedRunTest {
    private val log = CopyOnWriteArrayList<String>()
    private val none: (Stop) -> PcmSink = { PcmSink { _, _, _, _ -> } }

    private fun run(source: Feed, sink: (Stop) -> PcmSink = none, finish: () -> Boolean = { true }) =
        FeedRun(source, sink, finish) { _, e -> log.add("failed: ${e.message}") }

    private fun source(captures: Boolean, body: (PcmSink, Stop) -> Unit) = object : Feed {
        override val title = "test"
        override val captures = captures
        override fun run(sink: PcmSink, stop: Stop) = body(sink, stop)
    }

    private fun CountDownLatch.reached() = assertTrue(await(5, TimeUnit.SECONDS))

    /** What `SharedPreferences.Editor.commit` does: an interrupt ends the wait, and nobody hears of it. */
    private fun commit(written: CountDownLatch): Boolean = try {
        written.await(5, TimeUnit.SECONDS)
    } catch (_: InterruptedException) {
        false
    }

    @Test
    fun aPauseDuringACommitStillEndsTheCapture() {
        val begun = CountDownLatch(1)
        val written = CountDownLatch(1)
        val ended = CountDownLatch(1)
        val run = run(
            source(captures = true) { _, stop ->
                begun.countDown()
                log.add("committed ${commit(written)}")
                while (!stop.asked) stop.waited(10)
                ended.countDown()
            },
        )
        begun.reached()
        val disk = Thread { Thread.sleep(200); written.countDown() }.apply { start() }
        run.end()
        assertEquals("ended when end() returns", 0, ended.count)
        assertEquals("and the write was not spoiled", listOf("committed true"), log)
        disk.join()
    }

    @Test
    fun aSecondCaptureWaitsForTheFirstToEnd() {
        val begun = CountDownLatch(1)
        val written = CountDownLatch(1)
        val second = CountDownLatch(1)
        val first = run(
            source(captures = true) { _, _ ->
                log.add("first begins")
                begun.countDown()
                commit(written)
                log.add("first ends")
            },
        )
        begun.reached()
        first.end(ms = 50) // gives up waiting
        val skipped = run(source(captures = true) { _, _ -> log.add("skipped begins") })
        val last = run(source(captures = true) { _, _ -> log.add("second begins"); second.countDown() })
        skipped.end(ms = 50)
        assertFalse("two at once", second.await(200, TimeUnit.MILLISECONDS))
        written.countDown()
        second.reached()
        last.end()
        skipped.end()
        assertEquals(listOf("first begins", "first ends", "second begins"), log)
    }

    @Test
    fun aFileThatWaitsInACallIsInterrupted() {
        val begun = CountDownLatch(1)
        val run = run(source(captures = false) { _, _ -> begun.countDown(); Thread.sleep(60_000) })
        begun.reached()
        val start = System.nanoTime()
        run.end(ms = 5_000)
        assertTrue(System.nanoTime() - start < 2_000_000_000)
        assertTrue(log.isEmpty())
    }

    @Test
    fun onlyAFailureThatNobodyAskedForIsReported() {
        val failed = CountDownLatch(1)
        FeedRun(source(captures = true) { _, _ -> throw IOException("gone") }, none, { true }) { _, _ -> failed.countDown() }
        failed.reached()
        val begun = CountDownLatch(1)
        val run = run(source(captures = true) { _, stop ->
            begun.countDown()
            while (!stop.asked) stop.waited(10)
            throw IOException("closed under us")
        })
        begun.reached()
        run.end()
        assertTrue(log.isEmpty())
    }

    @Test
    fun theEndOfAFileIsPlayedButNotAfterAStop() {
        var left = 3
        val done = CountDownLatch(1)
        run(source(captures = false) { _, _ -> }, finish = { (--left == 0).also { if (it) done.countDown() } })
        done.reached()
        val begun = CountDownLatch(1)
        val run = run(
            source(captures = true) { _, stop ->
                begun.countDown()
                while (!stop.asked) stop.waited(10)
            },
            finish = { log.add("finish"); true },
        )
        begun.reached()
        run.end()
        assertTrue("the queue belongs to the next source by now", log.isEmpty())
    }

    @Test
    fun wakingEndsTheWaitButIsNoStop() {
        val stop = Stop()
        assertFalse(stop.waited(1))
        stop.wake()
        stop.wake()
        assertTrue(stop.waited(5_000))
        assertFalse("many calls, one wait", stop.waited(1))
        assertFalse(stop.asked)
        stop.ask()
        assertTrue(stop.waited(5_000))
        assertTrue(stop.asked)
    }
}
