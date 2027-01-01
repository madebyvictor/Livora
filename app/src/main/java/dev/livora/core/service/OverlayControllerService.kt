package dev.livora.core.service

import android.annotation.SuppressLint
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlin.math.abs

private const val TAG = "[LivoraOverlay]"
private const val PREFS_OVERLAY = "livora_overlay_prefs"
private const val COLOR_BG_PANEL = 0xEB000000.toInt()
private const val COLOR_BG_TAB = 0xBF000000.toInt()
private const val COLOR_BG_STATS = 0xB3000000.toInt()
private const val COLOR_BG_BTN = 0xFF141414.toInt()
private const val COLOR_STROKE = 0xFF242424.toInt()
private const val COLOR_MARBLE = 0xFFF5F3EE.toInt()
private const val COLOR_STONE = 0xFF8F8B84.toInt()
private const val COLOR_BLACK = 0xFF000000.toInt()

enum class OverlayAction {
    TOGGLE_MIC,
    TOGGLE_GAME,
    SAVE_CLIP,
    TOGGLE_PAUSE,
    STOP_STREAM
}

data class OverlayTelemetry(
    val isLive: Boolean = false,
    val statusLabel: String = "LIVE",
    val sessionStartMs: Long = 0L,
    val bitrateKbps: Long = 0L,
    val fps: Int = 0,
    val batteryTempC: Float? = null,
    val micMuted: Boolean = false,
    val gameMuted: Boolean = false,
    val paused: Boolean = false
)

/**
 * Crash-isolated Game Mode floating overlay service.
 *
 * Uses lightweight native Android Views (zero Compose runtime overhead) so BGMI / games
 * keep full FPS and focus (`FLAG_NOT_FOCUSABLE`). Automatically invisible to viewers when
 * using Android 14/15 "Share a single app" capture mode.
 */
class OverlayControllerService : Service() {

    private var windowManager: WindowManager? = null
    private val serviceScope = CoroutineScope(Dispatchers.Main.immediate + SupervisorJob())
    private val mainHandler = Handler(Looper.getMainLooper())
    private val prefs by lazy { getSharedPreferences(PREFS_OVERLAY, Context.MODE_PRIVATE) }

    private var tabView: View? = null
    private var tabParams: WindowManager.LayoutParams? = null
    private var panelView: View? = null
    private var panelParams: WindowManager.LayoutParams? = null
    private var statsView: TextView? = null
    private var statsParams: WindowManager.LayoutParams? = null

    private var isExpanded = false
    private var showStats = false
    private var stopConfirmArmed = false
    private var currentTelemetry = OverlayTelemetry()

    // Cached button refs for zero-allocation updates
    private var panelStatsLine: TextView? = null
    private var btnMic: TextView? = null
    private var btnGame: TextView? = null
    private var btnClip: TextView? = null
    private var btnPause: TextView? = null
    private var btnStats: TextView? = null
    private var btnStop: TextView? = null

