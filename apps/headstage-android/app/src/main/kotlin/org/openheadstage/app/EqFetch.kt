package org.openheadstage.app

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import java.net.UnknownHostException
import javax.net.ssl.SSLException

class EqFetch(
    private val connect: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection }
) : EqSource {

    override fun fetch(url: String): ByteArray {
        if (!url.startsWith("https://raw.githubusercontent.com/")) {
            throw IOException("the address is not allowed")
        }
        val connection = connect(URL(url))
        try {
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 10_000
            connection.readTimeout = 15_000
            connection.setRequestProperty("User-Agent", "open-headstage")
            connection.setRequestProperty("Accept-Encoding", "identity")

            val code = connection.responseCode
            if (code != 200) {
                throw IOException("the server answered with code $code")
            }

            val limit = 4 shl 20
            val expected = connection.contentLengthLong
            if (expected > limit) {
                throw IOException("the file is too large")
            }

            val bytes = readAll(connection.inputStream, limit)
            if (expected >= 0 && bytes.size.toLong() != expected) {
                throw IOException("the connection ended early")
            }
            return bytes
        } catch (e: UnknownHostException) {
            throw IOException("there is no internet connection", e)
        } catch (e: SocketTimeoutException) {
            throw IOException("the network did not answer in time", e)
        } catch (e: SSLException) {
            throw IOException("the connection is not safe", e)
        } catch (e: IOException) {
            if (isPlainWord(e)) throw e
            throw IOException("the network connection failed", e)
        } finally {
            connection.disconnect()
        }
    }

    private fun readAll(stream: InputStream, limit: Int): ByteArray =
        stream.use {
            val out = ByteArrayOutputStream()
            val chunk = ByteArray(8192)
            val startedAt = System.nanoTime()
            while (true) {
                val count = stream.read(chunk)
                if (count < 0) break
                if (out.size() + count > limit) throw IOException("the file is too large")
                out.write(chunk, 0, count)
                if (System.nanoTime() - startedAt > 60_000_000_000L) {
                    throw IOException("the network is too slow")
                }
            }
            out.toByteArray()
        }

    // Our own messages must not be rewrapped as "the network connection failed".
    private fun isPlainWord(e: IOException): Boolean {
        val message = e.message ?: return false
        return message == "the address is not allowed" ||
            message == "the file is too large" ||
            message == "the connection ended early" ||
            message == "the network is too slow" ||
            message.startsWith("the server answered with code")
    }
}
