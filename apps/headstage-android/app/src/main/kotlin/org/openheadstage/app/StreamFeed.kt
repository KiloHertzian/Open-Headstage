package org.openheadstage.app

import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Decoded format of a live PCM or WAV stream. */
data class StreamFormat(
    val rate: Int,
    val channels: Int,
    val encoding: Encoding,
) {
    enum class Encoding(val bytesPerSample: Int) {
        S16LE(2),
        S24LE(3),
        F32LE(4),
    }

    val frameBytes: Int get() = channels * encoding.bytesPerSample
}

/**
 * Parses an optional `Content-Type` header such as `audio/L16;rate=44100;channels=2`
 * or `audio/x-raw;rate=48000;channels=2;format=S16LE`. Defaults to 44.1 kHz stereo s16le.
 */
fun parseContentTypeFormat(contentType: String?): StreamFormat {
    var rate = 44_100
    var channels = 2
    var encoding = StreamFormat.Encoding.S16LE
    var bigEndianL16 = false
    if (!contentType.isNullOrBlank()) {
        val parts = contentType.split(';').map { it.trim() }
        val mime = parts.firstOrNull()?.lowercase().orEmpty()
        // RFC 2586 `audio/L16` is network byte order unless `endianness=little` is given;
        // `audio/x-pcm` / `audio/pcm` / `audio/x-raw` default to little-endian s16le.
        if (mime == "audio/l16") bigEndianL16 = true
        for (part in parts.drop(1)) {
            val eq = part.indexOf('=')
            if (eq <= 0) continue
            val key = part.substring(0, eq).trim().lowercase()
            val value = part.substring(eq + 1).trim().trim('"')
            when (key) {
                "rate", "samplerate" -> value.toIntOrNull()?.takeIf { it in 4_000..768_000 }?.let { rate = it }
                "channels" -> value.toIntOrNull()?.takeIf { it in 1..8 }?.let { channels = it }
                "format" -> when (value.uppercase()) {
                    "F32LE", "FLOAT32LE" -> encoding = StreamFormat.Encoding.F32LE
                    "S24LE" -> encoding = StreamFormat.Encoding.S24LE
                    "S16LE" -> {
                        encoding = StreamFormat.Encoding.S16LE
                        bigEndianL16 = false
                    }
                }
                "endianness" -> if (value.equals("little", ignoreCase = true) || value == "1234") bigEndianL16 = false
            }
        }
    }
    if (bigEndianL16) {
        // Handled by caller only if needed; our streams explicitly declare wav or little-endian pcm.
    }
    return StreamFormat(rate, channels, encoding)
}

/**
 * Inspects the start of [input]: if it begins with a `RIFF....WAVE` header, consumes
 * chunks up to `data` and returns the WAV [StreamFormat] with no prefix bytes left;
 * otherwise returns [fallback] together with the bytes already peeked so no audio frame is lost.
 */
