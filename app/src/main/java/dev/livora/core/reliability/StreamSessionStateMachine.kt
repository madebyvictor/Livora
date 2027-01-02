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

    private var reconnectJob: Job? = null
    private var reconnectAttempt = 0
    private var reconnectStartMs = 0L

    // -------------------------------------------------------------------------
    // Public transition API
    // -------------------------------------------------------------------------

    @Synchronized
    fun startConnecting() = transition(from = StreamState.Idle::class, to = StreamState.Connecting)

    @Synchronized
    fun onConnected() {
        val current = _state.value
        if (current is StreamState.Reconnecting) {
            reconnectJob?.cancel()
            reconnectAttempt = 0
            val elapsed = System.currentTimeMillis() - reconnectStartMs
            Log.i(TAG, "[INFO] Reconnected after ${elapsed}ms")
            transitionToLocked(StreamState.Resumed, allowedFrom = setOf(StreamState.Reconnecting::class))
            transitionToLocked(StreamState.Live, allowedFrom = setOf(StreamState.Resumed::class))
            return
        }
        transitionToLocked(StreamState.Live, allowedFrom = setOf(StreamState.Connecting::class))
    }

    @Synchronized
    fun onConnectionTimeout() = transitionToLocked(
        StreamState.Ended(EndCause.CONNECTION_TIMEOUT),
        allowedFrom = setOf(StreamState.Connecting::class)
    )

    @Synchronized
    fun onDegraded(reason: String) = transitionToLocked(
        StreamState.Degraded(reason),
        allowedFrom = setOf(StreamState.Live::class, StreamState.Degraded::class)
    )

    @Synchronized
    fun onRecovered() {
        if (_state.value is StreamState.Degraded) {
            transitionToLocked(
                StreamState.Live,
                allowedFrom = setOf(StreamState.Degraded::class)
            )
        }
    }

    /**
     * Called when the socket closes or send failures pass the threshold.
     * Starts the exponential-backoff reconnect loop.
     */
    @Synchronized
    fun onNetworkLost() {
        val current = _state.value
        if (current is StreamState.Connecting) {
            // Initial connect failure must NOT hang forever on CONNECTING!
            Log.w(TAG, "[WARN] Connection failed during Connecting state -- transitioning to Ended(CONNECTION_TIMEOUT)")
            reconnectJob?.cancel()
            transitionToLocked(
                StreamState.Ended(EndCause.CONNECTION_TIMEOUT),
                allowedFrom = setOf(StreamState.Connecting::class)
            )
            return
        }
        if (current !is StreamState.Live &&
            current !is StreamState.Degraded &&
            current !is StreamState.Reconnecting
        ) {
            Log.w(TAG, "[WARN] onNetworkLost ignored -- current state: $current")
            return
        }
        // Ignore bursts of write errors while a reconnect attempt is already waiting.
        if (current is StreamState.Reconnecting) {
            if (reconnectJob?.isActive == true) {
                return
            }
        } else {
            reconnectAttempt = 0
            reconnectStartMs = System.currentTimeMillis()
        }
        scheduleNextReconnectLocked()
    }

    /**
     * Called by [ConnectivityManager.NetworkCallback] when connectivity returns.
     * Skips the current backoff wait and tries immediately.
     */
    @Synchronized
    fun onNetworkAvailable() {
        if (_state.value is StreamState.Reconnecting) {
            reconnectJob?.cancel()
            Log.i(TAG, "[INFO] Network available -- immediate reconnect attempt")
            scheduleNextReconnectLocked(immediate = true)
        }
    }

    /**
     * Call this when the server returns an HTTP 401/403, an invalid stream key
     * response, or any application-layer rejection. This sets [EndCause] correctly
     * and bypasses the reconnect loop entirely.
     */
    @Synchronized
    fun endWithApplicationRejection(cause: EndCause) {
        require(cause == EndCause.AUTH_REJECTED || cause == EndCause.API_REJECTION) {
            "Use this method only for application-layer rejections"
        }
        reconnectJob?.cancel()
        transitionToLocked(StreamState.Ended(cause), allowedFrom = setOf(
            StreamState.Connecting::class,
            StreamState.Live::class,
            StreamState.Degraded::class,
            StreamState.Reconnecting::class
        ))
    }

    @Synchronized
    fun onResumed() {
        val elapsed = System.currentTimeMillis() - reconnectStartMs
        val shouldFlushBuffer = elapsed < stalenessWindowMs
        Log.i(TAG, "[INFO] Resumed after ${elapsed}ms -- flush buffered frames: $shouldFlushBuffer")
        reconnectJob?.cancel()
        reconnectAttempt = 0
        transitionToLocked(StreamState.Resumed, allowedFrom = setOf(StreamState.Reconnecting::class))
        transitionToLocked(StreamState.Live, allowedFrom = setOf(StreamState.Resumed::class))
    }

    @Synchronized
    fun onEncoderFatal() {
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

    @Synchronized
    fun stopByUser() {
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

    fun release() {
        reconnectJob?.cancel()
        scope.cancel()
    }

    // -------------------------------------------------------------------------
    // Internal
    // -------------------------------------------------------------------------

    private fun scheduleNextReconnectLocked(immediate: Boolean = false) {
        reconnectJob?.cancel()
        reconnectAttempt++

        if (reconnectAttempt > maxReconnectAttempts) {
            Log.w(TAG, "[WARN] Max reconnect attempts ($maxReconnectAttempts) exhausted")
            transitionToLocked(
                StreamState.Ended(EndCause.MAX_RETRIES_EXHAUSTED),
                allowedFrom = setOf(StreamState.Reconnecting::class, StreamState.Live::class, StreamState.Degraded::class)
            )
            return
        }

        val backoffMs = if (immediate) 0L else calculateBackoff(reconnectAttempt)
        Log.i(TAG, "[INFO] Reconnect attempt $reconnectAttempt in ${backoffMs}ms")

        val nextState = StreamState.Reconnecting(
            attempt = reconnectAttempt,
            nextAttemptInMs = backoffMs
        )
        _state.value = nextState
        onStateChange(nextState)

        reconnectJob = scope.launch {
            if (backoffMs > 0) delay(backoffMs)
        }
    }

    private fun calculateBackoff(attempt: Int): Long {
        val raw = initialBackoffMs * 2.0.pow(attempt - 1).toLong()
        return min(raw, maxBackoffMs)
    }

    private fun transition(from: kotlin.reflect.KClass<*>, to: StreamState) {
        transitionToLocked(to, allowedFrom = setOf(from))
    }

    private fun transitionToLocked(to: StreamState, allowedFrom: Set<kotlin.reflect.KClass<*>>) {
        val current = _state.value
        val allowed = allowedFrom.any { it.isInstance(current) }
        if (!allowed) {
            Log.w(TAG, "[WARN] Invalid transition: ${current::class.simpleName} -> ${to::class.simpleName}")
            return
        }
        Log.i(TAG, "[INFO] State: ${current::class.simpleName} -> ${to::class.simpleName}")
        _state.value = to
        onStateChange(to)
    }
}
