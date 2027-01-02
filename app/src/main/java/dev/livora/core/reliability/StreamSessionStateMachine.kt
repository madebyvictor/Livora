package dev.livora.core.reliability

import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlin.math.min
import kotlin.math.pow

private const val TAG = "[LivoraStateMachine]"

/**
 * Enforces valid state transitions for a streaming session.
 *
 * Design constraints:
 *   - Only transitions listed in each public API call are allowed.
 *     Any other transition is a programming error and logged as [WARN].
 *   - Reconnect backoff is exponential with a hard cap.
 *   - Application-layer rejections ([EndCause.AUTH_REJECTED], [EndCause.API_REJECTION])
 *     can ONLY come from [endWithApplicationRejection], not from network callbacks.
 *     This prevents the retry loop from firing on a bad stream key.
 *
 * @param maxReconnectAttempts Maximum number of reconnect attempts before giving up.
 * @param initialBackoffMs First backoff interval in milliseconds.
 * @param maxBackoffMs Ceiling for exponential backoff.
 * @param stalenessWindowMs How long buffered frames are considered valid to flush on resume.
 */
class StreamSessionStateMachine(
    private val maxReconnectAttempts: Int = 8,
    private val initialBackoffMs: Long = 1_000L,
    private val maxBackoffMs: Long = 15_000L,
    private val stalenessWindowMs: Long = 10_000L,
    private val onStateChange: (StreamState) -> Unit = {}
) {
    private val scope = CoroutineScope(Dispatchers.Default + SupervisorJob())
    private val _state = MutableStateFlow<StreamState>(StreamState.Idle)
    val state: StateFlow<StreamState> = _state.asStateFlow()

    private val stateLock = Any()
    private var connectingWatchdogJob: Job? = null
    private var reconnectJob: Job? = null
    private var reconnectAttempt = 0
    private var reconnectStartMs = 0L
    private var lastNetworkKickMs = 0L

    private fun emitAll(states: List<StreamState>) {
        for (s in states) {
            onStateChange(s)
        }
    }

    private fun startConnectingWatchdogLocked() {
        connectingWatchdogJob?.cancel()
        connectingWatchdogJob = scope.launch {
            delay(15_000L)
            val fired = synchronized(stateLock) {
                if (_state.value is StreamState.Connecting) {
                    Log.w(TAG, "[WARN] Connecting watchdog fired after 15s")
                    transitionToLocked(
                        StreamState.Ended(EndCause.CONNECTION_TIMEOUT),
                        allowedFrom = setOf(StreamState.Connecting::class)
                    )
                } else {
                    null
                }
            }
            if (fired != null) onStateChange(fired)
        }
    }

    // -------------------------------------------------------------------------
    // Public transition API
    // -------------------------------------------------------------------------

    fun startConnecting() {
        val next = synchronized(stateLock) {
            val res = transitionToLocked(StreamState.Connecting, allowedFrom = setOf(StreamState.Idle::class))
            if (res != null) startConnectingWatchdogLocked()
            res
        }
        if (next != null) onStateChange(next)
    }

    fun onConnected() {
        val emitted = mutableListOf<StreamState>()
        synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            val current = _state.value
            if (current is StreamState.Reconnecting) {
                reconnectJob?.cancel()
                reconnectAttempt = 0
                val elapsed = System.currentTimeMillis() - reconnectStartMs
                Log.i(TAG, "[INFO] Reconnected after ${elapsed}ms")
                transitionToLocked(StreamState.Resumed, allowedFrom = setOf(StreamState.Reconnecting::class))
                    ?.let(emitted::add)
                transitionToLocked(StreamState.Live, allowedFrom = setOf(StreamState.Resumed::class))
                    ?.let(emitted::add)
            } else {
                transitionToLocked(StreamState.Live, allowedFrom = setOf(StreamState.Connecting::class))
                    ?.let(emitted::add)
            }
        }
        emitAll(emitted)
    }

    fun onConnectionTimeout() {
        val next = synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            transitionToLocked(
                StreamState.Ended(EndCause.CONNECTION_TIMEOUT),
                allowedFrom = setOf(StreamState.Connecting::class)
            )
        }
        if (next != null) onStateChange(next)
    }

    fun onDegraded(reason: String) {
        val next = synchronized(stateLock) {
            transitionToLocked(
                StreamState.Degraded(reason),
                allowedFrom = setOf(StreamState.Live::class, StreamState.Degraded::class)
            )
        }
        if (next != null) onStateChange(next)
    }

    fun onRecovered() {
        val next = synchronized(stateLock) {
            if (_state.value is StreamState.Degraded) {
                transitionToLocked(
                    StreamState.Live,
                    allowedFrom = setOf(StreamState.Degraded::class)
                )
            } else {
                null
            }
        }
        if (next != null) onStateChange(next)
    }

    /**
     * Called when the socket closes or send failures pass the threshold.
     * Starts the exponential-backoff reconnect loop.
     */
    fun onNetworkLost() {
        val next = synchronized(stateLock) {
            val current = _state.value
            if (current is StreamState.Connecting) {
                Log.w(TAG, "[WARN] Connection failed during Connecting state -- transitioning to Ended(CONNECTION_TIMEOUT)")
                connectingWatchdogJob?.cancel()
                connectingWatchdogJob = null
                reconnectJob?.cancel()
                return@synchronized transitionToLocked(
                    StreamState.Ended(EndCause.CONNECTION_TIMEOUT),
                    allowedFrom = setOf(StreamState.Connecting::class)
                )
            }
            if (current !is StreamState.Live &&
                current !is StreamState.Degraded &&
                current !is StreamState.Reconnecting
            ) {
                Log.w(TAG, "[WARN] onNetworkLost ignored -- current state: $current")
                return@synchronized null
            }
            if (current is StreamState.Reconnecting && reconnectJob?.isActive == true) {
                return@synchronized null
            }
            if (current !is StreamState.Reconnecting) {
                reconnectAttempt = 0
                reconnectStartMs = System.currentTimeMillis()
            }
            scheduleNextReconnectLocked(immediate = false, incrementAttempt = true)
        }
        if (next != null) onStateChange(next)
    }

    /**
     * Called by [ConnectivityManager.NetworkCallback] when connectivity returns.
     * Coalesces rapid multi-network callbacks so retry budget is not burned.
     */
    fun onNetworkAvailable() {
        val next = synchronized(stateLock) {
            if (_state.value !is StreamState.Reconnecting) return@synchronized null
            val now = System.currentTimeMillis()
            if (now - lastNetworkKickMs < 2_000L) return@synchronized null
            lastNetworkKickMs = now
            reconnectJob?.cancel()
            Log.i(TAG, "[INFO] Network available -- immediate reconnect attempt")
            scheduleNextReconnectLocked(immediate = true, incrementAttempt = false)
        }
        if (next != null) onStateChange(next)
    }

    /**
     * Call this when the server returns an HTTP 401/403, an invalid stream key
     * response, or any application-layer rejection. This sets [EndCause] correctly
     * and bypasses the reconnect loop entirely.
     */
    fun endWithApplicationRejection(cause: EndCause) {
        require(cause == EndCause.AUTH_REJECTED || cause == EndCause.API_REJECTION) {
            "Use this method only for application-layer rejections"
        }
        val next = synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            reconnectJob?.cancel()
            transitionToLocked(StreamState.Ended(cause), allowedFrom = setOf(
                StreamState.Connecting::class,
                StreamState.Live::class,
                StreamState.Degraded::class,
                StreamState.Reconnecting::class
            ))
        }
        if (next != null) onStateChange(next)
    }

    fun onResumed() {
        val emitted = mutableListOf<StreamState>()
        synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            val elapsed = System.currentTimeMillis() - reconnectStartMs
            val shouldFlushBuffer = elapsed < stalenessWindowMs
            Log.i(TAG, "[INFO] Resumed after ${elapsed}ms -- flush buffered frames: $shouldFlushBuffer")
            reconnectJob?.cancel()
            reconnectAttempt = 0
            transitionToLocked(StreamState.Resumed, allowedFrom = setOf(StreamState.Reconnecting::class))
                ?.let(emitted::add)
            transitionToLocked(StreamState.Live, allowedFrom = setOf(StreamState.Resumed::class))
                ?.let(emitted::add)
        }
        emitAll(emitted)
    }

    fun onEncoderFatal() {
        val next = synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            reconnectJob?.cancel()
            transitionToLocked(
                StreamState.Ended(EndCause.ENCODER_FATAL),
                allowedFrom = setOf(
                    StreamState.Connecting::class,
                    StreamState.Live::class,
                    StreamState.Degraded::class,
                    StreamState.Reconnecting::class
                )
            )
        }
        if (next != null) onStateChange(next)
    }

    fun stopByUser() {
        val next = synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            reconnectJob?.cancel()
            transitionToLocked(
                StreamState.Ended(EndCause.USER_STOPPED),
                allowedFrom = setOf(
                    StreamState.Connecting::class,
                    StreamState.Live::class,
                    StreamState.Degraded::class,
                    StreamState.Reconnecting::class
                )
            )
        }
        if (next != null) onStateChange(next)
    }

    fun release() {
        synchronized(stateLock) {
            connectingWatchdogJob?.cancel()
            connectingWatchdogJob = null
            reconnectJob?.cancel()
            reconnectJob = null
        }
        scope.cancel()
    }

    // -------------------------------------------------------------------------
    // Internal
    // -------------------------------------------------------------------------

    private fun scheduleNextReconnectLocked(immediate: Boolean = false, incrementAttempt: Boolean = true): StreamState? {
        reconnectJob?.cancel()
        if (incrementAttempt) {
            reconnectAttempt++
        }

        if (reconnectAttempt > maxReconnectAttempts) {
            Log.w(TAG, "[WARN] Max reconnect attempts ($maxReconnectAttempts) exhausted")
            return transitionToLocked(
                StreamState.Ended(EndCause.MAX_RETRIES_EXHAUSTED),
                allowedFrom = setOf(StreamState.Reconnecting::class, StreamState.Live::class, StreamState.Degraded::class)
            )
        }

        val backoffMs = if (immediate) 0L else calculateBackoff(reconnectAttempt)
        Log.i(TAG, "[INFO] Reconnect attempt $reconnectAttempt in ${backoffMs}ms")

        val nextState = StreamState.Reconnecting(
            attempt = reconnectAttempt.coerceAtLeast(1),
            nextAttemptInMs = backoffMs
        )
        _state.value = nextState

        reconnectJob = scope.launch {
            if (backoffMs > 0) delay(backoffMs)
        }
        return nextState
    }

    private fun calculateBackoff(attempt: Int): Long {
        val raw = initialBackoffMs * 2.0.pow((attempt - 1).coerceAtLeast(0)).toLong()
        return min(raw, maxBackoffMs)
    }

    private fun transitionToLocked(to: StreamState, allowedFrom: Set<kotlin.reflect.KClass<*>>): StreamState? {
        val current = _state.value
        val allowed = allowedFrom.any { it.isInstance(current) }
        if (!allowed) {
            Log.w(TAG, "[WARN] Invalid transition: ${current::class.simpleName} -> ${to::class.simpleName}")
            return null
        }
        Log.i(TAG, "[INFO] State: ${current::class.simpleName} -> ${to::class.simpleName}")
        _state.value = to
        return to
    }
}
