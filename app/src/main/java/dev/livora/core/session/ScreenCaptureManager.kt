package dev.livora.core.session

import android.content.Context
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.projection.MediaProjection
import android.util.Log
import android.view.Surface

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
    private var currentDpi: Int = context.resources.displayMetrics.densityDpi

    /**
     * Start screen capture.
     */
    fun start(
        projection: MediaProjection,
        outputSurface: Surface,
        width: Int,
        height: Int,
        dpi: Int = context.resources.displayMetrics.densityDpi,
        onExternalStop: (() -> Unit)? = null
    ) {
        mediaProjection = projection
        currentDpi = dpi

        projection.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() {
                Log.w(TAG, "[WARN] MediaProjection stopped externally")
                stop()
                onExternalStop?.invoke()
            }
        }, null)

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
            null
        )
        Log.i(TAG, "[INFO] Screen capture started (${width}x${height} @ ${dpi}dpi)")
    }

    /**
     * Live resize of VirtualDisplay + output Surface during phone rotation (portrait <-> landscape).
     * Reuses the active MediaProjection token with zero user re-prompt.
     */
    fun resize(width: Int, height: Int, newSurface: Surface, dpi: Int = currentDpi) {
        val vd = virtualDisplay ?: return
        currentDpi = dpi
        runCatching {
            vd.surface = newSurface
            vd.resize(width, height, dpi)
            Log.i(TAG, "[INFO] VirtualDisplay resized live to ${width}x${height} @ ${dpi}dpi")
        }.onFailure { e ->
            Log.w(TAG, "[WARN] VirtualDisplay resize failed: ${e.message}")
        }
    }

    fun stop() {
        virtualDisplay?.release()
        virtualDisplay = null
        mediaProjection?.stop()
        mediaProjection = null
        Log.i(TAG, "[INFO] Screen capture stopped")
    }
}
