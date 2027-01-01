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
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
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
    private var sessionStartMs: Long = 0L
    private var lastTitle: String = "Livora"
    private var lastBody: String = "Connecting..."
    private var lastSubText: String = ""
    private var lastDetail: String = ""
    private var lastMicMuted: Boolean = false
    private var showActions: Boolean = false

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
            ACTION_PREWARM_MIC -> {
                // Called while MainActivity is still in the foreground right before launching
                // the MediaProjection dialog so Android 14/15 grants microphone FGS eligibility
                // even if the user selects "Share a single app" (which auto-backgrounds Livora).
                val notif = buildNotification("Waiting for screen share permission...")
                val hasMic = ContextCompat.checkSelfPermission(
                    this,
                    Manifest.permission.RECORD_AUDIO
                ) == PackageManager.PERMISSION_GRANTED
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && hasMic) {
                    try {
                        startForeground(NOTIFICATION_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
                        _hasMicForegroundType.value = true
                        Log.i(TAG, "[INFO] Mic foreground service pre-warmed")
                    } catch (e: SecurityException) {
                        _hasMicForegroundType.value = false
                        Log.w(TAG, "[WARN] Mic pre-warm denied: ${e.message}")
                    } catch (e: IllegalStateException) {
                        _hasMicForegroundType.value = false
                        Log.w(TAG, "[WARN] Mic pre-warm unavailable: ${e.message}")
                    }
                }
            }
            ACTION_START -> {
                val isCameraMode = intent.getBooleanExtra(EXTRA_CAMERA_MODE, false)
                sessionStartMs = System.currentTimeMillis()
                lastTitle = "Livora"
                lastBody = "Connecting..."
                lastSubText = ""
                lastDetail = ""
                lastMicMuted = false
                showActions = true
                Log.i(TAG, "[INFO] Service START (camera=$isCameraMode) -- acquiring wake lock and foreground")
                val notif = buildNotification()
                val started = startForegroundSafely(notif, isCameraMode)
                if (!started) {
                    Log.w(TAG, "[WARN] Unable to promote service to foreground (stale/background restart); stopping cleanly")
                    _isForegroundReady.value = false
                    _hasMicForegroundType.value = false
                    releaseWakeLock()
                    stopSelf()
                    return START_NOT_STICKY
                }
                acquireWakeLock()
                _isForegroundReady.value = true
            }
            ACTION_UPDATE_STATUS -> {
                if (!_isForegroundReady.value) {
                    return START_NOT_STICKY
                }
                lastBody = intent.getStringExtra(EXTRA_STATUS) ?: "Live"
                intent.getStringExtra(EXTRA_SUBTEXT)?.let { lastSubText = it }
                intent.getStringExtra(EXTRA_DETAIL)?.let { lastDetail = it }
                if (intent.hasExtra(EXTRA_MIC_MUTED)) {
                    lastMicMuted = intent.getBooleanExtra(EXTRA_MIC_MUTED, false)
                }
                if (intent.hasExtra(EXTRA_START_MS)) {
                    val start = intent.getLongExtra(EXTRA_START_MS, 0L)
                    if (start > 0L) sessionStartMs = start
                }
                showActions = true
                updateNotification()
            }
            ACTION_SAVE_CLIP -> {
                Log.i(TAG, "[INFO] Clip requested from notification")
                _clipRequests.tryEmit(Unit)
            }
            ACTION_TOGGLE_MIC -> {
                Log.i(TAG, "[INFO] Mic toggle requested from notification")
                _micToggleRequests.tryEmit(Unit)
            }
            ACTION_STOP_FROM_NOTIFICATION -> {
                Log.i(TAG, "[INFO] Stop requested from notification")
                _stopRequests.tryEmit(Unit)
                _isForegroundReady.value = false
                _hasMicForegroundType.value = false
                releaseWakeLock()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
            ACTION_STOP -> {
                Log.i(TAG, "[INFO] Service STOP")
                _isForegroundReady.value = false
                _hasMicForegroundType.value = false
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

    /**
     * Promote to foreground without crashing on Android 14/15 single-app MediaProjection.
     *
     * When the user picks "Share a single app", Android immediately brings that app to the
     * foreground before returning RESULT_OK. In that state, `mediaProjection` is exempted
     * but starting `microphone` from background throws SecurityException unless pre-warmed.
     * Always fall back cleanly to the primary FGS type instead of crashing the app.
     */
    private fun startForegroundSafely(notif: Notification, isCameraMode: Boolean): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            return runCatching {
                startForeground(NOTIFICATION_ID, notif)
                _hasMicForegroundType.value = true
            }.isSuccess
        }

        val primaryType = if (isCameraMode && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
        } else {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        }
        val hasMic = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.RECORD_AUDIO
        ) == PackageManager.PERMISSION_GRANTED

        if (hasMic && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            try {
                startForeground(
                    NOTIFICATION_ID,
                    notif,
                    primaryType or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                )
                _hasMicForegroundType.value = true
                return true
            } catch (e: SecurityException) {
                Log.w(TAG, "[WARN] Combined FGS type rejected (retrying without mic): ${e.message}")
            } catch (e: IllegalStateException) {
                Log.w(TAG, "[WARN] Combined FGS start rejected (retrying without mic): ${e.message}")
            }
        }

        return try {
            startForeground(NOTIFICATION_ID, notif, primaryType)
            _hasMicForegroundType.value = false
            true
        } catch (e: SecurityException) {
            Log.e(TAG, "[FAIL] Primary FGS type rejected: ${e.message}")
            _hasMicForegroundType.value = false
            false
        } catch (e: IllegalStateException) {
            Log.e(TAG, "[FAIL] Primary FGS start failed: ${e.message}")
            _hasMicForegroundType.value = false
            false
        }
    }

    override fun onDestroy() {
        _isForegroundReady.value = false
        _hasMicForegroundType.value = false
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

    private fun buildNotification(statusOverride: String? = null): Notification {
        val body = statusOverride ?: lastBody
        val contentIntent = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val builder = NotificationCompat.Builder(this, NOTIFICATION_CHANNEL_ID)
            .setContentTitle(lastTitle)
            .setContentText(body)
            .setSmallIcon(R.drawable.ic_stream_notification)
            .setColor(0xFF000000.toInt())
            .setContentIntent(contentIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)

        if (lastSubText.isNotEmpty()) {
            builder.setSubText(lastSubText)
        }
        if (sessionStartMs > 0L) {
            builder.setWhen(sessionStartMs)
                .setShowWhen(true)
                .setUsesChronometer(true)
        }
        if (lastDetail.isNotEmpty()) {
            builder.setStyle(NotificationCompat.BigTextStyle().bigText(lastDetail))
        }

        if (showActions) {
            val clipIntent = PendingIntent.getService(
                this, 2,
                Intent(this, StreamingForegroundService::class.java).apply {
                    action = ACTION_SAVE_CLIP
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            val micIntent = PendingIntent.getService(
                this, 3,
                Intent(this, StreamingForegroundService::class.java).apply {
                    action = ACTION_TOGGLE_MIC
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            val stopIntent = PendingIntent.getService(
                this, 1,
                Intent(this, StreamingForegroundService::class.java).apply {
                    action = ACTION_STOP_FROM_NOTIFICATION
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            builder.addAction(0, "Clip", clipIntent)
            builder.addAction(0, if (lastMicMuted) "Unmute Mic" else "Mute Mic", micIntent)
            builder.addAction(R.drawable.ic_stop, "Stop", stopIntent)
        }

        return builder.build()
    }

    fun updateNotification() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIFICATION_ID, buildNotification())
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
        const val ACTION_PREWARM_MIC = "dev.livora.action.PREWARM_MIC"
        const val ACTION_START = "dev.livora.action.START_STREAM"
        const val ACTION_UPDATE_STATUS = "dev.livora.action.UPDATE_STATUS"
        const val ACTION_SAVE_CLIP = "dev.livora.action.SAVE_CLIP"
        const val ACTION_TOGGLE_MIC = "dev.livora.action.TOGGLE_MIC"
        const val ACTION_STOP = "dev.livora.action.STOP_STREAM"
        const val ACTION_STOP_FROM_NOTIFICATION = "dev.livora.action.STOP_STREAM_FROM_NOTIFICATION"
        const val EXTRA_STATUS = "status"
        const val EXTRA_SUBTEXT = "subtext"
        const val EXTRA_DETAIL = "detail"
        const val EXTRA_MIC_MUTED = "mic_muted"
        const val EXTRA_START_MS = "start_ms"
        const val EXTRA_CAMERA_MODE = "camera_mode"

        private val _isForegroundReady = MutableStateFlow(false)
        /** True once `startForeground(...)` has completed (Android 14/15 requirement). */
        val isForegroundReady: StateFlow<Boolean> = _isForegroundReady.asStateFlow()

        private val _hasMicForegroundType = MutableStateFlow(false)
        /** True if the active foreground service holds `FOREGROUND_SERVICE_TYPE_MICROPHONE`. */
        val hasMicForegroundType: StateFlow<Boolean> = _hasMicForegroundType.asStateFlow()

        private val _stopRequests = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
        /** Emitted when the user taps Stop in the foreground notification. */
        val stopRequests: SharedFlow<Unit> = _stopRequests.asSharedFlow()

        private val _clipRequests = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
        /** Emitted when the user taps Clip in the foreground notification. */
        val clipRequests: SharedFlow<Unit> = _clipRequests.asSharedFlow()

        private val _micToggleRequests = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
        /** Emitted when the user taps Mute/Unmute Mic in the foreground notification. */
        val micToggleRequests: SharedFlow<Unit> = _micToggleRequests.asSharedFlow()

        fun prewarmMicIntent(context: Context): Intent =
            Intent(context, StreamingForegroundService::class.java).apply {
                action = ACTION_PREWARM_MIC
            }

        fun startIntent(context: Context, isCameraMode: Boolean = false): Intent =
            Intent(context, StreamingForegroundService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_CAMERA_MODE, isCameraMode)
            }

        fun stopIntent(context: Context): Intent =
            Intent(context, StreamingForegroundService::class.java)
                .apply { action = ACTION_STOP }

        fun updateStatusIntent(
            context: Context,
            status: String,
            subText: String = "",
            detail: String = "",
            micMuted: Boolean = false,
            startMs: Long = 0L
        ): Intent =
            Intent(context, StreamingForegroundService::class.java)
                .apply {
                    action = ACTION_UPDATE_STATUS
                    putExtra(EXTRA_STATUS, status)
                    putExtra(EXTRA_SUBTEXT, subText)
                    putExtra(EXTRA_DETAIL, detail)
                    putExtra(EXTRA_MIC_MUTED, micMuted)
                    if (startMs > 0L) putExtra(EXTRA_START_MS, startMs)
                }
    }
}
