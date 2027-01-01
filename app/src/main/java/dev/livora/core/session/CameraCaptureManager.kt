package dev.livora.core.session

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CameraMetadata
import android.hardware.camera2.CaptureRequest
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.view.Surface
import androidx.core.content.ContextCompat

private const val TAG = "[LivoraCamera2]"

data class CameraCapabilitiesInfo(
    val hasFront: Boolean,
    val hasBack: Boolean,
    val activeFacing: String,
    val minZoom: Float,
    val maxZoom: Float,
    val evMin: Int,
    val evMax: Int,
    val hasTorch: Boolean
)

/**
 * Manages Android Camera2 capture straight into the GPU compositor Surface
 * (zero CPU frame copies -- identical pipeline to [ScreenCaptureManager]).
 *
 * Exposes live PC-driven controls: flip front/back, zoom ratio, exposure
 * compensation (EV steps), torch toggle, and tap/trigger autofocus.
 */
class CameraCaptureManager(private val context: Context) {

    private val cameraManager = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var requestBuilder: CaptureRequest.Builder? = null
    private var targetSurface: Surface? = null
    private var bgThread: HandlerThread? = null
    private var bgHandler: Handler? = null
    @Volatile private var openGeneration: Long = 0L

    private var activeFacing: Int = CameraCharacteristics.LENS_FACING_FRONT
    private var currentZoom: Float = 1.0f
    private var currentEv: Int = 0
    private var torchEnabled: Boolean = false
    private var activeCharacteristics: CameraCharacteristics? = null

    fun hasPermission(): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED

    fun probeCapabilities(): CameraCapabilitiesInfo {
        var hasFront = false
        var hasBack = false
        val ids = runCatching { cameraManager.cameraIdList }.getOrDefault(emptyArray())
        for (id in ids) {
            val chars = runCatching { cameraManager.getCameraCharacteristics(id) }.getOrNull() ?: continue
            when (chars.get(CameraCharacteristics.LENS_FACING)) {
                CameraCharacteristics.LENS_FACING_FRONT -> hasFront = true
                CameraCharacteristics.LENS_FACING_BACK -> hasBack = true
            }
        }
        val chars = activeCharacteristics ?: findCameraId(activeFacing)?.let {
            runCatching { cameraManager.getCameraCharacteristics(it) }.getOrNull()
        }
        val minZoom = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            chars?.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE)?.lower ?: 1.0f
        } else 1.0f
        val maxZoom = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            chars?.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE)?.upper ?: 1.0f
        } else {
            chars?.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1.0f
        }
        val evRange = chars?.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_RANGE)
        val hasTorch = chars?.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true

        return CameraCapabilitiesInfo(
            hasFront = hasFront,
            hasBack = hasBack,
            activeFacing = if (activeFacing == CameraCharacteristics.LENS_FACING_FRONT) "front" else "back",
            minZoom = minZoom,
            maxZoom = maxZoom.coerceAtLeast(1.0f),
            evMin = evRange?.lower ?: 0,
            evMax = evRange?.upper ?: 0,
            hasTorch = hasTorch
        )
    }

    @SuppressLint("MissingPermission")
    fun start(outputSurface: Surface, preferFront: Boolean = true): Boolean {
        if (!hasPermission()) {
            Log.w(TAG, "[WARN] CAMERA permission not granted")
            return false
        }
        targetSurface = outputSurface
        activeFacing = if (preferFront) {
            CameraCharacteristics.LENS_FACING_FRONT
        } else {
            CameraCharacteristics.LENS_FACING_BACK
        }
        ensureThread()
        openSelectedCamera()
        return true
    }

    fun setFacing(facing: String) {
        val next = if (facing.equals("back", ignoreCase = true)) {
            CameraCharacteristics.LENS_FACING_BACK
        } else {
            CameraCharacteristics.LENS_FACING_FRONT
        }
        if (next == activeFacing && cameraDevice != null) return
        activeFacing = next
        if (targetSurface != null) {
            closeSessionAndDevice()
            openSelectedCamera()
        }
    }

    fun setZoom(zoomRatio: Float) {
        val caps = probeCapabilities()
        currentZoom = zoomRatio.coerceIn(caps.minZoom, caps.maxZoom)
        applyControlParameters()
    }

    fun setExposureComp(evSteps: Int) {
        val caps = probeCapabilities()
        currentEv = evSteps.coerceIn(caps.evMin, caps.evMax)
        applyControlParameters()
    }

    fun setTorch(enabled: Boolean) {
        torchEnabled = enabled
        applyControlParameters()
    }

    fun triggerAutofocus() {
        val session = captureSession ?: return
        val builder = requestBuilder ?: return
        val handler = bgHandler ?: return
        runCatching {
            builder.set(CaptureRequest.CONTROL_AF_TRIGGER, CameraMetadata.CONTROL_AF_TRIGGER_START)
            session.capture(builder.build(), null, handler)
            builder.set(CaptureRequest.CONTROL_AF_TRIGGER, CameraMetadata.CONTROL_AF_TRIGGER_IDLE)
            session.setRepeatingRequest(builder.build(), null, handler)
            Log.i(TAG, "[INFO] Autofocus triggered")
        }.onFailure {
            Log.w(TAG, "[WARN] Autofocus trigger failed: ${it.message}")
        }
    }

    fun stop() {
        openGeneration++
        closeSessionAndDevice()
        bgThread?.quitSafely()
        bgThread = null
        bgHandler = null
        targetSurface = null
        Log.i(TAG, "[INFO] Camera2 capture stopped")
    }

    private fun ensureThread() {
        if (bgThread == null) {
            bgThread = HandlerThread("LivoraCamera2").apply { start() }
            bgHandler = Handler(bgThread!!.looper)
        }
    }

    private fun findCameraId(lensFacing: Int): String? {
        val ids = runCatching { cameraManager.cameraIdList }.getOrDefault(emptyArray())
        for (id in ids) {
            val chars = runCatching { cameraManager.getCameraCharacteristics(id) }.getOrNull() ?: continue
            if (chars.get(CameraCharacteristics.LENS_FACING) == lensFacing) {
                return id
            }
        }
        return ids.firstOrNull()
    }

    @SuppressLint("MissingPermission")
    private fun openSelectedCamera() {
        val id = findCameraId(activeFacing) ?: run {
            Log.e(TAG, "[FAIL] No cameras available on device")
            return
        }
        activeCharacteristics = runCatching { cameraManager.getCameraCharacteristics(id) }.getOrNull()
        val handler = bgHandler ?: return
        val gen = ++openGeneration
        runCatching {
            cameraManager.openCamera(
                id,
                object : CameraDevice.StateCallback() {
                    override fun onOpened(camera: CameraDevice) {
                        if (gen != openGeneration || targetSurface == null) {
                            camera.close()
                            return
                        }
                        cameraDevice = camera
                        createSession(camera, gen)
                    }
                    override fun onDisconnected(camera: CameraDevice) {
                        camera.close()
                        if (cameraDevice === camera) cameraDevice = null
                    }
                    override fun onError(camera: CameraDevice, error: Int) {
                        Log.e(TAG, "[FAIL] CameraDevice error=$error")
                        camera.close()
                        if (cameraDevice === camera) cameraDevice = null
                    }
                },
                handler
            )
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to open camera $id: ${e.message}")
        }
    }

    @Suppress("DEPRECATION")
    private fun createSession(camera: CameraDevice, gen: Long) {
        val surface = targetSurface ?: return
        val handler = bgHandler ?: return
        val builder = runCatching {
            camera.createCaptureRequest(CameraDevice.TEMPLATE_RECORD).apply {
                addTarget(surface)
                set(CaptureRequest.CONTROL_MODE, CameraMetadata.CONTROL_MODE_AUTO)
                set(CaptureRequest.CONTROL_AF_MODE, CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
                set(CaptureRequest.CONTROL_AE_MODE, CameraMetadata.CONTROL_AE_MODE_ON)
            }
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to build capture request: ${e.message}")
        }.getOrNull() ?: return
        requestBuilder = builder

        runCatching {
            camera.createCaptureSession(
                listOf(surface),
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        if (gen != openGeneration || targetSurface == null) {
                            runCatching { session.close() }
                            return
                        }
                        captureSession = session
                        applyControlParameters()
                        Log.i(TAG, "[INFO] Camera2 session active (facing=$activeFacing)")
                    }
                    override fun onConfigureFailed(session: CameraCaptureSession) {
                        Log.e(TAG, "[FAIL] Camera2 session configuration failed")
                    }
                },
                handler
            )
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] Failed to create camera session: ${e.message}")
        }
    }

    private fun applyControlParameters() {
        val session = captureSession ?: return
        val builder = requestBuilder ?: return
        val handler = bgHandler ?: return
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.set(CaptureRequest.CONTROL_ZOOM_RATIO, currentZoom)
            }
            builder.set(CaptureRequest.CONTROL_AE_EXPOSURE_COMPENSATION, currentEv)
            if (activeCharacteristics?.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true) {
                builder.set(
                    CaptureRequest.FLASH_MODE,
                    if (torchEnabled) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF
                )
            }
            session.setRepeatingRequest(builder.build(), null, handler)
        }.onFailure {
            Log.w(TAG, "[WARN] Failed applying camera controls: ${it.message}")
        }
    }

    private fun closeSessionAndDevice() {
        runCatching { captureSession?.close() }
        captureSession = null
        requestBuilder = null
        runCatching { cameraDevice?.close() }
        cameraDevice = null
    }
}