    private val resetStopConfirmRunnable = Runnable {
        stopConfirmArmed = false
        updateButtonStates(currentTelemetry)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        if (!Settings.canDrawOverlays(this)) {
            Log.w(TAG, "[WARN] Overlay permission missing; stopping OverlayControllerService")
            stopSelf()
            return
        }
        windowManager = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        showStats = prefs.getBoolean("show_stats", false)
        attachTabView()
        if (showStats) {
            attachStatsStrip()
        }

        serviceScope.launch {
            _telemetry.collectLatest { data ->
                currentTelemetry = data
                renderTelemetry(data)
            }
        }
        Log.i(TAG, "[INFO] Overlay controller service created")
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopSelf()
                return START_NOT_STICKY
            }
        }
        return START_NOT_STICKY
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Re-snap edge tab & panel cleanly to the saved position for the new orientation.
        val tView = tabView
        val tParams = tabParams
        if (tView != null && tParams != null) {
            val (onRight, yPos) = loadAnchorPosition()
            val (screenW, screenH) = screenSize()
            tParams.x = if (onRight) (screenW - tParams.width).coerceAtLeast(0) else 0
            tParams.y = yPos.coerceIn(dp(24), (screenH - dp(96)).coerceAtLeast(dp(24)))
            runCatching { windowManager?.updateViewLayout(tView, tParams) }
        }
        if (isExpanded) {
            collapsePanel()
        }
        statsView?.let { sv ->
            statsParams?.let { sp ->
                val (screenW, _) = screenSize()
                sp.x = (screenW / 2 - dp(110)).coerceAtLeast(dp(8))
                runCatching { windowManager?.updateViewLayout(sv, sp) }
            }
        }
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(resetStopConfirmRunnable)
        serviceScope.cancel()
        removeViewSafe(tabView)
        removeViewSafe(panelView)
        removeViewSafe(statsView)
        tabView = null
        panelView = null
        statsView = null
        Log.i(TAG, "[INFO] Overlay controller service destroyed")
        super.onDestroy()
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun attachTabView() {
        val wm = windowManager ?: return
        val container = FrameLayout(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                setColor(COLOR_BG_TAB)
                setStroke(dp(1), COLOR_STROKE)
                cornerRadius = dp(8).toFloat()
            }
        }
        val grip = View(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                setColor(COLOR_MARBLE)
                cornerRadius = dp(2).toFloat()
            }
        }
        val gripLp = FrameLayout.LayoutParams(dp(3), dp(28), Gravity.CENTER)
        container.addView(grip, gripLp)

        val (onRight, savedY) = loadAnchorPosition()
        val (screenW, screenH) = screenSize()
        val params = WindowManager.LayoutParams(
            dp(20),
            dp(64),
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = if (onRight) screenW - dp(20) else 0
            y = savedY.coerceIn(dp(24), (screenH - dp(96)).coerceAtLeast(dp(24)))
        }

        val touchSlop = ViewConfiguration.get(this).scaledTouchSlop
        var startRawX = 0f
        var startRawY = 0f
        var startX = 0
        var startY = 0
        var moved = false

        container.setOnTouchListener { _, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    startRawX = event.rawX
                    startRawY = event.rawY
                    startX = params.x
                    startY = params.y
                    moved = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (event.rawX - startRawX).toInt()
                    val dy = (event.rawY - startRawY).toInt()
                    if (!moved && (abs(dx) > touchSlop || abs(dy) > touchSlop)) {
                        moved = true
                    }
                    if (moved) {
                        val (sw, sh) = screenSize()
                        params.x = (startX + dx).coerceIn(0, (sw - params.width).coerceAtLeast(0))
                        params.y = (startY + dy).coerceIn(dp(16), (sh - params.height - dp(16)).coerceAtLeast(dp(16)))
                        runCatching { wm.updateViewLayout(container, params) }
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (!moved) {
                        expandPanel()
                    } else {
                        val (sw, _) = screenSize()
                        val snapRight = (params.x + params.width / 2) >= (sw / 2)
                        params.x = if (snapRight) (sw - params.width).coerceAtLeast(0) else 0
                        runCatching { wm.updateViewLayout(container, params) }
                        saveAnchorPosition(snapRight, params.y)
                    }
                    true
                }
                else -> false
            }
        }

        runCatching {
            wm.addView(container, params)
            tabView = container
            tabParams = params
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to attach overlay tab: ${e.message}")
        }
    }

    private fun expandPanel() {
        if (isExpanded) return
        val wm = windowManager ?: return
        isExpanded = true
        stopConfirmArmed = false
        mainHandler.removeCallbacks(resetStopConfirmRunnable)

        val panel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                setColor(COLOR_BG_PANEL)
                setStroke(dp(1), COLOR_STROKE)
                cornerRadius = dp(10).toFloat()
            }
            setPadding(dp(10), dp(8), dp(10), dp(10))
        }

        // Top compact telemetry line + Hide control
        val header = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), 0, dp(2), dp(8))
        }
        val statsLine = TextView(this).apply {
            setTextColor(COLOR_STONE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            typeface = Typeface.MONOSPACE
            text = formatTelemetryLine(currentTelemetry)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        panelStatsLine = statsLine
        val hideBtn = TextView(this).apply {
            text = "Hide"
            setTextColor(COLOR_MARBLE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            setPadding(dp(10), dp(4), dp(4), dp(4))
            setOnClickListener { collapsePanel() }
        }
        header.addView(statsLine)
        header.addView(hideBtn)
        panel.addView(header)

        // Row 1: Mic | Game | Clip | Pause
        val row1 = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        btnMic = makeActionButton("Mic") { _actions.tryEmit(OverlayAction.TOGGLE_MIC) }
        btnGame = makeActionButton("Game") { _actions.tryEmit(OverlayAction.TOGGLE_GAME) }
        btnClip = makeActionButton("Clip") { _actions.tryEmit(OverlayAction.SAVE_CLIP) }
        btnPause = makeActionButton("Pause") { _actions.tryEmit(OverlayAction.TOGGLE_PAUSE) }
        addRowButton(row1, btnMic!!, addMarginEnd = true)
        addRowButton(row1, btnGame!!, addMarginEnd = true)
        addRowButton(row1, btnClip!!, addMarginEnd = true)
        addRowButton(row1, btnPause!!, addMarginEnd = false)
        panel.addView(row1)

        // Row 2: Stats | Stop (2-tap confirm)
        val row2 = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(0, dp(6), 0, 0)
        }
        btnStats = makeActionButton("Stats") { toggleStatsStrip() }
        btnStop = makeActionButton("Stop") { handleStopTap() }
        addRowButton(row2, btnStats!!, addMarginEnd = true)
        addRowButton(row2, btnStop!!, addMarginEnd = false)
        panel.addView(row2)

        val (sw, sh) = screenSize()
        val panelWidth = minOf(dp(276), (sw - dp(32)).coerceAtLeast(dp(220)))
        val (onRight, savedY) = loadAnchorPosition()
        val params = WindowManager.LayoutParams(
            panelWidth,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = if (onRight) (sw - panelWidth - dp(10)).coerceAtLeast(dp(8)) else dp(10)
            y = savedY.coerceIn(dp(24), (sh - dp(160)).coerceAtLeast(dp(24)))
        }

        tabView?.visibility = View.GONE
        runCatching {
            wm.addView(panel, params)
            panelView = panel
            panelParams = params
            updateButtonStates(currentTelemetry)
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to attach overlay panel: ${e.message}")
            isExpanded = false
            tabView?.visibility = View.VISIBLE
        }
    }

    private fun collapsePanel() {
        if (!isExpanded) return
        isExpanded = false
        stopConfirmArmed = false
        mainHandler.removeCallbacks(resetStopConfirmRunnable)
        removeViewSafe(panelView)
        panelView = null
        panelParams = null
        panelStatsLine = null
        btnMic = null
        btnGame = null
        btnClip = null
        btnPause = null
        btnStats = null
        btnStop = null
        tabView?.visibility = View.VISIBLE
    }

    private fun toggleStatsStrip() {
        showStats = !showStats
        prefs.edit().putBoolean("show_stats", showStats).apply()
        if (showStats) {
            attachStatsStrip()
        } else {
            removeViewSafe(statsView)
            statsView = null
            statsParams = null
        }
        updateButtonStates(currentTelemetry)
    }

    private fun attachStatsStrip() {
        if (statsView != null) return
        val wm = windowManager ?: return
        val tv = TextView(this).apply {
            setTextColor(COLOR_MARBLE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10f)
            typeface = Typeface.MONOSPACE
            setPadding(dp(10), dp(4), dp(10), dp(4))
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                setColor(COLOR_BG_STATS)
                setStroke(dp(1), COLOR_STROKE)
                cornerRadius = dp(6).toFloat()
            }
            text = formatTelemetryLine(currentTelemetry)
        }
        val (sw, _) = screenSize()
        val params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            // FLAG_NOT_TOUCHABLE ensures 100% of game touches pass right through the stats strip.
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = (sw / 2 - dp(90)).coerceAtLeast(dp(8))
            y = if (isLandscape()) dp(10) else dp(44)
        }
        runCatching {
            wm.addView(tv, params)
            statsView = tv
            statsParams = params
        }.onFailure { e ->
            Log.w(TAG, "[WARN] Failed to attach stats strip: ${e.message}")
        }
    }

    private fun handleStopTap() {
        if (!stopConfirmArmed) {
            stopConfirmArmed = true
            updateButtonStates(currentTelemetry)
            mainHandler.removeCallbacks(resetStopConfirmRunnable)
            mainHandler.postDelayed(resetStopConfirmRunnable, 3000L)
        } else {
            mainHandler.removeCallbacks(resetStopConfirmRunnable)
            stopConfirmArmed = false
            _actions.tryEmit(OverlayAction.STOP_STREAM)
            collapsePanel()
        }
    }

    private fun makeActionButton(label: String, onClick: () -> Unit): TextView {
        return TextView(this).apply {
            text = label
            gravity = Gravity.CENTER
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setTypeface(null, Typeface.BOLD)
            setPadding(dp(4), dp(10), dp(4), dp(10))
            setOnClickListener { onClick() }
        }
    }

    private fun addRowButton(row: LinearLayout, view: TextView, addMarginEnd: Boolean) {
        val lp = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply {
            if (addMarginEnd) marginEnd = dp(6)
        }
        row.addView(view, lp)
    }

    private fun styleButton(btn: TextView?, label: String, activeInverted: Boolean) {
        btn ?: return
        btn.text = label
        btn.setTextColor(if (activeInverted) COLOR_BLACK else COLOR_MARBLE)
        btn.background = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            setColor(if (activeInverted) COLOR_MARBLE else COLOR_BG_BTN)
            setStroke(dp(1), if (activeInverted) COLOR_MARBLE else COLOR_STROKE)
            cornerRadius = dp(6).toFloat()
        }
    }

    private fun renderTelemetry(data: OverlayTelemetry) {
        val line = formatTelemetryLine(data)
        panelStatsLine?.text = line
        statsView?.text = line
        updateButtonStates(data)
    }

    private fun updateButtonStates(data: OverlayTelemetry) {
        styleButton(btnMic, if (data.micMuted) "Mic off" else "Mic", data.micMuted)
        styleButton(btnGame, if (data.gameMuted) "Game off" else "Game", data.gameMuted)
        styleButton(btnClip, "Clip", false)
        styleButton(btnPause, if (data.paused) "Resume" else "Pause", data.paused)
        styleButton(btnStats, if (showStats) "Stats on" else "Stats", showStats)
        styleButton(btnStop, if (stopConfirmArmed) "Confirm" else "Stop", stopConfirmArmed)
    }

    private fun formatTelemetryLine(data: OverlayTelemetry): String {
        val uptimeSec = if (data.sessionStartMs > 0L) {
            ((System.currentTimeMillis() - data.sessionStartMs) / 1000L).coerceAtLeast(0L)
        } else {
            0L
        }
        val mm = (uptimeSec / 60L)
        val ss = (uptimeSec % 60L)
        val timeStr = if (mm >= 60) {
            "%d:%02d:%02d".format(mm / 60, mm % 60, ss)
        } else {
            "%02d:%02d".format(mm, ss)
        }
        val parts = mutableListOf<String>()
        if (data.paused) {
            parts += "PAUSED"
        } else {
            parts += timeStr
        }
        if (data.bitrateKbps > 0L) {
            parts += "%.1fM".format(data.bitrateKbps / 1000f)
        }
        if (data.fps > 0) {
            parts += "${data.fps}f"
        }
        data.batteryTempC?.let { temp ->
            parts += "%.0fC".format(temp)
        }
        return parts.joinToString(" · ")
    }

    private fun isLandscape(): Boolean {
        return resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
    }

    private fun loadAnchorPosition(): Pair<Boolean, Int> {
        val keyPrefix = if (isLandscape()) "land" else "port"
        val (_, sh) = screenSize()
        val onRight = prefs.getBoolean("${keyPrefix}_right", true)
        val yPos = prefs.getInt("${keyPrefix}_y", (sh * 0.35f).toInt())
        return onRight to yPos
    }

    private fun saveAnchorPosition(onRight: Boolean, yPos: Int) {
        val keyPrefix = if (isLandscape()) "land" else "port"
        prefs.edit()
            .putBoolean("${keyPrefix}_right", onRight)
            .putInt("${keyPrefix}_y", yPos)
            .apply()
    }

    private fun screenSize(): Pair<Int, Int> {
        val dm = resources.displayMetrics
        return dm.widthPixels to dm.heightPixels
    }

    private fun dp(value: Int): Int {
        return TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            resources.displayMetrics
        ).toInt()
    }

    private fun removeViewSafe(view: View?) {
        if (view != null) {
            runCatching { windowManager?.removeView(view) }
        }
    }

    companion object {
        const val ACTION_START = "dev.livora.overlay.START"
        const val ACTION_STOP = "dev.livora.overlay.STOP"

        private val _actions = MutableSharedFlow<OverlayAction>(extraBufferCapacity = 8)
        val actionRequests: SharedFlow<OverlayAction> = _actions.asSharedFlow()

        private val _telemetry = MutableStateFlow(OverlayTelemetry())
        val telemetry: StateFlow<OverlayTelemetry> = _telemetry.asStateFlow()

        fun updateTelemetry(data: OverlayTelemetry) {
            _telemetry.value = data
        }

        fun startIntent(context: Context): Intent {
            return Intent(context, OverlayControllerService::class.java).apply {
                action = ACTION_START
            }
        }

        fun stopIntent(context: Context): Intent {
            return Intent(context, OverlayControllerService::class.java).apply {
                action = ACTION_STOP
            }
        }
    }
}
