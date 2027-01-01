package org.openheadstage.app

import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.net.Uri
import android.os.Handler
import android.os.Looper
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Executors
import kotlin.math.roundToInt

/**
 * 360-degree Phone IMU Head-Tracker (disabled by default on every app start).
 *
 * Uses Android's drift-free 6-axis gyroscope + accelerometer fusion (`TYPE_GAME_ROTATION_VECTOR`,
 * falling back to `TYPE_ROTATION_VECTOR`), extracting horizontal room yaw around the vertical
 * gravity vector so turning left/right works regardless of how the phone is held.
 *
 * When enabled by the user:
 *  1. Drives on-phone 360° HRTF/BRIR interpolation (`Native.setHeadTurn`), and
 *  2. Optionally streams 60 Hz OpenTrack 6-DOF UDP packets (`port 4242`) over private LAN or VPN to
 *     Open Headstage Desktop (`headstage-live`) for stereo and 7.1 surround movies/albums.
 */
object HeadTracker : SensorEventListener {
    const val OPENTRACK_PORT = 4242
    private const val PREF_SEND_UDP = "head_send_udp"
    private const val PREF_UDP_TARGET = "head_udp_target"
    private const val PREF_INVERT = "head_invert_yaw"

    private var sensorManager: SensorManager? = null
    private var rotationSensor: Sensor? = null
    private var prefsContext: Context? = null
    private val main = Handler(Looper.getMainLooper())
    private val udpExecutor = Executors.newSingleThreadExecutor()
    private var socket: DatagramSocket? = null

    @Volatile var enabled: Boolean = false
        private set
    @Volatile var sendUdp: Boolean = true
        private set
    @Volatile var invertYaw: Boolean = false
        private set
    @Volatile var udpTarget: String = ""
        private set

    @Volatile var turnLeftDeg: Float = 0f
        private set
    @Volatile var pitchDeg: Float = 0f
        private set
    @Volatile var rollDeg: Float = 0f
        private set
    @Volatile var packetsSent: Long = 0L
        private set
    @Volatile var lastUdpError: String? = null
        private set

    private var rawLeftDeg: Float = 0f
    private var zeroLeftDeg: Float = 0f
    private var hasZero: Boolean = false
    private var lastUiPostMs: Long = 0L

    private val rotMatrix = FloatArray(9)
    private val worldRemapped = FloatArray(9)
    private val eulerRad = FloatArray(3)

    var onUpdate: (() -> Unit)? = null

    val sensorAvailable: Boolean
        get() = rotationSensor != null

