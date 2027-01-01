package dev.livora.core.session

import android.content.Context
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.projection.MediaProjection
import android.os.Handler
import android.util.Log
import android.view.Surface
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "[LivoraScreenCapture]"

/**
 * Manages the MediaProjection VirtualDisplay lifecycle.
 *
 * Architecture note (spec §5 — self-capture problem):
 *   We use [DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR] here for Phase 1.
 *   The Game Mode overlay controller ([OverlayControllerService]) must render on
 *   a SEPARATE surface that is NOT the display being mirrored — otherwise the
 *   controller UI will appear baked into the stream.
 *
 *   The proper fix (Phase 3 spike required):
 *     Use a PRIVATE VirtualDisplay with a dedicated Presentation instead of mirroring
 *     the real display. This keeps the controller off the captured surface entirely.
 *     Until that spike is done, the overlay controller renders on SYSTEM_ALERT_WINDOW
 *     and appears in the stream — this is documented and known.
 */
class ScreenCaptureManager(private val context: Context) {

    private var virtualDisplay: VirtualDisplay? = null
    private var mediaProjection: MediaProjection? = null
    private var projectionCallback: MediaProjection.Callback? = null
    private val stopping = AtomicBoolean(false)
    private var currentDpi: Int = context.resources.displayMetrics.densityDpi

    /**
     * Start screen capture (supports both Entire Screen and Android 14/15 Single-App capture).
     */
    fun start(
        projection: MediaProjection,
        outputSurface: Surface,
        width: Int,
        height: Int,
        dpi: Int = context.resources.displayMetrics.densityDpi,
        callbackHandler: Handler? = null,
        onContentResize: ((width: Int, height: Int) -> Unit)? = null,
        onContentVisibilityChanged: ((isVisible: Boolean) -> Unit)? = null,
        onExternalStop: (() -> Unit)? = null
    ) {
        stopping.set(false)
        mediaProjection = projection
        currentDpi = dpi

        val cb = object : MediaProjection.Callback() {
            override fun onStop() {
                if (stopping.get()) return
                Log.w(TAG, "[WARN] MediaProjection stopped externally")
                stop()
                onExternalStop?.invoke()
            }

            override fun onCapturedContentResize(width: Int, height: Int) {
                Log.i(TAG, "[INFO] Captured content resized: ${width}x${height}")
                if (width > 0 && height > 0) {
                    onContentResize?.invoke(width, height)
                }
            }

            override fun onCapturedContentVisibilityChanged(isVisible: Boolean) {
                Log.i(TAG, "[INFO] Captured content visibility changed: isVisible=$isVisible")
                onContentVisibilityChanged?.invoke(isVisible)
            }
        }
        projectionCallback = cb
        projection.registerCallback(cb, callbackHandler)

        virtualDisplay = projection.createVirtualDisplay(
            "livora_capture",
            width,
            height,
            dpi,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
            outputSurface,
            object : VirtualDisplay.Callback() {
                override fun onPaused() { Log.i(TAG, "[INFO] VirtualDisplay paused") }
                override fun onResumed() { Log.i(TAG, "[INFO] VirtualDisplay resumed") }
                override fun onStopped() { Log.i(TAG, "[INFO] VirtualDisplay stopped") }
            },
            callbackHandler
        )
        Log.i(TAG, "[INFO] Screen capture started (${width}x${height} @ ${dpi}dpi)")
    }

    /**
     * Live resize of VirtualDisplay + output Surface during phone rotation (portrait <-> landscape)
     * or Android 14/15 single-app window resize. Reuses the active MediaProjection token.
     */
    fun resize(width: Int, height: Int, newSurface: Surface, dpi: Int = currentDpi) {
        val vd = virtualDisplay ?: return
        currentDpi = dpi
        runCatching {
            // Detach old surface before resizing so MediaTek/QTI encoders never receive a stale-sized frame.
            vd.surface = null
            vd.resize(width, height, dpi)
            vd.surface = newSurface
            Log.i(TAG, "[INFO] VirtualDisplay resized live to ${width}x${height} @ ${dpi}dpi")
        }.onFailure { e ->
            Log.w(TAG, "[WARN] VirtualDisplay resize failed: ${e.message}")
            runCatching { vd.surface = newSurface }
        }
    }

    fun stop() {
        if (!stopping.compareAndSet(false, true)) return
        val proj = mediaProjection
        val cb = projectionCallback
        projectionCallback = null
        mediaProjection = null
        runCatching { virtualDisplay?.release() }
        virtualDisplay = null
        if (proj != null && cb != null) {
            runCatching { proj.unregisterCallback(cb) }
        }
        runCatching { proj?.stop() }
        Log.i(TAG, "[INFO] Screen capture stopped")
    }
}
