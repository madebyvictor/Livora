package dev.livora.ui.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import dev.livora.core.probe.DeviceProfile
import dev.livora.core.probe.DeviceProfileStore
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn

data class MainUiState(
    val isProbeRunning: Boolean = true,
    val deviceProfile: DeviceProfile? = null,
    val probeError: String? = null
)

class MainViewModel(
    profileStore: DeviceProfileStore,
    probeErrorFlow: StateFlow<String?> = MutableStateFlow(null)
) : ViewModel() {

    val uiState: StateFlow<MainUiState> = combine(profileStore.profile, probeErrorFlow) { profile, error ->
        when {
            profile != null -> MainUiState(
                isProbeRunning = false,
                deviceProfile = profile
            )
            error != null -> MainUiState(
                isProbeRunning = false,
                probeError = error
            )
            else -> MainUiState(isProbeRunning = true)
        }
    }.stateIn(
        scope = viewModelScope,
        started = SharingStarted.WhileSubscribed(5_000),
        initialValue = MainUiState(isProbeRunning = true)
    )
}

class MainViewModelFactory(
    private val profileStore: DeviceProfileStore,
    private val probeErrorFlow: StateFlow<String?> = MutableStateFlow(null)
) : ViewModelProvider.Factory {
    @Suppress("UNCHECKED_CAST")
    override fun <T : ViewModel> create(modelClass: Class<T>): T {
        return MainViewModel(profileStore, probeErrorFlow) as T
    }
}