fun detectStreamFormat(input: InputStream, fallback: StreamFormat): Pair<StreamFormat, ByteArray> {
    val head = readAtMost(input, 12)
    if (head.size < 12 ||
        head[0] != 'R'.code.toByte() || head[1] != 'I'.code.toByte() ||
        head[2] != 'F'.code.toByte() || head[3] != 'F'.code.toByte() ||
        head[8] != 'W'.code.toByte() || head[9] != 'A'.code.toByte() ||
        head[10] != 'V'.code.toByte() || head[11] != 'E'.code.toByte()
    ) {
        return fallback to head
    }
    var fmt: StreamFormat? = null
    while (true) {
        val chunkHeader = readExact(input, 8)
        val id = String(chunkHeader, 0, 4, Charsets.US_ASCII)
        val size = ByteBuffer.wrap(chunkHeader, 4, 4).order(ByteOrder.LITTLE_ENDIAN).int.toLong() and 0xFFFF_FFFFL
        if (id == "fmt ") {
            if (size < 16 || size > 4096) throw IOException("invalid WAV fmt chunk ($size bytes)")
            val body = readExact(input, size.toInt())
            if (size % 2L == 1L) skipExact(input, 1)
            val buf = ByteBuffer.wrap(body).order(ByteOrder.LITTLE_ENDIAN)
            var tag = buf.short.toInt() and 0xFFFF
            val channels = buf.short.toInt() and 0xFFFF
            val rate = buf.int
            buf.int // byte rate
            buf.short // block align
            val bits = buf.short.toInt() and 0xFFFF
            if (tag == 0xFFFE && body.size >= 40) {
                tag = ByteBuffer.wrap(body, 24, 2).order(ByteOrder.LITTLE_ENDIAN).short.toInt() and 0xFFFF
            }
            if (channels !in 1..8 || rate !in 4_000..768_000) {
                throw IOException("unsupported WAV geometry: $channels ch at $rate Hz")
            }
            val encoding = when {
                tag == 1 && bits == 16 -> StreamFormat.Encoding.S16LE
                tag == 1 && bits == 24 -> StreamFormat.Encoding.S24LE
                tag == 3 && bits == 32 -> StreamFormat.Encoding.F32LE
                else -> throw IOException("unsupported WAV encoding (tag $tag, $bits-bit)")
            }
            fmt = StreamFormat(rate, channels, encoding)
        } else if (id == "data") {
            return (fmt ?: throw IOException("WAV stream has data before fmt")) to ByteArray(0)
        } else {
            val skip = size + (size % 2L)
            if (skip > 16L shl 20) throw IOException("WAV metadata chunk too large")
            skipExact(input, skip)
        }
    }
}

/** Converts complete frames in [bytes] (`0 until frameCount * format.frameBytes`) into [out]. */
fun decodePcmFrames(bytes: ByteArray, frameCount: Int, format: StreamFormat, out: FloatArray): Int {
    val samples = frameCount * format.channels
    var at = 0
    when (format.encoding) {
        StreamFormat.Encoding.S16LE -> {
            for (i in 0 until samples) {
                val lo = bytes[at].toInt() and 0xFF
                val hi = bytes[at + 1].toInt() // sign-extended
                val s = (hi shl 8) or lo
                out[i] = (s / 32768.0f).coerceIn(-1.0f, 1.0f)
                at += 2
            }
        }
        StreamFormat.Encoding.S24LE -> {
            for (i in 0 until samples) {
                val b0 = bytes[at].toInt() and 0xFF
                val b1 = bytes[at + 1].toInt() and 0xFF
                val b2 = bytes[at + 2].toInt() // sign-extended
                val s = (b2 shl 16) or (b1 shl 8) or b0
                out[i] = (s / 8_388_608.0f).coerceIn(-1.0f, 1.0f)
                at += 3
            }
        }
        StreamFormat.Encoding.F32LE -> {
            val buf = ByteBuffer.wrap(bytes, 0, samples * 4).order(ByteOrder.LITTLE_ENDIAN)
            for (i in 0 until samples) {
                val v = buf.float
                out[i] = if (v.isFinite()) v.coerceIn(-1.0f, 1.0f) else 0.0f
            }
        }
    }
    return samples
}

private fun readAtMost(input: InputStream, max: Int): ByteArray {
    val buf = ByteArray(max)
    var total = 0
    while (total < max) {
        val n = input.read(buf, total, max - total)
        if (n < 0) break
        total += n
    }
    return if (total == max) buf else buf.copyOf(total)
}

private fun readExact(input: InputStream, count: Int): ByteArray {
    val got = readAtMost(input, count)
    if (got.size < count) throw EOFException("stream ended inside header")
    return got
}

private fun skipExact(input: InputStream, bytes: Long) {
    var left = bytes
    val scratch = ByteArray(1024)
    while (left > 0) {
        val step = minOf(left, scratch.size.toLong()).toInt()
        val n = input.read(scratch, 0, step)
        if (n < 0) throw EOFException("stream ended inside chunk")
        left -= n
    }
}

internal fun parseCandidateUrls(rawUrl: String): List<String> =
    rawUrl.split(',').map { it.trim() }.filter { it.isNotEmpty() }

