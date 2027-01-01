package dev.livora.core.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Binder
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleService
import dev.livora.R
import dev.livora.ui.MainActivity
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

private const val TAG = "[LivoraService]"
private const val NOTIFICATION_CHANNEL_ID = "livora_streaming"
private const val NOTIFICATION_ID = 1001
private const val WAKELOCK_TAG = "dev.livora:streaming_session"

/**
 * Thin foreground service shell — keeps the process alive and prevents the
 * system from reclaiming resources while a stream is active.
 *
 * Responsibilities (only these):
 *   1. Hold FOREGROUND_SERVICE + mediaProjection type declaration → required
 *      before MediaProjection token can be used on API 34+.
 *   2. Hold a PARTIAL_WAKE_LOCK for the session duration.
 *   3. Display a persistent notification showing stream status.
 *
 * State, thermal governance, and reconnect logic all live in [StreamSession]
 * (owned by [StreamViewModel]). The service receives notification text updates
 * via [ACTION_UPDATE_STATUS] intents — no internal state machine here.
 *
 * Lifecycle:
 *   - Started by MainActivity before MediaProjection is obtained (API 34 requirement).
 *   - Stopped when StreamSession ends (user stop or fatal error).
 */
class StreamingForegroundService : LifecycleService() {

    inner class LocalBinder : Binder() {
        val service: StreamingForegroundService get() = this@StreamingForegroundService
    }

    private val binder = LocalBinder()
    private var wakeLock: PowerManager.WakeLock? = null

    // -------------------------------------------------------------------------
    // Lifecycle
    // -------------------------------------------------------------------------

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        Log.i(TAG, "[INFO] Streaming foreground service created")
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        super.onStartCommand(intent, flags, startId)

        when (intent?.action) {
            ACTION_START -> {
                val isCameraMode = intent.getBooleanExtra(EXTRA_CAMERA_MODE, false)
                Log.i(TAG, "[INFO] Service START (camera=$isCameraMode) -- acquiring wake lock and foreground")
                val notif = buildNotification("Connecting...")
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    var type = if (isCameraMode && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
                    } else {
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
                    }
                    val hasMic = ContextCompat.checkSelfPermission(
                        this,
                        Manifest.permission.RECORD_AUDIO
                    ) == PackageManager.PERMISSION_GRANTED
                    if (hasMic && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        type = type or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                    }
                    startForeground(NOTIFICATION_ID, notif, type)
                } else {
                    startForeground(NOTIFICATION_ID, notif)
                }
                acquireWakeLock()
                _isForegroundReady.value = true
            }
            ACTION_UPDATE_STATUS -> {
                val status = intent.getStringExtra(EXTRA_STATUS) ?: "Live"
                Log.i(TAG, "[INFO] Notification update: $status")
                updateNotification(status)
            }
            ACTION_STOP -> {
                Log.i(TAG, "[INFO] Service STOP")
                _isForegroundReady.value = false
                releaseWakeLock()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
        }

        return START_NOT_STICKY // do not restart if killed — session is gone
    }

    override fun onBind(intent: Intent): IBinder {
        super.onBind(intent)
        return binder
    }

    override fun onDestroy() {
        _isForegroundReady.value = false
        releaseWakeLock()
        Log.i(TAG, "[INFO] Streaming foreground service destroyed")
        super.onDestroy()
    }

    // -------------------------------------------------------------------------
    // Notification
    // -------------------------------------------------------------------------

    private fun createNotificationChannel() {
        val channel = NotificationChannel(
            NOTIFICATION_CHANNEL_ID,
            "Livora Streaming",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "Active streaming session"
            setShowBadge(false)
        }
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(status: String): Notification {
        val contentIntent = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val stopIntent = PendingIntent.getService(
            this, 1,
            stopIntent(this),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        return NotificationCompat.Builder(this, NOTIFICATION_CHANNEL_ID)
            .setContentTitle("Livora")
            .setContentText(status)
            .setSmallIcon(R.drawable.ic_stream_notification)
            .setContentIntent(contentIntent)
            .addAction(R.drawable.ic_stop, "Stop", stopIntent)
            .setOngoing(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    fun updateNotification(status: String) {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIFICATION_ID, buildNotification(status))
    }

    // -------------------------------------------------------------------------
    // Wake lock
    // -------------------------------------------------------------------------

    private fun acquireWakeLock() {
        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKELOCK_TAG)
            .also { it.acquire(8 * 60 * 60 * 1_000L) } // 8-hour hard ceiling
        Log.i(TAG, "[INFO] Wake lock acquired")
    }

    private fun releaseWakeLock() {
        wakeLock?.let { if (it.isHeld) it.release() }
        wakeLock = null
        Log.i(TAG, "[INFO] Wake lock released")
    }

    // -------------------------------------------------------------------------
    // Intent factory (companion)
    // -------------------------------------------------------------------------

    companion object {
        const val ACTION_START = "dev.livora.action.START_STREAM"
        const val ACTION_UPDATE_STATUS = "dev.livora.action.UPDATE_STATUS"
        const val ACTION_STOP = "dev.livora.action.STOP_STREAM"
        const val EXTRA_STATUS = "status"
        const val EXTRA_CAMERA_MODE = "camera_mode"

        private val _isForegroundReady = MutableStateFlow(false)
        /** True once `startForeground(...)` has completed (Android 14/15 requirement). */
        val isForegroundReady: StateFlow<Boolean> = _isForegroundReady.asStateFlow()

        fun startIntent(context: Context, isCameraMode: Boolean = false): Intent =
            Intent(context, StreamingForegroundService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_CAMERA_MODE, isCameraMode)
            }

        fun stopIntent(context: Context): Intent =
            Intent(context, StreamingForegroundService::class.java)
                .apply { action = ACTION_STOP }

        fun updateStatusIntent(context: Context, status: String): Intent =
            Intent(context, StreamingForegroundService::class.java)
                .apply {
                    action = ACTION_UPDATE_STATUS
                    putExtra(EXTRA_STATUS, status)
                }
    }
}
