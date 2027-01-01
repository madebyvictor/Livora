package dev.livora.core.pipeline.impl

import android.graphics.SurfaceTexture
import android.opengl.GLES20
import android.util.Log
import android.view.Surface
import dev.livora.core.pipeline.GpuCompositor
import dev.livora.core.pipeline.OverlayConfig

private const val TAG = "[LivoraCompositor]"

/**
 * OpenGL ES implementation of [GpuCompositor].
 *
 * Architecture:
 *   - Maintains an EGL context bound to the encoder's input surface.
 *   - Screen frames arrive via a [SurfaceTexture] linked to the VirtualDisplay.
 *   - [renderFrame] is called at the target fps by the encoding loop on the GL thread.
 *   - All blending happens on the GPU — no CPU frame copy.
 *
 * Overlays (Phase 3 extension point — placeholders wired in but not rendered until
 * overlay configs are provided).
 */
class OpenGLCompositorImpl : GpuCompositor {

    private val eglCore = EglCore()
    private var encoderSurface: android.opengl.EGLSurface? = null
    private val screenRenderer = ScreenTextureRenderer()
    private val pauseSlateRenderer = PauseSlateRenderer()
    private var screenSurfaceTexture: SurfaceTexture? = null
    private var _screenInputSurface: Surface? = null

    private var width = 0
    private var height = 0
    private var initialized = false
    private var lastFrameTimestampNs = 0L

    /** When true, outputs a clean pure-black privacy frame while keeping encoder PTS advancing. */
    @Volatile var paused: Boolean = false

    // Overlay configs keyed by id — Phase 3 renders these as additional GL passes
    private val overlayConfigs = mutableMapOf<String, OverlayConfig>()
    private var facecamTextureId: Int? = null

    override fun initialize(encoderInputSurface: Surface) {
        eglCore.init()
        encoderSurface = eglCore.createWindowSurface(encoderInputSurface)
        eglCore.makeCurrent(encoderSurface!!)
        Log.i(TAG, "[INFO] EGL context bound to encoder surface")
    }

    /**
     * Must be called after [initialize] and before [renderFrame].
     * Sets the output resolution so the SurfaceTexture buffer is sized correctly.
     */
    fun setOutputSize(w: Int, h: Int) {
        require(!initialized) { "Cannot resize after compositor is initialized" }
        width = w
        height = h
        GLES20.glViewport(0, 0, w, h)
        screenSurfaceTexture = screenRenderer.setup(w, h)
        _screenInputSurface = Surface(screenSurfaceTexture)
        initialized = true
        Log.i(TAG, "[INFO] Compositor output set to ${w}x${h}")
    }

    override fun screenInputSurface(): Surface {
        return _screenInputSurface
            ?: throw IllegalStateException("Call setOutputSize() before screenInputSurface()")
    }

    override fun setFacecamTexture(textureId: Int?) {
        facecamTextureId = textureId
        // Phase 3: blend facecam as a PiP layer on top of screen
    }

    override fun setOverlay(id: String, config: OverlayConfig?) {
        if (config == null) overlayConfigs.remove(id)
        else overlayConfigs[id] = config
        // Phase 3: re-upload overlay texture
    }

    override fun renderFrame() {
        if (!initialized || encoderSurface == null) return
        eglCore.makeCurrent(encoderSurface!!)

        if (paused) {
            pauseSlateRenderer.draw(width, height)
        } else {
            // Draw screen frame (OES blit)
            screenRenderer.draw()
        }

        // Phase 3: draw facecam PiP here (separate GL pass)
        // Phase 3: draw overlay layers here (text, alerts, counters)

        // Stamp strictly increasing monotonic PTS (never duplicate or 0 on MediaTek/QTI encoders)
        val rawTs = screenRenderer.getTimestamp()
        val ptsNs = if (rawTs > lastFrameTimestampNs) {
            rawTs
        } else {
            val now = System.nanoTime()
            if (now > lastFrameTimestampNs) now else lastFrameTimestampNs + 1_000_000L
        }
        lastFrameTimestampNs = ptsNs
        eglCore.setPresentationTime(encoderSurface!!, ptsNs)

        // Present to encoder input surface
        eglCore.swapBuffers(encoderSurface!!)
    }

    override fun release() {
        pauseSlateRenderer.release()
        screenRenderer.release()
        _screenInputSurface?.release()
        _screenInputSurface = null
        screenSurfaceTexture = null
        encoderSurface?.let { eglCore.releaseSurface(it) }
        encoderSurface = null
        eglCore.release()
        initialized = false
        Log.i(TAG, "[INFO] OpenGL compositor released")
    }
}
