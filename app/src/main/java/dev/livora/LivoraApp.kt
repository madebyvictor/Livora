package dev.livora

import android.app.Application
import android.util.Log
import dev.livora.core.probe.DeviceCapabilityProbe
import dev.livora.core.probe.DeviceProfileStore
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

private const val TAG = "[LivoraApp]"

/**
 * Application entry point.
 *
 * Runs Phase 0 capability probe on `Dispatchers.IO` so the main UI thread never
 * stalls during cold start, and surfaces any real failure through [probeError].
 */
class LivoraApp : Application() {

    val deviceProfileStore: DeviceProfileStore by lazy { DeviceProfileStore(this) }
    private val appScope = CoroutineScope(Dispatchers.IO + SupervisorJob())

    private val _probeError = MutableStateFlow<String?>(null)
    val probeError: StateFlow<String?> = _probeError.asStateFlow()

    override fun onCreate() {
        super.onCreate()
        Log.i(TAG, "[INFO] Livora app starting")
        maybeRunCapabilityProbe()
    }

    private fun maybeRunCapabilityProbe() {
        appScope.launch {
            try {
                val alreadyProbed = deviceProfileStore.hasProfile.first()
                if (alreadyProbed) {
                    Log.i(TAG, "[INFO] Device profile already exists -- skipping probe")
                    return@launch
                }

                Log.i(TAG, "[INFO] No device profile found -- running Phase 0 probe")
                val powerManager = getSystemService(POWER_SERVICE) as? android.os.PowerManager
                val probe = DeviceCapabilityProbe(powerManager)
                val profile = probe.run()
                deviceProfileStore.save(profile)
                Log.i(TAG, "[PASS] Device profile saved: tier=${profile.tier}")
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                Log.e(TAG, "[FAIL] Capability probe failed: ${t.message}", t)
                _probeError.value = t.message ?: "Unable to probe hardware video encoder"
            }
        }
    }
}
