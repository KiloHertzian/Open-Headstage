package org.openheadstage.app

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.media.projection.MediaProjectionManager
import android.os.IBinder

/** After an update the old process is gone; other apps get their sound back. */
class Updated : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = Player.init(context)
}

/** Keeps playback alive with the screen off, with a notification to control it. */
class PlaybackService : Service() {
    private lateinit var session: MediaSession
    private var shown = ""

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        Player.init(this)
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.app_name), NotificationManager.IMPORTANCE_LOW),
        )
        session = MediaSession(this, "headstage").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = Player.resume()
                override fun onPause() = Player.pause()
                override fun onStop() = Player.stop()
            })
            isActive = true
        }
        Player.service = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent == null) {
            // Restarted by Android after a crash. The other apps have their
            // sound back by now, see Player.init, and nothing starts by itself.
            finish()
            return START_NOT_STICKY
        }
        // A started foreground service must show itself before anything else.
        shown = ""
        @Suppress("DEPRECATION") // the other one needs Android 13
        val consent = if (intent.action == CAPTURE) intent.getParcelableExtra<Intent>(CONSENT) else null
        show(starting = consent != null)
        if (consent != null) capture(consent)
        when (intent.action) {
            PLAY -> Player.resume()
            PAUSE -> Player.pause()
            STOP -> Player.stop()
        }
        if (Player.feed == null) finish()
        return if (Player.feed?.captures == true) START_STICKY else START_NOT_STICKY
    }

    private fun capture(consent: Intent) {
        try {
            val projection = getSystemService(MediaProjectionManager::class.java).getMediaProjection(Activity.RESULT_OK, consent)
                ?: throw IllegalStateException("no permission")
            Player.play(CaptureFeed(applicationContext, projection))
        } catch (e: RuntimeException) {
            Player.message = "Android did not start the capture: ${e.message}"
            Player.noteChanged()
        }
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Some phones kill the app next, and that must not leave another app silent.
        val captures = Player.feed?.captures == true
        if (captures || !Player.playing) Player.stop(hurry = captures)
    }

    /** Updates the notification when what it says has changed. */
    fun show(starting: Boolean = false) {
        val capturing = starting || Player.feed?.captures == true
        val yieldsButtons = capturing || Player.feed?.takesFocus == false
        val title = Player.feed?.title ?: getString(R.string.app_name)
        val room = Player.name(Player.room) + if (Player.bypass) " (bypassed)" else ""
        val now = "$title|$room|${Player.playing}|$yieldsButtons"
        if (now == shown) return
        shown = now
        // Headset buttons then go to the app whose sound this is.
        session.isActive = !yieldsButtons
        session.setMetadata(
            MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, room)
                .build(),
        )
        val state = if (Player.playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        session.setPlaybackState(
            PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP)
                .setState(state, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f)
                .build(),
        )
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val toggle = if (Player.playing) {
            action(android.R.drawable.ic_media_pause, getString(R.string.pause), PAUSE)
        } else {
            action(android.R.drawable.ic_media_play, getString(R.string.play), PLAY)
        }
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_note)
            .setContentTitle(title)
            .setContentText(room)
            .setContentIntent(open)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .addAction(toggle)
            .addAction(action(android.R.drawable.ic_menu_close_clear_cancel, "Stop", STOP))
            .setStyle(Notification.MediaStyle().setMediaSession(session.sessionToken).setShowActionsInCompactView(0, 1))
            .build()
        val playback = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
        val allowed = starting || (Player.feed as? CaptureFeed)?.allowed == true
        try {
            startForeground(1, notification, if (allowed) playback or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION else playback)
        } catch (_: SecurityException) {
            // The user has just ended the capture, and we are about to hear of it.
            startForeground(1, notification, playback)
        }
    }

    private fun action(icon: Int, label: String, what: String): Notification.Action {
        val intent = Intent(this, PlaybackService::class.java).setAction(what)
        val pending = PendingIntent.getService(this, what.hashCode(), intent, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Action.Builder(Icon.createWithResource(this, icon), label, pending).build()
    }

    fun finish() {
        Player.service = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        if (Player.service === this) Player.service = null
        session.release()
    }

    companion object {
        private const val CHANNEL = "playback"
        private const val PLAY = "play"
        private const val PAUSE = "pause"
        private const val STOP = "stop"
        private const val CAPTURE = "capture"
        private const val CONSENT = "consent"

        /** Starts the sound of other apps, with the user's answer to Android's question. */
        fun capture(context: Context, consent: Intent) {
            context.startForegroundService(
                Intent(context, PlaybackService::class.java).setAction(CAPTURE).putExtra(CONSENT, consent),
            )
        }
    }
}
