package org.openheadstage.app

import android.content.Context
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.os.SystemClock
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Plays the chosen files in order, over and over. */
class FileFeed(
    private val context: Context,
    private val files: List<Uri>,
    private val names: List<String>,
    private val trouble: (String) -> Unit,
) : Feed {
    override val title = names.first() + if (names.size > 1) " and ${names.size - 1} more" else ""

    private var floats = FloatArray(0)

    override fun run(sink: PcmSink, stop: Stop) {
        while (true) {
            var played = 0
            for ((i, file) in files.withIndex()) {
                try {
                    decode(file, sink)
                    played++
                } catch (e: InterruptedException) {
                    throw e
                } catch (e: Exception) {
                    // Decoders report a bad file through many exception types.
                    trouble("Cannot play ${names[i]}: ${e.message ?: e.javaClass.simpleName}")
                }
            }
            if (played == 0) throw IOException("Nothing here could be played (${names.first()})")
        }
    }

    private fun decode(file: Uri, sink: PcmSink) {
        val extractor = MediaExtractor()
        var codec: MediaCodec? = null
        try {
            extractor.setDataSource(context, file, null)
            val track = (0 until extractor.trackCount).firstOrNull {
                extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true
            } ?: throw IOException("no sound in this file")
            extractor.selectTrack(track)
            val format = extractor.getTrackFormat(track)
            val mime = format.getString(MediaFormat.KEY_MIME)!!
            if (mime == "audio/raw") {
                val buffer = ByteBuffer.allocateDirect(1 shl 18)
                var total = 0L
                while (true) {
                    val size = extractor.readSampleData(buffer, 0)
                    if (size < 0) break
                    buffer.position(0).limit(size)
                    total += send(buffer, format, sink)
                    buffer.clear()
                    extractor.advance()
                }
                if (total == 0L) throw IOException("no sound in this file")
                return
            }
            codec = MediaCodec.createDecoderByType(mime)
            codec.configure(format, null, null, 0)
            codec.start()
            pump(extractor, codec, sink)
        } finally {
            codec?.release()
            extractor.release()
        }
    }

    private fun pump(extractor: MediaExtractor, codec: MediaCodec, sink: PcmSink) {
        val info = MediaCodec.BufferInfo()
        var fed = false
        var total = 0L
        var progress = SystemClock.elapsedRealtime()
        while (true) {
            if (Thread.currentThread().isInterrupted) throw InterruptedException()
            if (!fed) {
                val i = codec.dequeueInputBuffer(5_000)
                if (i >= 0) {
                    val size = extractor.readSampleData(codec.getInputBuffer(i)!!, 0)
                    if (size < 0) {
                        codec.queueInputBuffer(i, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                        fed = true
                    } else {
                        codec.queueInputBuffer(i, 0, size, extractor.sampleTime, 0)
                        extractor.advance()
                    }
                }
            }
            val o = codec.dequeueOutputBuffer(info, 5_000)
            if (o >= 0) {
                val buffer = codec.getOutputBuffer(o)!!
                buffer.position(info.offset).limit(info.offset + info.size)
                if (info.size > 0) total += send(buffer, codec.getOutputFormat(o), sink)
                codec.releaseOutputBuffer(o, false)
                progress = SystemClock.elapsedRealtime()
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
            } else if (SystemClock.elapsedRealtime() - progress > 5_000) {
                throw IOException("the decoder stopped answering")
            }
        }
        if (total == 0L) throw IOException("no sound in this file")
    }

    /** Converts one buffer to float and writes it; returns the sample count. */
    private fun send(buffer: ByteBuffer, format: MediaFormat, sink: PcmSink): Int {
        val channels = format.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
        val rate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE)
        val encoding = format.getInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
        val width = when (encoding) {
            AudioFormat.ENCODING_PCM_8BIT -> 1
            AudioFormat.ENCODING_PCM_16BIT -> 2
            PCM_24 -> 3
            PCM_32, AudioFormat.ENCODING_PCM_FLOAT -> 4
            else -> throw IOException("unsupported sample format $encoding")
        }
        val data = buffer.slice().order(ByteOrder.LITTLE_ENDIAN)
        val count = data.remaining() / width / channels * channels
        if (floats.size < count) floats = FloatArray(count)
        for (i in 0 until count) {
            val at = i * width
            floats[i] = when (encoding) {
                AudioFormat.ENCODING_PCM_8BIT -> ((data.get(at).toInt() and 0xFF) - 128) / 128f
                AudioFormat.ENCODING_PCM_16BIT -> data.getShort(at) / 32768f
                PCM_24 -> (
                    (data.get(at).toInt() and 0xFF shl 8) or
                        (data.get(at + 1).toInt() and 0xFF shl 16) or
                        (data.get(at + 2).toInt() shl 24)
                    ) / 2147483648f
                PCM_32 -> data.getInt(at) / 2147483648f
                else -> data.getFloat(at)
            }
        }
        sink.write(floats, count, channels, rate)
        return count
    }

    private companion object {
        // AudioFormat names these only from Android 12.
        const val PCM_24 = 21
        const val PCM_32 = 22
    }
}