internal fun routeBadgeForHost(rawHost: String?): String {
    val host = rawHost?.trim()?.trim('[', ']')?.lowercase().orEmpty()
    if (host == "localhost" || host == "127.0.0.1" || host == "::1") return "Local"
    if (host.endsWith(".vpn") || host.endsWith(".internal") || host.startsWith("fd")) return "Private VPN"
    if (host.endsWith(".local") || host.endsWith(".lan") || host.endsWith(".home.arpa")) return "Direct LAN"
    val parts = host.split('.')
    if (parts.size == 4 && parts.all { it.toIntOrNull() in 0..255 }) {
        val a = parts[0].toInt()
        val b = parts[1].toInt()
        if (a == 100 && b in 64..127) return "Private VPN"
        if (a == 192 && b == 168 || a == 10 || (a == 172 && b in 16..31)) return "Direct LAN"
    }
    return ""
}

/**
 * Pulls a live HTTP/HTTPS PCM or WAV audio stream into Open Headstage's room,
 * ear-exchange and headphone-EQ engine. Supports comma-separated dual-path failover
 * (e.g. direct 5 GHz home LAN first with instant private VPN fallback) and never takes
 * Android audio focus, so a remote controller app on the same phone keeps playing.
 */
class StreamFeed(
    val url: String,
    val bufferMs: Int = 180,
    private val onStatus: () -> Unit = {},
    private val openConnection: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection },
    private val queuedFrames: () -> Int = { runCatching { Native.queuedFrames() }.getOrDefault(Int.MAX_VALUE) },
) : Feed {
    override val title = "Live stream"
    override val takesFocus = false
    override val stopOnPause = true

    @Volatile
    var statusLine: String = "Connecting…"
        private set

    @Volatile
    var receivingAudio: Boolean = false
        private set

    @Volatile
    var silentForOver2s: Boolean = false
        private set

    @Volatile
    var speakersMutedOnServer: Boolean = false
        private set

    @Volatile
    private var activeConnection: HttpURLConnection? = null

    override val note: String
        get() = "Stream: ${parseCandidateUrls(url).firstOrNull() ?: url} ($statusLine)"

    private fun updateStatus(next: String) {
        if (statusLine != next) {
            statusLine = next
            onStatus()
        }
    }

    override fun run(sink: PcmSink, stop: Stop) {
        val candidates = parseCandidateUrls(url)
        if (candidates.isEmpty()) {
            throw IOException("Stream address must start with http:// or https://")
        }
        val parsedUrls = candidates.map { candidate ->
            if (!(candidate.startsWith("http://") || candidate.startsWith("https://"))) {
                throw IOException("Stream address must start with http:// or https://")
            }
            val parsed = URL(candidate)
            if (parsed.protocol.equals("http", ignoreCase = true) && !isPrivateOrVpnHost(parsed.host)) {
                throw IOException("Plain HTTP stream requires localhost, private LAN, or private VPN (CGNAT /10); use https:// otherwise")
            }
            parsed
        }
        val delays = longArrayOf(300L, 800L, 1_500L)
        var attempt = 0
        while (!stop.asked) {
            var lastError: IOException? = null
            var connectedOnceInPass = false
            for ((idx, targetUrl) in parsedUrls.withIndex()) {
                if (stop.asked) return
                var conn: HttpURLConnection? = null
                try {
                    val routeBadge = routeBadgeForHost(targetUrl.host)
                    val routeHint = if (parsedUrls.size > 1 && routeBadge.isNotEmpty()) " ($routeBadge)" else ""
                    updateStatus((if (attempt == 0 && idx == 0) "Connecting" else "Reconnecting") + "$routeHint…")
                    conn = openConnection(targetUrl).also { activeConnection = it }
                    conn.instanceFollowRedirects = false
                    conn.useCaches = false
                    // Fast 900 ms probe on primary LAN candidate when a VPN fallback follows; 4.5 s on final candidate.
                    conn.connectTimeout = if (idx < parsedUrls.lastIndex) 900 else 4_500
                    conn.readTimeout = 8_000
                    conn.setRequestProperty("User-Agent", "open-headstage")
                    conn.setRequestProperty("Accept-Encoding", "identity")

                    val code = conn.responseCode
                    if (code != 200) {
                        throw IOException("Stream answered HTTP $code")
                    }

                    val streamLabel = conn.getHeaderField("X-Stream-Title")
                        ?.trim()
                        ?.takeIf { it.isNotEmpty() }
                        ?: conn.getHeaderField("icy-name")?.trim()?.takeIf { it.isNotEmpty() }
                    val isolationHeader = conn.getHeaderField("X-Headstage-Speaker-Isolation")
                        ?.trim()
                        ?.lowercase(java.util.Locale.US)
                        .orEmpty()
                    speakersMutedOnServer = isolationHeader == "silent-virtual-sink" ||
                        streamLabel?.contains("speakers muted", ignoreCase = true) == true
                    val fallback = parseContentTypeFormat(conn.contentType)
                    conn.inputStream.use { raw ->
                        val (format, prefix) = detectStreamFormat(raw, fallback)
                        val khz = if (format.rate % 1000 == 0) "${format.rate / 1000} kHz" else "%.1f kHz".format(java.util.Locale.US, format.rate / 1000.0)
                        val chWords = when (format.channels) {
                            1 -> "mono"
                            2 -> "stereo"
                            6 -> "5.1 discrete"
                            8 -> "7.1 discrete"
                            else -> "${format.channels}ch"
                        }
                        val routeTag = if (routeBadge.isNotEmpty()) " · $routeBadge" else ""
                        val muteBadge = if (speakersMutedOnServer && streamLabel?.contains("speakers muted", ignoreCase = true) != true) {
                            " · PC speakers muted"
                        } else {
                            ""
                        }
                        val statusReady = if (streamLabel != null) {
                            "$streamLabel$routeTag$muteBadge · $khz $chWords"
                        } else {
                            "Live$routeTag$muteBadge · $khz $chWords"
                        }
                        updateStatus(statusReady)
                        attempt = 0
                        connectedOnceInPass = true
                        streamLoop(raw, prefix, format, statusReady, sink, stop)
                    }
                    if (!stop.asked) {
                        updateStatus("Waiting for stream…")
                    }
                    break
                } catch (e: InterruptedException) {
                    throw e
                } catch (e: IOException) {
                    if (stop.asked) return
                    lastError = e
                    // Try the next dual-path candidate (e.g. private VPN after LAN timeout) immediately!
                    continue
                } finally {
                    activeConnection = null
                    conn?.disconnect()
                }
            }
            if (!connectedOnceInPass && lastError != null) {
                val msg = lastError.message.orEmpty()
                // Only throw immediately if ALL candidates failed with HTTP 4xx
                if (parsedUrls.size == 1 && msg.startsWith("Stream answered HTTP 4")) {
                    throw lastError
                }
                updateStatus("Waiting for stream (${lastError.message ?: "offline"})")
            }
            if (!stop.asked) {
                val waitMs = delays[minOf(attempt, delays.lastIndex)]
                attempt++
                stop.waited(waitMs)
            }
        }
    }

    private fun streamLoop(
        input: InputStream,
        prefix: ByteArray,
        format: StreamFormat,
        readyLabel: String,
        sink: PcmSink,
        stop: Stop,
    ) {
        val frameBytes = format.frameBytes
        // ~20 ms blocks keep steady-state JNI calls smooth once the anti-jitter pre-buffer is primed.
        val targetFrames = (format.rate / 50).coerceIn(256, 2048)
        val clampedBufferMs = bufferMs.coerceIn(0, 800)
        val prebufferFrames = (format.rate * clampedBufferMs) / 1000
        val prebufferBytes = prebufferFrames * frameBytes
        val targetBytes = targetFrames * frameBytes
        val buffer = ByteArray(maxOf(prebufferBytes + targetBytes, 65_536, targetBytes * 2, prefix.size + frameBytes))
        var carry = 0
        if (prefix.isNotEmpty()) {
            System.arraycopy(prefix, 0, buffer, 0, prefix.size)
            carry = prefix.size
        }
        var floats = FloatArray(maxOf(targetFrames, prebufferFrames.coerceAtLeast(1)) * format.channels)
        var primed = prebufferFrames <= 0
        val stallReloadNs = (clampedBufferMs + 80).toLong() * 1_000_000L
        val connectedAtNs = System.nanoTime()
        var lastAudioAtNs = 0L

        fun flushAvailable() {
            val frames = carry / frameBytes
            if (frames <= 0) return
            val neededFloats = frames * format.channels
            if (floats.size < neededFloats) floats = FloatArray(neededFloats)
            val sampleCount = decodePcmFrames(buffer, frames, format, floats)
            var hasSignal = false
            for (i in 0 until sampleCount) {
                if (kotlin.math.abs(floats[i]) > 1.5e-4f) {
                    hasSignal = true
                    break
                }
            }
            val nowNs = System.nanoTime()
            if (hasSignal) {
                lastAudioAtNs = nowNs
                if (!receivingAudio || silentForOver2s) {
                    receivingAudio = true
                    silentForOver2s = false
                    updateStatus(readyLabel)
                }
            } else {
                val silentSpanNs = if (lastAudioAtNs > 0L) nowNs - lastAudioAtNs else nowNs - connectedAtNs
                if (silentSpanNs > 2_000_000_000L && !silentForOver2s) {
                    receivingAudio = false
                    silentForOver2s = true
                    updateStatus("Connected · waiting for audio on server")
                }
            }
            sink.write(floats, sampleCount, format.channels, format.rate)

            val consumed = frames * frameBytes
            val rem = carry - consumed
            if (rem > 0) {
                System.arraycopy(buffer, consumed, buffer, 0, rem)
            }
            carry = rem
        }

        while (!stop.asked) {
            if (!primed) {
                while (!stop.asked && carry < prebufferBytes) {
                    val n = input.read(buffer, carry, buffer.size - carry)
                    if (n < 0) {
                        flushAvailable()
                        return
                    }
                    carry += n
                }
                if (stop.asked) return
                primed = true
                updateStatus(readyLabel)
                flushAvailable()
                continue
            }

            if (carry < targetBytes) {
                val t0 = System.nanoTime()
                val n = input.read(buffer, carry, buffer.size - carry)
                val elapsedNs = System.nanoTime() - t0
                if (n < 0) {
                    flushAvailable()
                    return
                }
                carry += n
                // Only re-prime if a network stall genuinely drained the native 1-second Rust DSP queue (< 15 ms left)!
                // Never withhold newly arrived Wi-Fi burst packets while the Rust ring buffer still has audio playing.
                if (prebufferFrames > 0 && elapsedNs > stallReloadNs && queuedFrames() < (format.rate * 15) / 1000) {
                    primed = false
                    updateStatus("Buffering…")
                    continue
                }
                while (carry < targetBytes && input.available() > 0) {
                    val room = minOf(input.available(), buffer.size - carry)
                    val more = input.read(buffer, carry, room)
                    if (more <= 0) break
                    carry += more
                }
                if (carry < frameBytes) continue
            }

            flushAvailable()
        }
    }

    override fun close() {
        activeConnection?.disconnect()
        activeConnection = null
    }
}

internal fun isPrivateOrVpnHost(rawHost: String?): Boolean {
    val host = rawHost?.trim()?.trim('[', ']')?.lowercase().orEmpty()
    if (
        host == "localhost" ||
        host == "::1" ||
        host.endsWith(".local") ||
        host.endsWith(".lan") ||
        host.endsWith(".home.arpa") ||
        host.endsWith(".vpn") ||
        host.endsWith(".internal")
    ) {
        return true
    }
    val parts = host.split('.')
    if (parts.size == 4 && parts.all { it.toIntOrNull() in 0..255 }) {
        val a = parts[0].toInt()
        val b = parts[1].toInt()
        return a == 127 || a == 10 || (a == 192 && b == 168) || (a == 172 && b in 16..31) || (a == 100 && b in 64..127)
    }
    return host.startsWith("fd") || host.startsWith("fc") || host.startsWith("fe80:")
}
