package dev.livora.core.service

import android.annotation.SuppressLint
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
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
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import dev.livora.R
import dev.livora.core.session.ChatOverlayConfig
import dev.livora.core.session.ChatOverlayStore
import dev.livora.core.session.ChatPlatform
import dev.livora.core.session.LiveChatMessage
import dev.livora.core.session.YouTubeLiveChatClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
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
import org.json.JSONObject
import kotlin.math.abs

private const val TAG = "[LivoraOverlay]"
private const val PREFS_OVERLAY = "livora_overlay_prefs"
private const val COLOR_BG_PANEL = 0xEB000000.toInt()
private const val COLOR_BG_BUTTON_FLOAT = 0xCC000000.toInt()
private const val COLOR_BG_STATS = 0xB3000000.toInt()
private const val COLOR_BG_BTN = 0xFF141414.toInt()
private const val COLOR_STROKE = 0xFF2E2E2E.toInt()
private const val COLOR_MARBLE = 0xFFF5F3EE.toInt()
private const val COLOR_STONE = 0xFF8F8B84.toInt()
private const val COLOR_BLACK = 0xFF000000.toInt()

sealed class OverlayAction {
    data object TOGGLE_MIC : OverlayAction()
    data object TOGGLE_GAME : OverlayAction()
    data object SAVE_CLIP : OverlayAction()
    data object TOGGLE_PAUSE : OverlayAction()
    data object STOP_STREAM : OverlayAction()
    data class SET_MIC_GAIN(val percent: Int) : OverlayAction()
    data class SET_GAME_GAIN(val percent: Int) : OverlayAction()
    data class SET_LIVE_BITRATE_MBPS(val mbps: Int) : OverlayAction()
}

data class OverlayTelemetry(
    val isLive: Boolean = false,
    val statusLabel: String = "LIVE",
    val sessionStartMs: Long = 0L,
    val bitrateKbps: Long = 0L,
    val targetBitrateMbps: Int = 8,
    val isUsbOrLan: Boolean = false,
    val fps: Int = 0,
    val batteryTempC: Float? = null,
    val micMuted: Boolean = false,
    val micBlocked: Boolean = false,
    val gameMuted: Boolean = false,
    val micGainPercent: Int = 100,
    val gameGainPercent: Int = 100,
    val paused: Boolean = false
)

/**
 * Crash-isolated Game Mode floating overlay service.
 *
 * - Round freely-movable floating button carrying Livora's "The Bridge" emblem.
 * - Tap outside the expanded panel to dismiss (zero Hide button clutter).
 * - Instant controls: Mic, Game Audio, Clip, Pause (branded OLED slate + audio mute),
 *   Stats (touch-passthrough strip), Live Chat (YouTube/Kick/Twitch with touch-through Lock),
 *   More (live Mic/Game gain, emergency bitrate, chat opacity), and 2-tap Stop.
 * - Separate saved coordinates for portrait and landscape.
 */
class OverlayControllerService : Service() {

    private var windowManager: WindowManager? = null
    private val serviceScope = CoroutineScope(Dispatchers.Main.immediate + SupervisorJob())
    private val mainHandler = Handler(Looper.getMainLooper())
    private val prefs by lazy { getSharedPreferences(PREFS_OVERLAY, Context.MODE_PRIVATE) }
    private val chatStore by lazy { ChatOverlayStore(this) }

    private var bubbleView: View? = null
    private var bubbleParams: WindowManager.LayoutParams? = null
    private var outsideScrimView: View? = null
    private var panelView: View? = null
    private var panelParams: WindowManager.LayoutParams? = null
    private var moreContainer: LinearLayout? = null
    private var statsView: TextView? = null
    private var statsParams: WindowManager.LayoutParams? = null

    // Lazy floating live chat (native InnerTube for YouTube; desktop-UA WebView for Kick/Twitch)
    private var chatContainer: FrameLayout? = null
    private var chatHeader: LinearLayout? = null
    private var chatResizeHandle: View? = null
    private var chatWebView: WebView? = null
    private var chatScrollView: ScrollView? = null
    private var chatMessagesLayout: LinearLayout? = null
    private var chatStatusText: TextView? = null
    private var ytChatJob: Job? = null
    private var chatParams: WindowManager.LayoutParams? = null
    private var chatVisible = false
    private var chatLocked = true
    private var chatConfig = ChatOverlayConfig()

    private var isExpanded = false
    private var showStats = false
    private var showMore = false
    private var stopConfirmArmed = false
    private var currentTelemetry = OverlayTelemetry()

    // Cached button refs
    private var panelStatsLine: TextView? = null
    private var btnMic: TextView? = null
    private var btnGameAudio: TextView? = null
    private var btnClip: TextView? = null
    private var btnPause: TextView? = null
    private var btnStats: TextView? = null
    private var btnChat: TextView? = null
    private var btnLockChat: TextView? = null
    private var btnMore: TextView? = null
    private var btnStop: TextView? = null

