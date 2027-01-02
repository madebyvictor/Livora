package dev.livora.core.thermal

import android.os.Build
import android.os.PowerManager
import android.util.Log
import dev.livora.core.session.ThermalMode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

private const val TAG = "[LivoraThermal]"

/**
 * Current active degradation step the app has applied.
 *
 * The app walks *down* this ladder automatically as thermal or battery
 * pressure increases. It never silently terminates the stream — the
 * bottom of the ladder prompts the user instead.
 */
enum class DegradationStep {
    /** All features enabled. Normal operation. */
    NONE,

    /** Signals the session to reduce non-essential thermal load. */
    OVERLAYS_REDUCED,

    /** Bitrate dropped by [ThermalGovernor.BITRATE_REDUCTION_FACTOR] (Balanced) or [ThermalGovernor.COOL_BITRATE_REDUCTION_FACTOR] (Cool). */
    BITRATE_REDUCED,

    /** High thermal pressure in Cool mode: signals warning and reduced bitrate. */
    FPS_CAPPED_30,

    /**
     * Thermal pressure is at maximum. Cannot safely degrade further
     * automatically -- surfaces a warning banner for the user.
     */
    USER_ACTION_REQUIRED
}

/**
 * Actively monitors thermal and battery state during a live session and
 * applies the degradation ladder defined in the v2 architecture spec.
 *
 * This is NOT passive monitoring — it takes action.
 *
 * API 30+ uses [PowerManager.getThermalHeadroom]; below 30, it uses
 * [PowerManager.currentThermalStatus] (API 29) or falls back to a noop
 * implementation. All version checks are guarded at runtime.
 */
