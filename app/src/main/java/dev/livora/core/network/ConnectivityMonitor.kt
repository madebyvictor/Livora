package dev.livora.core.network

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.util.Log

private const val TAG = "[LivoraConnectivity]"

/**
 * Wraps [ConnectivityManager.NetworkCallback] and exposes network events
 * to the stream session for event-driven reconnection.
 *
 * Per the architecture spec: when the network comes back, the state machine's
 * [onNetworkAvailable] should be called immediately — not waiting for the
 * next backoff timer tick. This recovers from WiFi-to-cellular handoffs
 * in ~1s instead of waiting up to 15s for backoff to expire.
 */
class ConnectivityMonitor(context: Context) {

    private val connectivityManager =
        context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager

    private var callback: ConnectivityManager.NetworkCallback? = null
    private var listener: NetworkEventListener? = null

    fun start(listener: NetworkEventListener) {
        this.listener = listener

        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
            .build()

        callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                val type = getNetworkType(network)
                Log.i(TAG, "[INFO] Network available: $type")
                listener.onNetworkAvailable(type)
            }

            override fun onLost(network: Network) {
                Log.w(TAG, "[WARN] Network lost")
                listener.onNetworkLost()
            }

            override fun onCapabilitiesChanged(
                network: Network,
                capabilities: NetworkCapabilities
            ) {
                val hasInternet = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                val isValidated = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                if (!hasInternet || !isValidated) {
                    Log.w(TAG, "[WARN] Network capabilities degraded")
                    listener.onNetworkDegraded()
                }
            }
        }.also { cb ->
            connectivityManager.registerNetworkCallback(request, cb)
        }
        Log.i(TAG, "[INFO] Connectivity monitor started")
    }

    fun stop() {
        callback?.let {
            runCatching { connectivityManager.unregisterNetworkCallback(it) }
        }
        callback = null
        listener = null
        Log.i(TAG, "[INFO] Connectivity monitor stopped")
    }

    fun isCurrentlyConnected(): Boolean {
        val active = connectivityManager.activeNetwork ?: return false
        val caps = connectivityManager.getNetworkCapabilities(active) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
    }

    private fun getNetworkType(network: Network): NetworkType {
        val caps = connectivityManager.getNetworkCapabilities(network) ?: return NetworkType.UNKNOWN
        return when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> NetworkType.WIFI
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> NetworkType.CELLULAR
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> NetworkType.ETHERNET
            else -> NetworkType.UNKNOWN
        }
    }
}

enum class NetworkType { WIFI, CELLULAR, ETHERNET, UNKNOWN }

interface NetworkEventListener {
    /** Network is available and validated. Trigger immediate reconnect if in RECONNECTING state. */
    fun onNetworkAvailable(type: NetworkType)

    /** Network connection was lost. Start reconnect loop. */
    fun onNetworkLost()

    /** Network present but capabilities changed (e.g. became unvalidated). */
    fun onNetworkDegraded()
}
