package org.openheadstage.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs

class StreamFeedTest {

    private fun wavHeader(rate: Int = 44_100, channels: Int = 2, bits: Int = 16, tag: Int = 1, extraMeta: Boolean = false): ByteArray {
        val out = ByteArrayOutputStream()
        fun ascii(s: String) = out.write(s.toByteArray(Charsets.US_ASCII))
        fun i32(v: Int) = out.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(v).array())
        fun i16(v: Int) = out.write(ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(v.toShort()).array())

        ascii("RIFF")
        i32(0x7FFF_FFFF)
        ascii("WAVE")
        if (extraMeta) {
            ascii("JUNK")
            i32(5) // odd length tests 1-byte RIFF pad skipping
            out.write(byteArrayOf(1, 2, 3, 4, 5, 0))
        }
        ascii("fmt ")
        i32(16)
        i16(tag)
        i16(channels)
        i32(rate)
        i32(rate * channels * (bits / 8))
        i16(channels * (bits / 8))
        i16(bits)
        ascii("data")
        i32(0x7FFF_FFFF)
        return out.toByteArray()
    }

    @Test
    fun parsesContentTypeRateAndChannels() {
        assertEquals(
            StreamFormat(44_100, 2, StreamFormat.Encoding.S16LE),
            parseContentTypeFormat(null),
        )
        assertEquals(
            StreamFormat(48_000, 2, StreamFormat.Encoding.F32LE),
            parseContentTypeFormat("audio/x-raw; rate=48000; channels=2; format=F32LE"),
        )
        assertEquals(
            StreamFormat(44_100, 1, StreamFormat.Encoding.S16LE),
            parseContentTypeFormat("audio/x-pcm;rate=44100;channels=1"),
        )
    }

    @Test
    fun detectsWavWithMetadataChunksAndPreservesRawPcmPrefix() {
        val pcmSamples = shortArrayOf(16384, -16384, 8192, -8192)
        val pcmBytes = ByteBuffer.allocate(pcmSamples.size * 2)
            .order(ByteOrder.LITTLE_ENDIAN)
            .apply { pcmSamples.forEach(::putShort) }
            .array()

        val wavBytes = wavHeader(rate = 44_100, channels = 2, bits = 16, extraMeta = true) + pcmBytes
        val (wavFmt, wavPrefix) = detectStreamFormat(
            ByteArrayInputStream(wavBytes),
            StreamFormat(48_000, 1, StreamFormat.Encoding.F32LE),
        )
        assertEquals(StreamFormat(44_100, 2, StreamFormat.Encoding.S16LE), wavFmt)
        assertEquals(0, wavPrefix.size)

        // Non-WAV raw PCM stream must return all peeked bytes untouched.
        val raw = ByteArray(20) { (it + 1).toByte() }
        val rawIn = ByteArrayInputStream(raw)
        val fallback = StreamFormat(44_100, 2, StreamFormat.Encoding.S16LE)
        val (gotFmt, prefix) = detectStreamFormat(rawIn, fallback)
        assertEquals(fallback, gotFmt)
        val rest = rawIn.readBytes()
        assertEquals(raw.toList(), (prefix + rest).toList())
    }

    @Test
    fun streamFeedReassemblesSplitTcpReadsWithoutChannelSwap() {
        // 6 stereo frames at 44.1 kHz s16le: L = +0.5, R = -0.25 on every frame.
        val frames = 6
        val pcm = ByteBuffer.allocate(frames * 4).order(ByteOrder.LITTLE_ENDIAN).apply {
            repeat(frames) {
                putShort(16384)
                putShort(-8192)
            }
        }.array()
        val payload = wavHeader(44_100, 2, 16) + pcm

        // Dribble 3 bytes per read so every 4-byte stereo frame straddles read boundaries.
        val dribblingStream = object : InputStream() {
            var pos = 0
            override fun read(): Int = if (pos < payload.size) payload[pos++].toInt() and 0xFF else -1
            override fun read(b: ByteArray, off: Int, len: Int): Int {
                if (pos >= payload.size) return -1
                val step = minOf(3, len, payload.size - pos)
                System.arraycopy(payload, pos, b, off, step)
                pos += step
                return step
            }
        }

        val collected = mutableListOf<Float>()
        val stop = Stop()
        val fakeConn = object : HttpURLConnection(URL("http://127.0.0.1:47902/stream")) {
            override fun disconnect() {}
            override fun usingProxy(): Boolean = false
            override fun connect() {}
            override fun getResponseCode(): Int = 200
            override fun getContentType(): String = "audio/wav"
            override fun getHeaderField(name: String?): String? = if (name == "X-Stream-Title") "Open Headstage" else null
            override fun getInputStream(): InputStream = dribblingStream
        }

        val feed = StreamFeed("http://127.0.0.1:47902/stream", openConnection = { fakeConn })
        feed.run(
            sink = { samples, count, channels, rate ->
                assertEquals(2, channels)
                assertEquals(44_100, rate)
                for (i in 0 until count) collected.add(samples[i])
                if (collected.size >= frames * 2) stop.ask()
            },
            stop = stop,
        )

        assertEquals(frames * 2, collected.size)
        for (f in 0 until frames) {
            assertTrue("left frame $f", abs(collected[f * 2] - 0.5f) < 1e-4f)
            assertTrue("right frame $f", abs(collected[f * 2 + 1] - (-0.25f)) < 1e-4f)
        }
        assertEquals(false, feed.takesFocus)
        assertEquals(true, feed.stopOnPause)
    }

    @Test
    fun streamFeedPrebuffersBeforeFirstWriteToCushionWifiJitter() {
        // 100 ms prebuffer at 8000 Hz stereo = 800 frames (1600 samples) before the first sink.write burst.
        val rate = 8_000
        val totalFrames = 2_000
        val pcm = ByteBuffer.allocate(totalFrames * 4).order(ByteOrder.LITTLE_ENDIAN).apply {
            repeat(totalFrames) {
                putShort(8192)
                putShort(-8192)
            }
        }.array()
        val payload = wavHeader(rate, 2, 16) + pcm

        // Deliver 80 stereo frames (320 bytes = 10 ms) per network read.
        val chunkedStream = object : InputStream() {
            var pos = 0
            override fun read(): Int = if (pos < payload.size) payload[pos++].toInt() and 0xFF else -1
            override fun read(b: ByteArray, off: Int, len: Int): Int {
                if (pos >= payload.size) return -1
                val step = minOf(320, len, payload.size - pos)
                System.arraycopy(payload, pos, b, off, step)
                pos += step
                return step
            }
        }

        val writeCounts = mutableListOf<Int>()
        val stop = Stop()
        val fakeConn = object : HttpURLConnection(URL("http://127.0.0.1:47902/stream")) {
            override fun disconnect() {}
            override fun usingProxy(): Boolean = false
            override fun connect() {}
            override fun getResponseCode(): Int = 200
            override fun getContentType(): String = "audio/wav"
            override fun getInputStream(): InputStream = chunkedStream
        }

        val feed = StreamFeed("http://127.0.0.1:47902/stream", bufferMs = 100, openConnection = { fakeConn })
        var totalSamples = 0
        feed.run(
            sink = { _, count, _, _ ->
                writeCounts.add(count)
                totalSamples += count
                if (totalSamples >= totalFrames * 2) stop.ask()
            },
            stop = stop,
        )

        assertTrue("first write should hold >= 800 prebuffered stereo frames (1600 samples), got ${writeCounts.firstOrNull()}", (writeCounts.firstOrNull() ?: 0) >= 1_600)
        assertEquals(totalFrames * 2, totalSamples)
    }

    @Test
    fun dualPathFailoverConnectsToSecondCandidateWhenPrimaryLanIsUnreachable() {
        val frames = 12
        val pcm = ByteBuffer.allocate(frames * 4).order(ByteOrder.LITTLE_ENDIAN).apply {
            repeat(frames) {
                putShort(12000)
                putShort(-12000)
            }
        }.array()
        val payload = wavHeader(44_100, 2, 16) + pcm
        val tried = mutableListOf<String>()
        val stop = Stop()

        val feed = StreamFeed(
            url = "http://10.0.0.10:47902/stream, http://relay.example.vpn:47902/stream",
            bufferMs = 0,
            openConnection = { target ->
                tried.add(target.host)
                if (target.host.startsWith("10.")) {
                    throw java.net.SocketTimeoutException("LAN unreachable while on cellular")
                }
                object : HttpURLConnection(target) {
                    override fun disconnect() {}
                    override fun usingProxy(): Boolean = false
                    override fun connect() {}
                    override fun getResponseCode(): Int = 200
                    override fun getContentType(): String = "audio/wav"
                    override fun getInputStream(): InputStream = ByteArrayInputStream(payload)
                }
            },
        )

        var receivedSamples = 0
        feed.run(
            sink = { _, count, _, _ ->
                receivedSamples += count
                if (receivedSamples >= frames * 2) stop.ask()
            },
            stop = stop,
        )

        assertEquals(listOf("10.0.0.10", "relay.example.vpn"), tried)
        assertEquals(frames * 2, receivedSamples)
        assertTrue("status should reflect Private VPN route: ${feed.statusLine}", feed.statusLine.contains("Private VPN"))
    }

    @Test
    fun slowNetworkReadDoesNotStallPlaybackWhenNativeRustQueueStillHasAudio() {
        val rate = 8_000
        val totalFrames = 1_600
        val pcm = ByteBuffer.allocate(totalFrames * 4).order(ByteOrder.LITTLE_ENDIAN).apply {
            repeat(totalFrames) {
                putShort(4096)
                putShort(-4096)
            }
        }.array()
        val payload = wavHeader(rate, 2, 16) + pcm

        // After priming 800 frames (100 ms), stall one read for 160 ms (> 100 + 80 = 180? make stall 200 ms!)
        // while native queue still reports 2,000 buffered frames (250 ms). Must NOT enter "Buffering…" or withhold frames.
        var readCall = 0
        val burstyStream = object : InputStream() {
            var pos = 0
            override fun read(): Int = if (pos < payload.size) payload[pos++].toInt() and 0xFF else -1
            override fun read(b: ByteArray, off: Int, len: Int): Int {
                if (pos >= payload.size) return -1
                readCall++
                if (readCall == 3) Thread.sleep(200)
                val step = minOf(3_244, len, payload.size - pos)
                System.arraycopy(payload, pos, b, off, step)
                pos += step
                return step
            }
        }

        val statuses = mutableListOf<String>()
        val stop = Stop()
        lateinit var feed: StreamFeed
        feed = StreamFeed(
            url = "http://127.0.0.1:47902/stream",
            bufferMs = 100,
            onStatus = { statuses.add(feed.statusLine) },
            openConnection = { target ->
                object : HttpURLConnection(target) {
                    override fun disconnect() {}
                    override fun usingProxy(): Boolean = false
                    override fun connect() {}
                    override fun getResponseCode(): Int = 200
                    override fun getContentType(): String = "audio/wav"
                    override fun getInputStream(): InputStream = burstyStream
                }
            },
            queuedFrames = { 2_000 }, // 250 ms still buffered in Rust DSP queue
        )

        var got = 0
        feed.run(
            sink = { _, count, _, _ ->
                got += count
                if (got >= totalFrames * 2) stop.ask()
            },
            stop = stop,
        )

        assertEquals(totalFrames * 2, got)
        assertTrue("should never falsely enter Buffering… while Rust queue has audio: $statuses", statuses.none { it == "Buffering…" })
    }
}
