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

    /**
     * Start screen capture.
     *
     * @param projection Granted [MediaProjection] from the permission result callback.
     * @param outputSurface The compositor's screen input surface — [GpuCompositor.screenInputSurface].
     * @param width Output width in pixels.
     * @param height Output height in pixels.
     * @param dpi Screen density in dpi.
     */
    fun start(
        projection: MediaProjection,
        outputSurface: Surface,
        width: Int,
        height: Int,
        dpi: Int = context.resources.displayMetrics.densityDpi
    ) {
        mediaProjection = projection

        // Register a callback so we're notified if the projection is revoked
        // (e.g. user dismisses the notification, or another app steals projection)
        projection.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() {
                Log.w(TAG, "[WARN] MediaProjection stopped externally")
                stop()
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

    fun stop() {
        virtualDisplay?.release()
        virtualDisplay = null
        mediaProjection?.stop()
        mediaProjection = null
        Log.i(TAG, "[INFO] Screen capture stopped")
    }
}