    private val micGainButtons = mutableMapOf<Int, TextView>()
    private val gameGainButtons = mutableMapOf<Int, TextView>()
    private val bitrateButtons = mutableMapOf<Int, TextView>()
    private val opacityButtons = mutableMapOf<Int, TextView>()

    private val resetStopConfirmRunnable = Runnable {
        stopConfirmArmed = false
        updateButtonStates(currentTelemetry)
    }
    private var cssRetryRunnable: Runnable? = null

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
        chatConfig = chatStore.load()
        chatLocked = chatConfig.locked

        attachFloatingButton()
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
            ACTION_REFRESH_CHAT -> {
                chatConfig = chatStore.load()
                if (chatVisible) {
                    applyChatOpacity()
                    when (chatConfig.platform) {
                        ChatPlatform.NONE -> {
                            destroyChatWindow()
                            updateButtonStates(currentTelemetry)
                        }
                        ChatPlatform.YOUTUBE -> {
                            val vid = ChatOverlayConfig.extractYouTubeVideoId(chatConfig.youtubeInput)
                            if (vid != null) attachNativeYouTubeChatWindow(vid) else destroyChatWindow()
                        }
                        else -> {
                            val url = chatConfig.activeUrl
                            if (url != null) attachWebChatWindow(url) else destroyChatWindow()
                        }
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (isExpanded) {
            collapsePanel()
        }
        val bView = bubbleView
        val bParams = bubbleParams
        if (bView != null && bParams != null) {
            val (savedX, savedY) = loadAnchorPosition(bParams.width, bParams.height)
            bParams.x = savedX
            bParams.y = savedY
            runCatching { windowManager?.updateViewLayout(bView, bParams) }
        }
        statsView?.let { sv ->
            statsParams?.let { sp ->
                val (sw, _) = screenSize()
                sp.x = (sw / 2 - dp(90)).coerceAtLeast(dp(8))
                sp.y = if (isLandscape()) dp(10) else dp(44)
                runCatching { windowManager?.updateViewLayout(sv, sp) }
            }
        }
        chatContainer?.let { cv ->
            chatParams?.let { cp ->
                val (x, y, w, h) = loadChatBounds()
                cp.x = x; cp.y = y; cp.width = w; cp.height = h
                runCatching { windowManager?.updateViewLayout(cv, cp) }
            }
        }
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(resetStopConfirmRunnable)
        serviceScope.cancel()
        destroyChatWindow()
        removeViewSafe(panelView)
        removeViewSafe(outsideScrimView)
        removeViewSafe(bubbleView)
        removeViewSafe(statsView)
        panelView = null
        outsideScrimView = null
        bubbleView = null
        statsView = null
        // Reset live telemetry so Quick Settings tile never stays stuck on "Live".
        _telemetry.value = _telemetry.value.copy(isLive = false)
        Log.i(TAG, "[INFO] Overlay controller service destroyed")
        super.onDestroy()
    }

    // -------------------------------------------------------------------------
    // Round freely-movable floating Livora button
    // -------------------------------------------------------------------------

    @SuppressLint("ClickableViewAccessibility")
    private fun attachFloatingButton() {
        val wm = windowManager ?: return
        val sizePx = dp(44)
        val container = FrameLayout(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(COLOR_BG_BUTTON_FLOAT)
                setStroke(dp(1), COLOR_STROKE)
            }
            elevation = dp(4).toFloat()
        }
        val logo = ImageView(this).apply {
            setImageResource(R.drawable.ic_stream_notification)
            setColorFilter(COLOR_MARBLE)
            scaleType = ImageView.ScaleType.FIT_CENTER
        }
        container.addView(logo, FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER))

        val (savedX, savedY) = loadAnchorPosition(sizePx, sizePx)
        val params = WindowManager.LayoutParams(
            sizePx,
            sizePx,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = savedX
            y = savedY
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
                        params.x = (startX + dx).coerceIn(dp(4), (sw - params.width - dp(4)).coerceAtLeast(dp(4)))
                        params.y = (startY + dy).coerceIn(dp(12), (sh - params.height - dp(12)).coerceAtLeast(dp(12)))
                        runCatching { wm.updateViewLayout(container, params) }
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (!moved) {
                        expandPanel()
                    } else {
                        saveAnchorPosition(params.x, params.y)
                    }
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    if (moved) {
                        saveAnchorPosition(params.x, params.y)
                    }
                    true
                }
                else -> false
            }
        }

        runCatching {
            wm.addView(container, params)
            bubbleView = container
            bubbleParams = params
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to attach floating overlay button: ${e.message}")
        }
    }

    // -------------------------------------------------------------------------
    // Expanded OLED control panel (tap anywhere outside to dismiss)
    // -------------------------------------------------------------------------

    private fun expandPanel() {
        if (isExpanded) return
        val wm = windowManager ?: return
        isExpanded = true
        showMore = false
        stopConfirmArmed = false
        mainHandler.removeCallbacks(resetStopConfirmRunnable)

        val scrim = View(this).apply {
            setBackgroundColor(Color.TRANSPARENT)
            setOnClickListener { collapsePanel() }
        }
        val scrimParams = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        )

        val panel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                setColor(COLOR_BG_PANEL)
                setStroke(dp(1), COLOR_STROKE)
                cornerRadius = dp(12).toFloat()
            }
            setPadding(dp(12), dp(10), dp(12), dp(12))
            isClickable = true
        }

        val statsLine = TextView(this).apply {
            setTextColor(COLOR_STONE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            typeface = Typeface.MONOSPACE
            gravity = Gravity.CENTER
            text = formatTelemetryLine(currentTelemetry)
            setPadding(0, 0, 0, dp(8))
        }
        panelStatsLine = statsLine
        panel.addView(statsLine)

        // Row 1: Mic | Game Audio | Clip
        val row1 = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        btnMic = makeActionButton("Mic") { _actions.tryEmit(OverlayAction.TOGGLE_MIC) }
        btnGameAudio = makeActionButton("Game Audio") { _actions.tryEmit(OverlayAction.TOGGLE_GAME) }
        btnClip = makeActionButton("Clip") { _actions.tryEmit(OverlayAction.SAVE_CLIP) }
        addRowButton(row1, btnMic!!, true)
        addRowButton(row1, btnGameAudio!!, true)
        addRowButton(row1, btnClip!!, false)
        panel.addView(row1)

        // Row 2: Pause | Stats | Chat
        val row2 = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(6), 0, 0)
        }
        btnPause = makeActionButton("Pause") { _actions.tryEmit(OverlayAction.TOGGLE_PAUSE) }
        btnStats = makeActionButton("Stats") { toggleStatsStrip() }
        btnChat = makeActionButton("Chat") { toggleChatWindow() }
        addRowButton(row2, btnPause!!, true)
        addRowButton(row2, btnStats!!, true)
        addRowButton(row2, btnChat!!, false)
        panel.addView(row2)

        // Row 3: Lock/Move Chat | More | Stop (2-tap confirm)
        val row3 = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(6), 0, 0)
        }
        btnLockChat = makeActionButton("Lock Chat") { toggleChatLock() }
        btnMore = makeActionButton("More") { toggleMoreDrawer() }
        btnStop = makeActionButton("Stop") { handleStopTap() }
        addRowButton(row3, btnLockChat!!, true)
        addRowButton(row3, btnMore!!, true)
        addRowButton(row3, btnStop!!, false)
        panel.addView(row3)

        // Expandable Phase 3 "More" drawer (live Mic/Game gain, emergency bitrate, chat opacity)
        val moreBox = buildMoreDrawer()
        moreBox.visibility = View.GONE
        moreContainer = moreBox
        panel.addView(moreBox)

        val (sw, sh) = screenSize()
        val panelWidth = minOf(dp(304), (sw - dp(24)).coerceAtLeast(dp(240)))
        val maxPanelH = (sh - dp(40)).coerceAtLeast(dp(180))
        // Wrap panel in a bounded ScrollView so the expanded More drawer never clips in landscape.
        val scrollWrapper = object : android.widget.ScrollView(this) {
            override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
                val cappedH = MeasureSpec.makeMeasureSpec(maxPanelH, MeasureSpec.AT_MOST)
                super.onMeasure(widthMeasureSpec, cappedH)
            }
        }.apply {
            isVerticalScrollBarEnabled = false
            overScrollMode = View.OVER_SCROLL_NEVER
            addView(
                panel,
                android.widget.FrameLayout.LayoutParams(
                    android.widget.FrameLayout.LayoutParams.MATCH_PARENT,
                    android.widget.FrameLayout.LayoutParams.WRAP_CONTENT
                )
            )
        }
        val bParams = bubbleParams
        val anchorX = bParams?.x ?: (sw - panelWidth - dp(12))
        val anchorY = bParams?.y ?: (sh / 3)
        val estPanelH = dp(178).coerceAtMost(maxPanelH)
        val params = WindowManager.LayoutParams(
            panelWidth,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            if (android.os.Build.VERSION.SDK_INT >= 28) {
                layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
            x = (anchorX - panelWidth / 2 + dp(22)).coerceIn(dp(10), (sw - panelWidth - dp(10)).coerceAtLeast(dp(10)))
            y = anchorY.coerceIn(dp(20), (sh - estPanelH - dp(20)).coerceAtLeast(dp(20)))
        }

        bubbleView?.visibility = View.GONE
        runCatching {
            wm.addView(scrim, scrimParams)
            outsideScrimView = scrim
            wm.addView(scrollWrapper, params)
            panelView = scrollWrapper
            panelParams = params
            updateButtonStates(currentTelemetry)
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to attach overlay panel: ${e.message}")
            removeViewSafe(scrim)
            outsideScrimView = null
            isExpanded = false
            bubbleView?.visibility = View.VISIBLE
        }
    }

    private fun buildMoreDrawer(): LinearLayout {
        micGainButtons.clear()
        gameGainButtons.clear()
        bitrateButtons.clear()
        opacityButtons.clear()

        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(10), 0, 0)
        }
        val divider = View(this).apply {
            setBackgroundColor(COLOR_STROKE)
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)).apply {
                bottomMargin = dp(8)
            }
        }
        box.addView(divider)

        box.addView(makeChipRow("MIC GAIN", listOf(50, 100, 150, 200), { "$it%" }, micGainButtons) {
            _actions.tryEmit(OverlayAction.SET_MIC_GAIN(it))
        })
        box.addView(makeChipRow("GAME GAIN", listOf(50, 100, 150), { "$it%" }, gameGainButtons) {
            _actions.tryEmit(OverlayAction.SET_GAME_GAIN(it))
        })
        val bitrateOpts = if (currentTelemetry.isUsbOrLan) listOf(15, 30, 45) else listOf(3, 6, 8)
        box.addView(makeChipRow("BITRATE", bitrateOpts, { "${it}M" }, bitrateButtons) {
            _actions.tryEmit(OverlayAction.SET_LIVE_BITRATE_MBPS(it))
        })
        box.addView(makeChipRow("CHAT OPACITY", listOf(35, 60, 85), { "$it%" }, opacityButtons) { pct ->
            chatStore.setOpacity(pct)
            chatConfig = chatConfig.copy(opacityPercent = pct)
            applyChatOpacity()
            updateButtonStates(currentTelemetry)
        })
        return box
    }

    private fun makeChipRow(
        title: String,
        values: List<Int>,
        labelFor: (Int) -> String,
        store: MutableMap<Int, TextView>,
        onPick: (Int) -> Unit
    ): LinearLayout {
        val wrapper = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, 0, 0, dp(6))
        }
        val label = TextView(this).apply {
            text = title
            setTextColor(COLOR_STONE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 9.5f)
            letterSpacing = 0.12f
            setPadding(0, 0, 0, dp(4))
        }
        wrapper.addView(label)

        val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        values.forEachIndexed { idx, v ->
            val btn = TextView(this).apply {
                text = labelFor(v)
                gravity = Gravity.CENTER
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
                setPadding(dp(2), dp(6), dp(2), dp(6))
                setOnClickListener { onPick(v) }
            }
            store[v] = btn
            addRowButton(row, btn, idx < values.lastIndex)
        }
        wrapper.addView(row)
        return wrapper
    }

    private fun toggleMoreDrawer() {
        showMore = !showMore
        moreContainer?.visibility = if (showMore) View.VISIBLE else View.GONE
        updateButtonStates(currentTelemetry)
    }

    private fun collapsePanel() {
        if (!isExpanded) return
        isExpanded = false
        showMore = false
        stopConfirmArmed = false
        mainHandler.removeCallbacks(resetStopConfirmRunnable)
        removeViewSafe(panelView)
        removeViewSafe(outsideScrimView)
        panelView = null
        panelParams = null
        outsideScrimView = null
        moreContainer = null
        panelStatsLine = null
        btnMic = null
        btnGameAudio = null
        btnClip = null
        btnPause = null
        btnStats = null
        btnChat = null
        btnLockChat = null
        btnMore = null
        btnStop = null
        micGainButtons.clear()
        gameGainButtons.clear()
        bitrateButtons.clear()
        opacityButtons.clear()
        bubbleView?.visibility = View.VISIBLE
    }

    // -------------------------------------------------------------------------
    // Floating Touch-Passthrough Live Chat (YouTube, Kick, Twitch)
    // -------------------------------------------------------------------------

    private fun toggleChatWindow() {
        if (chatVisible) {
            destroyChatWindow()
            updateButtonStates(currentTelemetry)
            return
        }
        chatConfig = chatStore.load()
        val url = chatConfig.activeUrl
        if (url == null) {
            Toast.makeText(this, "Set your YouTube, Kick, or Twitch chat in Livora Setup first", Toast.LENGTH_SHORT).show()
            return
        }
        chatLocked = chatConfig.locked
        if (chatConfig.platform == ChatPlatform.YOUTUBE) {
            val videoId = ChatOverlayConfig.extractYouTubeVideoId(chatConfig.youtubeInput)
            if (videoId == null) {
                Toast.makeText(this, "Enter a valid YouTube Video ID or live link in Setup", Toast.LENGTH_SHORT).show()
                return
            }
            attachNativeYouTubeChatWindow(videoId)
        } else {
            attachWebChatWindow(url)
        }
        updateButtonStates(currentTelemetry)
    }

    private fun toggleChatLock() {
        if (!chatVisible) {
            chatLocked = !chatLocked
            chatStore.setLocked(chatLocked)
            updateButtonStates(currentTelemetry)
            return
        }
        chatLocked = !chatLocked
        chatStore.setLocked(chatLocked)
        applyChatWindowFlags()
        updateButtonStates(currentTelemetry)
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun attachNativeYouTubeChatWindow(videoId: String) {
        val wm = windowManager ?: return
        destroyChatWindow()

        val root = createChatRootFrame()
        val scroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
        }
        val msgList = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(10), dp(28), dp(10), dp(10))
        }
        val statusTv = TextView(this).apply {
            text = "Connecting to YouTube chat..."
            setTextColor(COLOR_STONE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, chatConfig.fontSize.cssPx.toFloat() - 1f)
            setShadowLayer(3f, 0f, 1f, COLOR_BLACK)
            setPadding(0, dp(2), 0, dp(4))
        }
        msgList.addView(statusTv)
        scroll.addView(msgList)
        root.addView(scroll, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))

        val (header, resizeHandle) = addChatChrome(root, onReload = {
            ytChatJob?.cancel()
            msgList.removeAllViews()
            msgList.addView(statusTv)
            statusTv.visibility = View.VISIBLE
            statusTv.text = "Reconnecting..."
            startYouTubeChatLoop(videoId, scroll, msgList, statusTv)
        })

        val (cx, cy, cw, ch) = loadChatBounds()
        val params = WindowManager.LayoutParams(
            cw, ch, WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            buildChatFlags(chatLocked), PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            if (android.os.Build.VERSION.SDK_INT >= 28) {
                layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
            x = cx; y = cy
        }
        bindChatDragAndResize(wm, root, header, resizeHandle, params)

        runCatching {
            wm.addView(root, params)
            chatContainer = root
            chatHeader = header
            chatResizeHandle = resizeHandle
            chatScrollView = scroll
            chatMessagesLayout = msgList
            chatStatusText = statusTv
            chatParams = params
            chatVisible = true
            startYouTubeChatLoop(videoId, scroll, msgList, statusTv)
            Log.i(TAG, "[INFO] Native YouTube chat opened (videoId=$videoId, locked=$chatLocked)")
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to attach native YouTube chat: ${e.message}")
        }
    }

    private fun startYouTubeChatLoop(
        videoId: String,
        scroll: ScrollView,
        msgList: LinearLayout,
        statusTv: TextView
    ) {
        ytChatJob?.cancel()
        val client = YouTubeLiveChatClient(
            videoId = videoId,
            onStatus = { status ->
                mainHandler.post {
                    statusTv.text = status
                    statusTv.visibility = if (msgList.childCount <= 1 || status.contains("Private", ignoreCase = true) ||
                        status.contains("unavailable", ignoreCase = true) || status.contains("Could not", ignoreCase = true) ||
                        status.contains("Disconnected", ignoreCase = true) || status.contains("ended", ignoreCase = true)
                    ) {
                        View.VISIBLE
                    } else {
                        View.GONE
                    }
                }
            },
            onMessages = { messages ->
                mainHandler.post {
                    appendChatMessages(scroll, msgList, statusTv, messages)
                }
            }
        )
        ytChatJob = serviceScope.launch {
            client.run()
        }
    }

    private fun appendChatMessages(
        scroll: ScrollView,
        msgList: LinearLayout,
        statusTv: TextView,
        messages: List<LiveChatMessage>
    ) {
        if (messages.isEmpty()) return
        statusTv.visibility = View.GONE
        val textSp = chatConfig.fontSize.cssPx.toFloat()
        for (m in messages) {
            val row = TextView(this).apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, textSp)
                setTextColor(COLOR_MARBLE)
                setShadowLayer(4f, 0f, 1.5f, COLOR_BLACK)
                setPadding(0, dp(2), 0, dp(2))
                val prefix = buildString {
                    if (m.meta.isNotBlank()) append("[${m.meta}] ")
                    if (m.author.isNotBlank()) append("${m.author}: ")
                }
                val spanned = android.text.SpannableStringBuilder(prefix + m.text).apply {
                    if (prefix.isNotEmpty()) {
                        setSpan(
                            android.text.style.ForegroundColorSpan(COLOR_STONE),
                            0, prefix.length, android.text.Spannable.SPAN_EXCLUSIVE_EXCLUSIVE
                        )
                        setSpan(
                            android.text.style.StyleSpan(Typeface.BOLD),
                            0, prefix.length, android.text.Spannable.SPAN_EXCLUSIVE_EXCLUSIVE
                        )
                    }
                }
                text = spanned
            }
            msgList.addView(row)
        }
        // Keep last 60 chat rows to keep memory flat during multi-hour streams
        while (msgList.childCount > 61) {
            val child = msgList.getChildAt(1)
            msgList.removeView(child)
        }
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }

    private fun createChatRootFrame(): FrameLayout {
        return FrameLayout(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                setColor(chatBgColor())
                setStroke(dp(1), if (chatLocked) Color.TRANSPARENT else COLOR_STROKE)
                cornerRadius = dp(8).toFloat()
            }
        }
    }

    private fun addChatChrome(root: FrameLayout, onReload: () -> Unit): Pair<LinearLayout, View> {
        val header = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(0xD9000000.toInt())
            setPadding(dp(8), dp(4), dp(6), dp(4))
            visibility = if (chatLocked) View.GONE else View.VISIBLE
        }
        val title = TextView(this).apply {
            text = "${chatConfig.platform.label} Chat  (Drag)"
            setTextColor(COLOR_MARBLE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        val reloadBtn = TextView(this).apply {
            text = "Reload"
            setTextColor(COLOR_STONE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            setPadding(dp(8), dp(2), dp(8), dp(2))
            setOnClickListener { onReload() }
        }
        val closeBtn = TextView(this).apply {
            text = "Close"
            setTextColor(COLOR_MARBLE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
            setPadding(dp(6), dp(2), dp(2), dp(2))
            setOnClickListener {
                destroyChatWindow()
                updateButtonStates(currentTelemetry)
            }
        }
        header.addView(title)
        header.addView(reloadBtn)
        header.addView(closeBtn)
        root.addView(header, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.TOP))

        val resizeHandle = TextView(this).apply {
            text = "//"
            gravity = Gravity.CENTER
            setTextColor(COLOR_MARBLE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 10f)
            setBackgroundColor(0xCC000000.toInt())
            visibility = if (chatLocked) View.GONE else View.VISIBLE
        }
        root.addView(resizeHandle, FrameLayout.LayoutParams(dp(26), dp(22), Gravity.BOTTOM or Gravity.END))
        return header to resizeHandle
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun bindChatDragAndResize(
        wm: WindowManager,
        root: FrameLayout,
        header: LinearLayout,
        resizeHandle: View,
        params: WindowManager.LayoutParams
    ) {
        var dRawX = 0f; var dRawY = 0f; var dX = 0; var dY = 0
        header.setOnTouchListener { _, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> { dRawX = ev.rawX; dRawY = ev.rawY; dX = params.x; dY = params.y; true }
                MotionEvent.ACTION_MOVE -> {
                    val (sw, sh) = screenSize()
                    params.x = (dX + (ev.rawX - dRawX).toInt()).coerceIn(0, (sw - params.width).coerceAtLeast(0))
                    params.y = (dY + (ev.rawY - dRawY).toInt()).coerceIn(0, (sh - params.height).coerceAtLeast(0))
                    runCatching { wm.updateViewLayout(root, params) }
                    true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> { saveChatBounds(params.x, params.y, params.width, params.height); true }
                else -> false
            }
        }
        var rRawX = 0f; var rRawY = 0f; var rW = 0; var rH = 0
        resizeHandle.setOnTouchListener { _, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> { rRawX = ev.rawX; rRawY = ev.rawY; rW = params.width; rH = params.height; true }
                MotionEvent.ACTION_MOVE -> {
                    val (sw, sh) = screenSize()
                    params.width = (rW + (ev.rawX - rRawX).toInt()).coerceIn(dp(180), (sw - params.x).coerceAtLeast(dp(180)))
                    params.height = (rH + (ev.rawY - rRawY).toInt()).coerceIn(dp(120), (sh - params.y).coerceAtLeast(dp(120)))
                    runCatching { wm.updateViewLayout(root, params) }
                    true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> { saveChatBounds(params.x, params.y, params.width, params.height); true }
                else -> false
            }
        }
    }

    @SuppressLint("SetJavaScriptEnabled", "ClickableViewAccessibility")
    private fun attachWebChatWindow(url: String) {
        val wm = windowManager ?: return
        destroyChatWindow()

        val root = createChatRootFrame()
        val webView = WebView(this).apply {
            setBackgroundColor(Color.TRANSPARENT)
            isVerticalScrollBarEnabled = false
            isHorizontalScrollBarEnabled = false
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                allowFileAccess = false
                allowContentAccess = false
                @Suppress("DEPRECATION")
                allowFileAccessFromFileURLs = false
                @Suppress("DEPRECATION")
                allowUniversalAccessFromFileURLs = false
                setSupportMultipleWindows(false)
                javaScriptCanOpenWindowsAutomatically = false
                mediaPlaybackRequiresUserGesture = true
                cacheMode = WebSettings.LOAD_DEFAULT
                textZoom = 100
                // Use desktop Chrome UA so Kick/Twitch popouts never hit mobile WebView blocks.
                userAgentString = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
            }
            webChromeClient = object : WebChromeClient() {
                override fun onPermissionRequest(request: android.webkit.PermissionRequest?) {
                    request?.deny()
                }

                override fun onGeolocationPermissionsShowPrompt(
                    origin: String?,
                    callback: android.webkit.GeolocationPermissions.Callback?
                ) {
                    callback?.invoke(origin.orEmpty(), false, false)
                }
            }
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(
                    view: WebView?,
                    request: android.webkit.WebResourceRequest?
                ): Boolean {
                    val uri = request?.url ?: return true
                    val scheme = uri.scheme?.lowercase() ?: return true
                    val host = uri.host?.lowercase() ?: return true
                    val allowed = scheme == "https" && (
                        host == "youtube.com" || host.endsWith(".youtube.com") || host == "youtu.be" ||
                            host == "kick.com" || host.endsWith(".kick.com") ||
                            host == "twitch.tv" || host.endsWith(".twitch.tv")
                        )
                    if (!allowed) {
                        Log.w(TAG, "[WARN] Blocked chat navigation outside allowlist: $scheme://$host")
                    }
                    return !allowed
                }

                override fun onPageFinished(view: WebView?, loadedUrl: String?) {
                    injectOledChatCss(view)
                    cssRetryRunnable?.let { mainHandler.removeCallbacks(it) }
                    val r = Runnable {
                        if (chatWebView === view) injectOledChatCss(view)
                    }
                    cssRetryRunnable = r
                    mainHandler.postDelayed(r, 1600L)
                }

                override fun onRenderProcessGone(
                    view: WebView?,
                    detail: android.webkit.RenderProcessGoneDetail?
                ): Boolean {
                    Log.w(TAG, "[WARN] Chat WebView renderer exited; closing chat overlay cleanly")
                    mainHandler.post {
                        destroyChatWindow()
                        updateButtonStates(currentTelemetry)
                    }
                    return true
                }
            }
            loadUrl(url)
        }
        root.addView(webView, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        val (header, resizeHandle) = addChatChrome(root) { webView.reload() }

        val (cx, cy, cw, ch) = loadChatBounds()
        val params = WindowManager.LayoutParams(
            cw, ch, WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            buildChatFlags(chatLocked), PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            if (android.os.Build.VERSION.SDK_INT >= 28) {
                layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
            x = cx; y = cy
        }
        bindChatDragAndResize(wm, root, header, resizeHandle, params)

        runCatching {
            wm.addView(root, params)
            chatContainer = root
            chatHeader = header
            chatResizeHandle = resizeHandle
            chatWebView = webView
            chatParams = params
            chatVisible = true
            Log.i(TAG, "[INFO] Web chat overlay opened (${chatConfig.platform.id}, locked=$chatLocked)")
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to attach chat overlay: ${e.message}")
            runCatching { webView.destroy() }
        }
    }

    private fun injectOledChatCss(webView: WebView?) {
        webView ?: return
        val css = ChatOverlayConfig.buildOledCss(chatConfig.platform, chatConfig.fontSize)
        val escaped = JSONObject.quote(css)
        val js = """
            (function(){
                var id='livora-oled-css';
                var el=document.getElementById(id);
                if(!el){ el=document.createElement('style'); el.id=id; document.head.appendChild(el); }
                el.textContent=$escaped;
            })();
        """.trimIndent()
        runCatching { webView.evaluateJavascript(js, null) }
    }

    private fun applyChatOpacity() {
        chatContainer?.background = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            setColor(chatBgColor())
            setStroke(dp(1), if (chatLocked) Color.TRANSPARENT else COLOR_STROKE)
            cornerRadius = dp(8).toFloat()
        }
    }

    private fun applyChatWindowFlags() {
        val cv = chatContainer ?: return
        val cp = chatParams ?: return
        cp.flags = buildChatFlags(chatLocked)
        chatHeader?.visibility = if (chatLocked) View.GONE else View.VISIBLE
        chatResizeHandle?.visibility = if (chatLocked) View.GONE else View.VISIBLE
        applyChatOpacity()
        runCatching { windowManager?.updateViewLayout(cv, cp) }
    }

    private fun buildChatFlags(locked: Boolean): Int {
        var flags = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
        if (locked) {
            flags = flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        }
        return flags
    }

    private fun chatBgColor(): Int {
        val alpha = ((chatConfig.opacityPercent.coerceIn(25, 95) / 100f) * 255).toInt().coerceIn(40, 242)
        return Color.argb(alpha, 0, 0, 0)
    }

    private fun destroyChatWindow() {
        chatVisible = false
        cssRetryRunnable?.let { mainHandler.removeCallbacks(it) }
        cssRetryRunnable = null
        ytChatJob?.cancel()
        ytChatJob = null
        val container = chatContainer
        val wv = chatWebView
        chatContainer = null
        chatHeader = null
        chatResizeHandle = null
        chatWebView = null
        chatScrollView = null
        chatMessagesLayout = null
        chatStatusText = null
        chatParams = null
        // Always detach from WindowManager & parent BEFORE calling WebView.destroy()!
        removeViewSafe(container)
        if (wv != null) {
            runCatching { container?.removeView(wv) }
            runCatching { wv.stopLoading() }
            runCatching { wv.loadUrl("about:blank") }
            runCatching { wv.destroy() }
        }
    }

    // -------------------------------------------------------------------------
    // Touch-passthrough Stats strip
    // -------------------------------------------------------------------------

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

    // -------------------------------------------------------------------------
    // Helpers & UI updates
    // -------------------------------------------------------------------------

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
            maxLines = 1
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            setTypeface(null, Typeface.BOLD)
            setPadding(dp(4), dp(11), dp(4), dp(11))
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
            cornerRadius = dp(7).toFloat()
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
        styleButton(btnGameAudio, if (data.gameMuted) "Audio off" else "Game Audio", data.gameMuted)
        styleButton(btnClip, "Clip", false)
        styleButton(btnPause, if (data.paused) "Resume" else "Pause", data.paused)
        styleButton(btnStats, if (showStats) "Stats on" else "Stats", showStats)
        styleButton(btnChat, if (chatVisible) "Chat on" else "Chat", chatVisible)
        styleButton(btnLockChat, if (chatLocked) "Chat Lock" else "Chat Move", !chatLocked && chatVisible)
        styleButton(btnMore, if (showMore) "Less" else "More", showMore)
        styleButton(btnStop, if (stopConfirmArmed) "Confirm" else "Stop", stopConfirmArmed)

        micGainButtons.forEach { (v, b) -> styleButton(b, "$v%", data.micGainPercent == v) }
        gameGainButtons.forEach { (v, b) -> styleButton(b, "$v%", data.gameGainPercent == v) }
        bitrateButtons.forEach { (v, b) -> styleButton(b, "${v}M", data.targetBitrateMbps == v) }
        opacityButtons.forEach { (v, b) -> styleButton(b, "$v%", chatConfig.opacityPercent == v) }
    }

    private fun formatTelemetryLine(data: OverlayTelemetry): String {
        val uptimeSec = if (data.sessionStartMs > 0L) {
            ((System.currentTimeMillis() - data.sessionStartMs) / 1000L).coerceAtLeast(0L)
        } else {
            0L
        }
        val mm = uptimeSec / 60L
        val ss = uptimeSec % 60L
        val timeStr = if (mm >= 60) {
            "%d:%02d:%02d".format(mm / 60, mm % 60, ss)
        } else {
            "%02d:%02d".format(mm, ss)
        }
        val parts = mutableListOf<String>()
        parts += if (data.paused) "PAUSED" else timeStr
        if (data.micBlocked) parts += "MIC BLOCKED"
        if (data.bitrateKbps > 0L) parts += "%.1fM".format(data.bitrateKbps / 1000f)
        if (data.fps > 0) parts += "${data.fps}f"
        data.batteryTempC?.let { parts += "%.0fC".format(it) }
        return parts.joinToString(" · ")
    }

    private fun isLandscape(): Boolean {
        return resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
    }

    private fun loadAnchorPosition(viewW: Int, viewH: Int): Pair<Int, Int> {
        val p = if (isLandscape()) "land" else "port"
        val (sw, sh) = screenSize()
        val defaultX = (sw - viewW - dp(12)).coerceAtLeast(dp(4))
        val defaultY = (sh * 0.30f).toInt()
        val xPos = prefs.getInt("${p}_free_x", defaultX).coerceIn(dp(4), (sw - viewW - dp(4)).coerceAtLeast(dp(4)))
        val yPos = prefs.getInt("${p}_free_y", defaultY).coerceIn(dp(12), (sh - viewH - dp(12)).coerceAtLeast(dp(12)))
        return xPos to yPos
    }

    private fun saveAnchorPosition(xPos: Int, yPos: Int) {
        val p = if (isLandscape()) "land" else "port"
        prefs.edit().putInt("${p}_free_x", xPos).putInt("${p}_free_y", yPos).apply()
    }

    private data class RectBounds(val x: Int, val y: Int, val w: Int, val h: Int)

    private fun loadChatBounds(): RectBounds {
        val p = if (isLandscape()) "chat_land" else "chat_port"
        val (sw, sh) = screenSize()
        val defW = if (isLandscape()) (sw * 0.28f).toInt().coerceIn(dp(200), dp(300)) else (sw * 0.62f).toInt().coerceIn(dp(200), dp(320))
        val defH = if (isLandscape()) (sh * 0.48f).toInt().coerceIn(dp(150), dp(260)) else (sh * 0.28f).toInt().coerceIn(dp(160), dp(280))
        val defX = dp(12)
        val defY = if (isLandscape()) (sh - defH - dp(24)).coerceAtLeast(dp(24)) else (sh * 0.56f).toInt()
        val w = prefs.getInt("${p}_w", defW).coerceIn(dp(180), sw.coerceAtLeast(dp(180)))
        val h = prefs.getInt("${p}_h", defH).coerceIn(dp(120), sh.coerceAtLeast(dp(120)))
        val x = prefs.getInt("${p}_x", defX).coerceIn(0, (sw - w).coerceAtLeast(0))
        val y = prefs.getInt("${p}_y", defY).coerceIn(0, (sh - h).coerceAtLeast(0))
        return RectBounds(x, y, w, h)
    }

    private fun saveChatBounds(x: Int, y: Int, w: Int, h: Int) {
        val p = if (isLandscape()) "chat_land" else "chat_port"
        prefs.edit()
            .putInt("${p}_x", x)
            .putInt("${p}_y", y)
            .putInt("${p}_w", w)
            .putInt("${p}_h", h)
            .apply()
    }

    private fun screenSize(): Pair<Int, Int> {
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            val bounds = windowManager?.currentWindowMetrics?.bounds
            if (bounds != null && bounds.width() > 0 && bounds.height() > 0) {
                return bounds.width() to bounds.height()
            }
        }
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
        const val ACTION_REFRESH_CHAT = "dev.livora.overlay.REFRESH_CHAT"

        private val _actions = MutableSharedFlow<OverlayAction>(extraBufferCapacity = 12)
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

        fun refreshChatIntent(context: Context): Intent {
            return Intent(context, OverlayControllerService::class.java).apply {
                action = ACTION_REFRESH_CHAT
            }
        }
    }
}
