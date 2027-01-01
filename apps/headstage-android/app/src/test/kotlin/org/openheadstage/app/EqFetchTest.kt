package org.openheadstage.app

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import java.net.UnknownHostException
import javax.net.ssl.SSLException

private const val ALLOWED_URL =
    "https://raw.githubusercontent.com/openheadstage/openheadstage/main/eq.json"

class EqFetchTest {

    // Fake stands in for a real connection; every override the task lists is here.
    private class FakeConnection(
        private val code: Int = 200,
        private val body: ByteArray = ByteArray(0),
        private val contentLength: Long = -1L,
        private val failure: IOException? = null
    ) : HttpURLConnection(URL(ALLOWED_URL)) {

        val headers = mutableMapOf<String, String>()
        var disconnectCount = 0
        var streamOpened = false
        var streamClosed = false

        init {
            // Wrong values first, so the tests prove EqFetch actually set them.
            instanceFollowRedirects = true
            useCaches = true
            connectTimeout = 1
            readTimeout = 1
        }

        override fun getResponseCode(): Int {
            failure?.let { throw it }
            return code
        }

        override fun getContentLengthLong(): Long = contentLength

        override fun getInputStream(): InputStream {
            streamOpened = true
            return object : ByteArrayInputStream(body) {
                override fun close() {
                    streamClosed = true
                    super.close()
                }
            }
        }

        override fun disconnect() {
            disconnectCount++
        }

        override fun connect() {}

        override fun usingProxy(): Boolean = false

        override fun setRequestProperty(key: String, value: String) {
            headers[key] = value
        }
    }

    @Test
    fun onlyRawGithubHttpsAddressesAreAllowed() {
        var connected = false
        val fetch = EqFetch { connected = true; FakeConnection() }
        val bad = listOf(
            "http://raw.githubusercontent.com/a/b/c.json",
            "https://raw.githubusercontent.com.evil.com/a/b/c.json",
            "https://github.com/a/b/c.json",
            "ftp://raw.githubusercontent.com/a/b/c.json"
        )
        for (url in bad) {
            try {
                fetch.fetch(url)
                fail("expected IOException for $url")
            } catch (e: IOException) {
                assertEquals("the address is not allowed", e.message)
            }
        }
        assertFalse(connected)
    }

    @Test
    fun setsConnectionSettingsAndReturnsBody() {
        val body = "eq data".toByteArray()
        val fake = FakeConnection(body = body)
        val result = EqFetch { fake }.fetch(ALLOWED_URL)
        assertArrayEquals(body, result)
        assertFalse(fake.instanceFollowRedirects)
        assertFalse(fake.useCaches)
        assertEquals(10_000L, fake.connectTimeout.toLong())
        assertEquals(15_000L, fake.readTimeout.toLong())
        assertEquals(
            mapOf("User-Agent" to "open-headstage", "Accept-Encoding" to "identity"),
            fake.headers
        )
    }

    @Test
    fun nonOkResponseCodeThrowsWithCode() {
        try {
            EqFetch { FakeConnection(code = 404) }.fetch(ALLOWED_URL)
            fail("expected IOException")
        } catch (e: IOException) {
            assertEquals("the server answered with code 404", e.message)
        }
    }

    @Test
    fun filesAboveFourMbAreTooLarge() {
        // contentLengthLong says so: rejected before the stream is opened.
        val announced = FakeConnection(contentLength = (4 shl 20) + 1L, body = ByteArray(10))
        try {
            EqFetch { announced }.fetch(ALLOWED_URL)
            fail("expected IOException")
        } catch (e: IOException) {
            assertEquals("the file is too large", e.message)
        }
        assertFalse(announced.streamOpened)

        // Unknown length: caught while reading.
        val oversized = FakeConnection(contentLength = -1L, body = ByteArray((4 shl 20) + 1))
        try {
            EqFetch { oversized }.fetch(ALLOWED_URL)
            fail("expected IOException")
        } catch (e: IOException) {
            assertEquals("the file is too large", e.message)
        }
        assertTrue(oversized.streamClosed)
        assertEquals(1, oversized.disconnectCount)

        // Exactly 4 MB is allowed.
        val exact = ByteArray(4 shl 20)
        assertArrayEquals(exact, EqFetch { FakeConnection(body = exact) }.fetch(ALLOWED_URL))
    }

    @Test
    fun shortReadWithKnownLengthThrows() {
        try {
            EqFetch { FakeConnection(contentLength = 100L, body = ByteArray(50)) }.fetch(ALLOWED_URL)
            fail("expected IOException")
        } catch (e: IOException) {
            assertEquals("the connection ended early", e.message)
        }
        // Zero length with zero bytes read is fine.
        assertArrayEquals(
            ByteArray(0),
            EqFetch { FakeConnection(contentLength = 0L) }.fetch(ALLOWED_URL)
        )
    }

    @Test
    fun networkFailuresBecomePlainWords() {
        assertTranslation(UnknownHostException("no dns"), "there is no internet connection")
        assertTranslation(SocketTimeoutException("slow"), "the network did not answer in time")
        assertTranslation(SSLException("bad handshake"), "the connection is not safe")
        assertTranslation(IOException("boom"), "the network connection failed")
        // Our own messages pass through unwrapped.
        assertFetchThrows(IOException("the file is too large"), "the file is too large")
    }

    @Test
    fun alwaysDisconnectsAndClosesStreams() {
        val ok = FakeConnection(body = ByteArray(4))
        EqFetch { ok }.fetch(ALLOWED_URL)
        assertTrue(ok.streamClosed)
        assertEquals(1, ok.disconnectCount)

        // Failure before any stream: disconnect still runs, nothing to close.
        val failed = FakeConnection(code = 500)
        try {
            EqFetch { failed }.fetch(ALLOWED_URL)
            fail("expected IOException")
        } catch (e: IOException) {
            assertEquals("the server answered with code 500", e.message)
        }
        assertEquals(1, failed.disconnectCount)
        assertFalse(failed.streamOpened)
    }

    private fun assertTranslation(failure: IOException, message: String) {
        try {
            EqFetch { FakeConnection(failure = failure) }.fetch(ALLOWED_URL)
            fail("expected an IOException")
        } catch (e: IOException) {
            assertEquals(message, e.message)
            assertSame(failure, e.cause)
        }
    }

    private fun assertFetchThrows(failure: IOException, message: String) {
        try {
            EqFetch { FakeConnection(failure = failure) }.fetch(ALLOWED_URL)
            fail("expected an IOException")
        } catch (e: IOException) {
            assertEquals(message, e.message)
        }
    }
}
