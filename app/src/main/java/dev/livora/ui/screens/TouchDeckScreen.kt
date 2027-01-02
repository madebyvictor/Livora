package dev.livora.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.core.ipc.DeckEndpoint
import dev.livora.core.ipc.DeckSnapshot
import dev.livora.core.ipc.LivoraIpcClient
import dev.livora.core.ipc.TouchDeckPrefs
import dev.livora.ui.components.ObsidianHairlineDivider
import dev.livora.ui.components.ObsidianPrimaryButton
import dev.livora.ui.components.ObsidianSectionLabel
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

/**
 * Android Touch Deck driving the headless `livora-engine` PC micro-service
 * over authenticated `livora-ipc` (USB `adb reverse tcp:19874 tcp:19874` or LAN).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TouchDeckScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    val saved = remember { TouchDeckPrefs.load(context) }
    var host by remember { mutableStateOf(saved.host) }
    var portText by remember { mutableStateOf(saved.port.toString()) }
    var token by remember { mutableStateOf(saved.token) }
    var connected by remember { mutableStateOf(false) }
    var snapshot by remember { mutableStateOf<DeckSnapshot?>(null) }
    var statusText by remember { mutableStateOf("Launch livora-engine on PC and connect.") }
    var desktopGainDraft by remember { mutableFloatStateOf(1.0f) }
    var micGainDraft by remember { mutableFloatStateOf(1.0f) }

    fun currentEndpoint(): DeckEndpoint = DeckEndpoint(
        host = host.trim().ifBlank { "127.0.0.1" },
        port = portText.toIntOrNull()?.coerceIn(1, 65535) ?: 19874,
        token = token.trim()
    )

    fun dispatch(cmd: String, payload: JSONObject? = null) {
        val ep = currentEndpoint()
        scope.launch {
            val res = LivoraIpcClient.sendCommand(ep, cmd, payload)
            res.onSuccess { msg ->
                statusText = msg
                LivoraIpcClient.fetchSnapshot(ep).onSuccess { snap ->
                    snapshot = snap
                    desktopGainDraft = snap.state.desktopGain
                    micGainDraft = snap.state.micGain
                }
            }.onFailure { err ->
                statusText = err.message ?: "Command failed"
            }
        }
    }

    LaunchedEffect(connected) {
        if (!connected) return@LaunchedEffect
        while (connected) {
            val ep = currentEndpoint()
            val res = LivoraIpcClient.fetchSnapshot(ep)
            res.onSuccess { snap ->
                snapshot = snap
                desktopGainDraft = snap.state.desktopGain
                micGainDraft = snap.state.micGain
            }.onFailure { err ->
                statusText = err.message ?: "Disconnected"
                connected = false
            }
            delay(1_800L)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(BackgroundDeep)
            .padding(horizontal = 20.dp, vertical = 18.dp)
            .verticalScroll(rememberScrollState())
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "Back",
                color = TextSecondary,
                fontSize = 14.sp,
                modifier = Modifier
                    .clickable(onClick = onBack)
                    .padding(vertical = 6.dp, horizontal = 4.dp)
            )
            Text(
                text = "PC TOUCH DECK",
                color = TextPrimary,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 2.sp
            )
            Text(
                text = if (connected) "Online" else "Offline",
                color = if (connected) TextPrimary else TextSecondary,
                fontSize = 13.sp
            )
        }

        Spacer(modifier = Modifier.height(18.dp))

        if (!connected) {
            ObsidianSectionLabel("PC Engine Link")
            Spacer(modifier = Modifier.height(10.dp))
            OutlinedTextField(
                value = host,
                onValueChange = { host = it },
                label = { Text("PC Host (127.0.0.1 for USB, or LAN IP)") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth()
            )
            Spacer(modifier = Modifier.height(8.dp))
            OutlinedTextField(
                value = portText,
                onValueChange = { portText = it.filter(Char::isDigit) },
                label = { Text("Port (default 19874)") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth()
            )
            Spacer(modifier = Modifier.height(8.dp))
            OutlinedTextField(
                value = token,
                onValueChange = { token = it },
                label = { Text("Session Token (engine.token)") },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                modifier = Modifier.fillMaxWidth()
            )
            Spacer(modifier = Modifier.height(14.dp))
            ObsidianPrimaryButton(
                text = "Connect to Engine",
                onClick = {
                    val ep = currentEndpoint()
                    TouchDeckPrefs.save(context, ep)
                    statusText = "Connecting..."
                    scope.launch {
                        LivoraIpcClient.fetchSnapshot(ep)
                            .onSuccess { snap ->
                                snapshot = snap
                                desktopGainDraft = snap.state.desktopGain
                                micGainDraft = snap.state.micGain
                                statusText = "Connected"
                                connected = true
                            }
                            .onFailure { err ->
                                statusText = err.message ?: "Connection failed"
                            }
                    }
                }
            )
            Spacer(modifier = Modifier.height(12.dp))
            Text(
                text = statusText,
                color = TextSecondary,
                fontSize = 13.sp
            )
            Spacer(modifier = Modifier.height(18.dp))
            ObsidianHairlineDivider()
            Spacer(modifier = Modifier.height(12.dp))
            Text(
                text = "USB setup: adb reverse tcp:19874 tcp:19874, then keep host as 127.0.0.1. For Wi-Fi, enable LAN Touch Deck in PC Studio -> About and enter your PC IP.",
                color = TextSecondary,
                fontSize = 12.5.sp,
                lineHeight = 18.sp
            )
        } else {
            val snap = snapshot
            val st = snap?.state
            val hp = snap?.health

            // Primary actions
            ObsidianSectionLabel("Broadcast")
            Spacer(modifier = Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                DeckActionTile(
                    label = if (st?.streaming == true) "Stop Stream" else "Go Live",
                    emphasized = st?.streaming == true,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        dispatch(if (st?.streaming == true) "stop_stream" else "start_stream")
                    }
                )
                DeckActionTile(
                    label = if (st?.recording == true) "Stop Rec" else "Record",
                    emphasized = st?.recording == true,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        dispatch(if (st?.recording == true) "stop_record" else "start_record")
                    }
                )
            }
            Spacer(modifier = Modifier.height(8.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                DeckActionTile(
                    label = "Save Replay",
                    emphasized = false,
                    modifier = Modifier.weight(1f),
                    onClick = { dispatch("save_replay") }
                )
                DeckActionTile(
                    label = "Disconnect",
                    emphasized = false,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        connected = false
                        statusText = "Disconnected"
                    }
                )
            }

            if (hp != null) {
                Spacer(modifier = Modifier.height(20.dp))
                ObsidianSectionLabel("Health")
                Spacer(modifier = Modifier.height(8.dp))
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(BackgroundCard)
                        .border(1.dp, SurfaceStroke, RoundedCornerShape(10.dp))
                        .padding(14.dp),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    DeckMetric("FPS", "%.1f".format(hp.outputFps))
                    DeckMetric("Speed", "%.2fx".format(hp.speed))
                    DeckMetric("Drop", "${hp.dropFrames}")
                    DeckMetric("RAM", "%.0f MB".format(hp.ramMb))
                }
            }

            if (!snap?.scenes.isNullOrEmpty()) {
                Spacer(modifier = Modifier.height(20.dp))
                ObsidianSectionLabel("Scenes")
                Spacer(modifier = Modifier.height(8.dp))
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    snap?.scenes?.forEach { scene ->
                        val active = scene.id == snap.activeSceneId
                        DeckActionTile(
                            label = scene.name,
                            emphasized = active,
                            onClick = {
                                dispatch("switch_scene", JSONObject().put("scene_id", scene.id))
                            }
                        )
                    }
                }
            }

            Spacer(modifier = Modifier.height(20.dp))
            ObsidianSectionLabel("Audio Mixer")
            Spacer(modifier = Modifier.height(8.dp))
            DeckAudioRow(
                label = "Desktop / Game",
                muted = st?.desktopMuted == true,
                gain = desktopGainDraft,
                onToggleMute = {
                    dispatch(
                        "set_mute",
                        JSONObject().put("bus", "desktop").put("muted", !(st?.desktopMuted ?: false))
                    )
                },
                onGainChange = { desktopGainDraft = it },
                onGainFinish = {
                    dispatch(
                        "set_gain",
                        JSONObject().put("bus", "desktop").put("gain", desktopGainDraft.toDouble())
                    )
                }
            )
            Spacer(modifier = Modifier.height(10.dp))
            DeckAudioRow(
                label = "Microphone",
                muted = st?.micMuted == true,
                gain = micGainDraft,
                onToggleMute = {
                    dispatch(
                        "set_mute",
                        JSONObject().put("bus", "mic").put("muted", !(st?.micMuted ?: false))
                    )
                },
                onGainChange = { micGainDraft = it },
                onGainFinish = {
                    dispatch(
                        "set_gain",
                        JSONObject().put("bus", "mic").put("gain", micGainDraft.toDouble())
                    )
                }
            )

            Spacer(modifier = Modifier.height(16.dp))
            Text(text = statusText, color = TextSecondary, fontSize = 12.5.sp)
        }
    }
}

@Composable
private fun DeckActionTile(
    label: String,
    emphasized: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val bg = if (emphasized) TextPrimary else BackgroundCard
    val fg = if (emphasized) BackgroundDeep else TextPrimary
    val stroke = if (emphasized) TextPrimary else SurfaceStroke
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(bg)
            .border(1.dp, stroke, RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            color = fg,
            style = MaterialTheme.typography.bodyMedium.copy(
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold
            )
        )
    }
}

@Composable
private fun DeckMetric(label: String, value: String) {
    Column(horizontalAlignment = Alignment.Start) {
        Text(text = label, color = TextSecondary, fontSize = 11.sp)
        Text(
            text = value,
            color = TextPrimary,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold
        )
    }
}

@Composable
private fun DeckAudioRow(
    label: String,
    muted: Boolean,
    gain: Float,
    onToggleMute: () -> Unit,
    onGainChange: (Float) -> Unit,
    onGainFinish: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(10.dp))
            .padding(14.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(text = label, color = TextPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            Text(
                text = if (muted) "Muted" else "${(gain * 100).toInt()}%",
                color = if (muted) TextPrimary else TextSecondary,
                fontSize = 13.sp,
                modifier = Modifier
                    .clip(RoundedCornerShape(999.dp))
                    .border(1.dp, SurfaceStroke, RoundedCornerShape(999.dp))
                    .clickable(onClick = onToggleMute)
                    .padding(horizontal = 12.dp, vertical = 4.dp)
            )
        }
        Slider(
            value = gain.coerceIn(0f, 2f),
            onValueChange = onGainChange,
            onValueChangeFinished = onGainFinish,
            valueRange = 0f..2f,
            colors = SliderDefaults.colors(
                thumbColor = TextPrimary,
                activeTrackColor = TextPrimary,
                inactiveTrackColor = SurfaceStroke
            )
        )
    }
}