class ThermalGovernor(
    private val powerManager: PowerManager,
    private val listener: DegradationListener,
    private val mode: ThermalMode = ThermalMode.BALANCED
) {
    companion object {
        private const val POLL_INTERVAL_MS = 10_000L

        // Android API 30+ `getThermalHeadroom()` scale:
        //   0.0 = cool, ~0.8 = warm, 1.0 = throttling threshold, >1.0 = actively throttling.
        private const val BALANCED_OVERLAY_AT = 0.90f
        private const val BALANCED_BITRATE_AT = 0.98f
        private const val BALANCED_CRITICAL_AT = 1.10f

        private const val COOL_OVERLAY_AT = 0.80f
        private const val COOL_BITRATE_AT = 0.90f
        private const val COOL_FPS_CAP_AT = 1.02f
        private const val COOL_CRITICAL_AT = 1.10f

        private const val MAX_WARN_AT = 1.05f
        private const val RECOVERY_HYSTERESIS = 0.05f

        const val BITRATE_REDUCTION_FACTOR = 0.72f
        const val COOL_BITRATE_REDUCTION_FACTOR = 0.60f

        fun bitrateFactorFor(mode: ThermalMode): Float = when (mode) {
            ThermalMode.MAX_PERFORMANCE -> 1.0f
            ThermalMode.BALANCED -> BITRATE_REDUCTION_FACTOR
            ThermalMode.COOL_STREAM -> COOL_BITRATE_REDUCTION_FACTOR
        }
    }

    private val scope = CoroutineScope(Dispatchers.Default + SupervisorJob())
    private var pollJob: Job? = null
    private var coolTicks: Int = 0

    private val _currentStep = MutableStateFlow(DegradationStep.NONE)
    val currentStep: StateFlow<DegradationStep> = _currentStep.asStateFlow()

    /** Start polling. Call when a stream session goes Live. */
    fun start() {
        pollJob?.cancel()
        pollJob = scope.launch {
            while (isActive) {
                delay(POLL_INTERVAL_MS)
                evaluate()
            }
        }
        Log.i(TAG, "[INFO] Thermal governor started")
    }

    /** Stop polling. Call when the stream session ends. */
    fun stop() {
        pollJob?.cancel()
        pollJob = null
        coolTicks = 0
        scope.cancel()
        _currentStep.value = DegradationStep.NONE
        Log.i(TAG, "[INFO] Thermal governor stopped")
    }

    private fun evaluate() {
        val headroom = readHeadroom()
        Log.i(TAG, "[INFO] Thermal headroom: $headroom (mode=$mode)")

        val current = _currentStep.value
        val currentOrdinal = current.ordinal
        val newStep = evaluateStep(headroom, margin = 0f)
        val newOrdinal = newStep.ordinal

        if (newOrdinal > currentOrdinal) {
            coolTicks = 0
            Log.w(TAG, "[WARN] Degradation: $current -> $newStep (headroom=$headroom)")
            _currentStep.value = newStep
            listener.onDegradationStepChanged(newStep, headroom)
        } else if (currentOrdinal > 0 && evaluateStep(headroom, margin = RECOVERY_HYSTERESIS).ordinal < currentOrdinal) {
            coolTicks++
            if (coolTicks >= 3) {
                coolTicks = 0
                // Step upward at most one rung per 30s cool window for smooth recovery.
                val recoveredStep = DegradationStep.entries[currentOrdinal - 1]
                Log.i(TAG, "[INFO] Thermal recovery: $current -> $recoveredStep (headroom=$headroom)")
                _currentStep.value = recoveredStep
                listener.onDegradationStepChanged(recoveredStep, headroom)
            }
        } else {
            coolTicks = 0
        }
    }

    private fun evaluateStep(headroom: Float, margin: Float): DegradationStep = when {
        !headroom.isFinite() || headroom < 0f -> DegradationStep.NONE
        mode == ThermalMode.MAX_PERFORMANCE -> {
            // Respect user's unlocked power choice: never throttle automatically, only warn.
            if (headroom >= MAX_WARN_AT - margin) DegradationStep.USER_ACTION_REQUIRED
            else DegradationStep.NONE
        }
        mode == ThermalMode.COOL_STREAM -> when {
            headroom >= COOL_CRITICAL_AT - margin -> DegradationStep.USER_ACTION_REQUIRED
            headroom >= COOL_FPS_CAP_AT - margin -> DegradationStep.FPS_CAPPED_30
            headroom >= COOL_BITRATE_AT - margin -> DegradationStep.BITRATE_REDUCED
            headroom >= COOL_OVERLAY_AT - margin -> DegradationStep.OVERLAYS_REDUCED
            else -> DegradationStep.NONE
        }
        else -> when { // BALANCED
            headroom >= BALANCED_CRITICAL_AT - margin -> DegradationStep.USER_ACTION_REQUIRED
            headroom >= BALANCED_BITRATE_AT - margin -> DegradationStep.BITRATE_REDUCED
            headroom >= BALANCED_OVERLAY_AT - margin -> DegradationStep.OVERLAYS_REDUCED
            else -> DegradationStep.NONE
        }
    }

    @Suppress("NewApi")
    private fun readHeadroom(): Float {
        return when {
            Build.VERSION.SDK_INT >= 30 ->
                runCatching { powerManager.getThermalHeadroom(5) }.getOrElse { -1f }
            Build.VERSION.SDK_INT == 29 ->
                // Map THERMAL_STATUS_* to a rough headroom equivalent
                mapThermalStatusToHeadroom(powerManager.currentThermalStatus)
            else -> -1f
        }
    }

    @Suppress("NewApi")
    private fun mapThermalStatusToHeadroom(status: Int): Float = when (status) {
        // Normalized to match API 30+ `getThermalHeadroom()` (0.0 = cool, 1.0 = throttling).
        PowerManager.THERMAL_STATUS_NONE -> 0.30f
        PowerManager.THERMAL_STATUS_LIGHT -> 0.70f
        PowerManager.THERMAL_STATUS_MODERATE -> 0.85f
        PowerManager.THERMAL_STATUS_SEVERE -> 0.98f
        PowerManager.THERMAL_STATUS_CRITICAL -> 1.05f
        PowerManager.THERMAL_STATUS_EMERGENCY -> 1.15f
        PowerManager.THERMAL_STATUS_SHUTDOWN -> 1.25f
        else -> -1f
    }
}

interface DegradationListener {
    /**
     * Called when the degradation step changes (advances immediately on heat spikes and
     * recovers upward after 3 consecutive cool evaluations). Implementations should apply
     * both throttling and recovery idempotently from the session base bitrate:
     *   - [DegradationStep.OVERLAYS_REDUCED] -> disable animated overlay layers
     *   - [DegradationStep.BITRATE_REDUCED]  -> request encoder bitrate change
     *   - [DegradationStep.FPS_CAPPED_30]    -> drop encoder fps
     *   - [DegradationStep.USER_ACTION_REQUIRED] -> surface a warning dialog
     *
     * @param headroom The thermal headroom value that triggered this step.
     */
    fun onDegradationStepChanged(step: DegradationStep, headroom: Float)
}