    fun init(context: Context) {
        val app = context.applicationContext
        prefsContext = app
        val sm = app.getSystemService(SensorManager::class.java)
        sensorManager = sm
        rotationSensor = sm?.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR)
            ?: sm?.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)

        val p = app.getSharedPreferences("settings", Context.MODE_PRIVATE)
        sendUdp = p.getBoolean(PREF_SEND_UDP, true)
        invertYaw = p.getBoolean(PREF_INVERT, false)
        val savedTarget = p.getString(PREF_UDP_TARGET, null)?.trim().orEmpty()
        udpTarget = savedTarget.ifEmpty { defaultTargetFromStream() }

        // Always start disabled by default per founder preference.
        setEnabled(false)
    }

    fun defaultTargetFromStream(): String {
        val candidates = parseCandidateUrls(Player.streamUrl) + parseCandidateUrls(Player.DEFAULT_STREAM_URL)
        val host = candidates.firstNotNullOfOrNull { raw ->
            runCatching { Uri.parse(raw).host }.getOrNull()
                ?.takeIf { it.isNotBlank() && it != "127.0.0.1" && it != "localhost" }
        } ?: "127.0.0.1"
        return "$host:$OPENTRACK_PORT"
    }

    fun setEnabled(on: Boolean) {
        if (on && rotationSensor == null) {
            enabled = false
            Native.setHeadTracking(false)
            onUpdate?.invoke()
            return
        }
        if (enabled == on) {
            if (!on) Native.setHeadTracking(false)
            return
        }
        enabled = on
        if (on) {
            hasZero = false
            turnLeftDeg = 0f
            lastUdpError = null
            Native.setHeadTracking(true)
            Native.setHeadTurn(0f)
            sensorManager?.registerListener(this, rotationSensor, SensorManager.SENSOR_DELAY_GAME)
        } else {
            sensorManager?.unregisterListener(this)
            turnLeftDeg = 0f
            Native.setHeadTracking(false)
            Native.setHeadTurn(0f)
            udpExecutor.execute {
                runCatching { socket?.close() }
                socket = null
            }
        }
        onUpdate?.invoke()
    }

    fun recenter() {
        zeroLeftDeg = rawLeftDeg
        hasZero = true
        turnLeftDeg = 0f
        Native.setHeadTurn(0f)
        if (enabled && sendUdp) {
            dispatchUdp(0f, 0f, 0f)
        }
        onUpdate?.invoke()
    }

    fun updateInvertYaw(invert: Boolean) {
        invertYaw = invert
        prefsContext?.getSharedPreferences("settings", Context.MODE_PRIVATE)
            ?.edit()?.putBoolean(PREF_INVERT, invert)?.apply()
        onUpdate?.invoke()
    }

    fun updateSendUdp(send: Boolean) {
        sendUdp = send
        prefsContext?.getSharedPreferences("settings", Context.MODE_PRIVATE)
            ?.edit()?.putBoolean(PREF_SEND_UDP, send)?.apply()
        onUpdate?.invoke()
    }

    fun updateUdpTarget(target: String) {
        val clean = target.trim().ifEmpty { defaultTargetFromStream() }
        udpTarget = clean
        lastUdpError = null
        prefsContext?.getSharedPreferences("settings", Context.MODE_PRIVATE)
            ?.edit()?.putString(PREF_UDP_TARGET, clean)?.apply()
        onUpdate?.invoke()
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) = Unit

    override fun onSensorChanged(event: SensorEvent) {
        if (!enabled) return
        SensorManager.getRotationMatrixFromVector(rotMatrix, event.values)
        // Extract horizontal azimuth reliably even if the phone is held upright (>45 deg pitch)
        val zAxisVertical = kotlin.math.abs(rotMatrix[8]) >= 0.5f
        val m = if (zAxisVertical) {
            rotMatrix
        } else {
            SensorManager.remapCoordinateSystem(
                rotMatrix,
                SensorManager.AXIS_X,
                SensorManager.AXIS_Z,
                worldRemapped,
            )
            worldRemapped
        }
        SensorManager.getOrientation(m, eulerRad)
        // Android azimuth is clockwise from North (+ = right); Open Headstage counts + = left.
        val leftNow = -Math.toDegrees(eulerRad[0].toDouble()).toFloat()
        val pitchNow = -Math.toDegrees(eulerRad[1].toDouble()).toFloat()
        val rollNow = Math.toDegrees(eulerRad[2].toDouble()).toFloat()
        rawLeftDeg = leftNow
        if (!hasZero) {
            zeroLeftDeg = leftNow
            hasZero = true
        }
        val sign = if (invertYaw) -1f else 1f
        val wrapped = wrap180((leftNow - zeroLeftDeg) * sign)
        turnLeftDeg = wrapped
        pitchDeg = pitchNow
        rollDeg = rollNow

        Native.setHeadTurn(wrapped)
        if (sendUdp) {
            dispatchUdp(wrapped, pitchNow, rollNow)
        }

        val now = android.os.SystemClock.uptimeMillis()
        if (now - lastUiPostMs >= 80L) {
            lastUiPostMs = now
            main.post { onUpdate?.invoke() }
        }
    }

    private fun wrap180(deg: Float): Float {
        var d = (deg + 180f) % 360f
        if (d < 0f) d += 360f
        return d - 180f
    }

    private fun dispatchUdp(turnLeft: Float, pitch: Float, roll: Float) {
        val targetSpec = udpTarget
        udpExecutor.execute {
            try {
                val (host, port) = parseHostPort(targetSpec)
                val sock = socket?.takeIf { !it.isClosed } ?: DatagramSocket().also { socket = it }
                // OpenTrack UDP format: 6 little-endian f64 [x_cm, y_cm, z_cm, yaw_right_deg, pitch_deg, roll_deg]
                val buf = ByteBuffer.allocate(48).order(ByteOrder.LITTLE_ENDIAN)
                buf.putDouble(0.0)
                buf.putDouble(0.0)
                buf.putDouble(0.0)
                buf.putDouble((-turnLeft).toDouble())
                buf.putDouble(pitch.toDouble().coerceIn(-90.0, 90.0))
                buf.putDouble(roll.toDouble().coerceIn(-180.0, 180.0))
                val bytes = buf.array()
                val addr = InetAddress.getByName(host)
                sock.send(DatagramPacket(bytes, bytes.size, addr, port))
                packetsSent += 1L
                lastUdpError = null
            } catch (e: Exception) {
                lastUdpError = e.message ?: "UDP send failed"
            }
        }
    }

    private fun parseHostPort(spec: String): Pair<String, Int> {
        val clean = spec.trim().removePrefix("udp://").removePrefix("http://")
        val colon = clean.lastIndexOf(':')
        if (colon > 0) {
            val h = clean.substring(0, colon).trim()
            val p = clean.substring(colon + 1).trim().toIntOrNull() ?: OPENTRACK_PORT
            return h to p.coerceIn(1, 65535)
        }
        return clean.ifEmpty { "127.0.0.1" } to OPENTRACK_PORT
    }

    fun shortBadge(): String? {
        if (!enabled) return null
        val rounded = turnLeftDeg.roundToInt()
        val sign = if (rounded > 0) "+" else ""
        return "Head $sign${rounded}°"
    }
}
