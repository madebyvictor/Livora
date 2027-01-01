package dev.livora.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Cast
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.FiberManualRecord
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.VideoSettings
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import dev.livora.core.session.CaptureMode
import dev.livora.core.session.StreamPreset
import dev.livora.core.session.StreamTargetMode
import dev.livora.core.session.ThermalMode
import dev.livora.core.session.VideoCodecChoice
import dev.livora.ui.theme.AccentBlue
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundElevated
import dev.livora.ui.theme.LiveRed
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary

@Composable
fun StreamConfigScreen(
    presets: List<StreamPreset>,
    selectedPreset: StreamPreset?,
    targetMode: StreamTargetMode,
    captureMode: CaptureMode = CaptureMode.SCREEN,
    pcHost: String,
    pcPort: Int,
    enableGameAudio: Boolean,
    enableMicAudio: Boolean,
    hasStreamKey: Boolean,
    enableLocalRecording: Boolean,
    codecChoice: VideoCodecChoice = VideoCodecChoice.H264,
    hevcSupported: Boolean = false,
    selectedFps: Int = 60,
    maxDisplayFps: Int = 60,
    customBitrateMbps: Int = 45,
    thermalMode: ThermalMode = ThermalMode.BALANCED,
    onPresetSelected: (StreamPreset) -> Unit,
    onCodecSelected: (VideoCodecChoice) -> Unit = {},
    onFpsSelected: (Int) -> Unit = {},
    onBitrateMbpsChanged: (Int) -> Unit = {},
    onThermalModeSelected: (ThermalMode) -> Unit = {},
    onTargetModeSelected: (StreamTargetMode) -> Unit,
    onCaptureModeSelected: (CaptureMode) -> Unit = {},
    onPcEndpointChanged: (host: String, portText: String) -> Unit,
    onGameAudioToggle: (Boolean) -> Unit,
    onMicAudioToggle: (Boolean) -> Unit,
    onStreamKeySubmit: (rtmpUrl: String, streamKey: String) -> Unit,
    onLocalRecordingToggle: (Boolean) -> Unit,
    onGoLive: () -> Unit,
    onBack: () -> Unit,
    error: String? = null
) {
    var rtmpUrl by remember { mutableStateOf("rtmp://a.rtmp.youtube.com/live2") }
    var streamKey by remember { mutableStateOf("") }
    var keyEntered by remember(hasStreamKey) { mutableStateOf(hasStreamKey) }
    var hostInput by remember(pcHost) { mutableStateOf(pcHost) }
    var portInput by remember { mutableStateOf(pcPort.toString()) }

    BackHandler { onBack() }

    val canGoLive = selectedPreset != null && when (targetMode) {
        StreamTargetMode.PC_USB -> true
        StreamTargetMode.PC_LAN -> hostInput.isNotBlank()
        StreamTargetMode.RTMP_ONLY -> keyEntered
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 24.dp)
    ) {
        Text(
            text = "Stream Setup",
            style = MaterialTheme.typography.displayLarge.copy(fontWeight = FontWeight.Bold)
        )
        Text(
            text = "Send video and separate Game/Mic audio to Windows PC or RTMP.",
            style = MaterialTheme.typography.bodyMedium,
            color = TextSecondary
        )

        Spacer(modifier = Modifier.height(24.dp))

        // Destination mode selector
        SectionHeader(icon = Icons.Outlined.Cast, label = "Target")
        Spacer(modifier = Modifier.height(10.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            TargetChip(
                label = "PC USB",
                selected = targetMode == StreamTargetMode.PC_USB,
                modifier = Modifier.weight(1f),
                onClick = { onTargetModeSelected(StreamTargetMode.PC_USB) }
            )
            TargetChip(
                label = "PC Wi-Fi",
                selected = targetMode == StreamTargetMode.PC_LAN,
                modifier = Modifier.weight(1f),
                onClick = { onTargetModeSelected(StreamTargetMode.PC_LAN) }
            )
            TargetChip(
                label = "RTMP",
                selected = targetMode == StreamTargetMode.RTMP_ONLY,
                modifier = Modifier.weight(1f),
                onClick = { onTargetModeSelected(StreamTargetMode.RTMP_ONLY) }
            )
        }

        Spacer(modifier = Modifier.height(14.dp))

        when (targetMode) {
            StreamTargetMode.PC_USB -> {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(BackgroundCard)
                        .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
                        .padding(14.dp)
                ) {
                    Text(
                        text = "USB Tunnel (adb reverse tcp:$portInput tcp:$portInput)",
                        style = MaterialTheme.typography.titleMedium
                    )
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = "Connects to 127.0.0.1:$portInput on this device. Start Livora PC and click 'Run adb reverse'.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = TextSecondary
                    )
                    Spacer(modifier = Modifier.height(10.dp))
                    OutlinedTextField(
                        value = portInput,
                        onValueChange = {
                            portInput = it
                            onPcEndpointChanged(hostInput, it)
                        },
                        label = { Text("Receiver Port") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                        colors = textFieldColors(),
                        shape = RoundedCornerShape(12.dp),
                        singleLine = true
                    )
                }
            }
            StreamTargetMode.PC_LAN -> {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedTextField(
                        value = hostInput,
                        onValueChange = {
                            hostInput = it
                            onPcEndpointChanged(it, portInput)
                        },
                        label = { Text("Windows PC LAN IP") },
                        leadingIcon = {
                            Icon(Icons.Outlined.Link, null, tint = TextSecondary, modifier = Modifier.size(18.dp))
                        },
                        modifier = Modifier.fillMaxWidth(),
                        colors = textFieldColors(),
                        shape = RoundedCornerShape(12.dp),
                        singleLine = true
                    )
                    OutlinedTextField(
                        value = portInput,
                        onValueChange = {
                            portInput = it
                            onPcEndpointChanged(hostInput, it)
                        },
                        label = { Text("Receiver Port") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                        colors = textFieldColors(),
                        shape = RoundedCornerShape(12.dp),
                        singleLine = true
                    )
                }
            }
            StreamTargetMode.RTMP_ONLY -> {
                if (keyEntered) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(BackgroundCard)
                            .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
                            .padding(14.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Icon(Icons.Outlined.Check, null, tint = AccentBlue, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(10.dp))
                        Text("Stream key saved", style = MaterialTheme.typography.bodyMedium, color = TextSecondary)
                        Spacer(modifier = Modifier.weight(1f))
                        Text(
                            text = "Change",
                            style = MaterialTheme.typography.labelSmall.copy(color = AccentBlue),
                            modifier = Modifier.clickable { keyEntered = false }
                        )
                    }
                } else {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        OutlinedTextField(
                            value = rtmpUrl,
                            onValueChange = { rtmpUrl = it },
                            label = { Text("RTMP URL") },
                            leadingIcon = {
                                Icon(Icons.Outlined.Link, null, tint = TextSecondary, modifier = Modifier.size(18.dp))
                            },
                            modifier = Modifier.fillMaxWidth(),
                            colors = textFieldColors(),
                            shape = RoundedCornerShape(12.dp),
                            singleLine = true
                        )
                        OutlinedTextField(
                            value = streamKey,
                            onValueChange = { streamKey = it },
                            label = { Text("Stream Key") },
                            leadingIcon = {
                                Icon(Icons.Outlined.Key, null, tint = TextSecondary, modifier = Modifier.size(18.dp))
                            },
                            visualTransformation = PasswordVisualTransformation(),
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                            modifier = Modifier.fillMaxWidth(),
                            colors = textFieldColors(),
                            shape = RoundedCornerShape(12.dp),
                            singleLine = true
                        )
                        Button(
                            onClick = {
                                if (rtmpUrl.isNotBlank() && streamKey.isNotBlank()) {
                                    onStreamKeySubmit(rtmpUrl, streamKey)
                                    keyEntered = true
                                }
                            },
                            modifier = Modifier.fillMaxWidth(),
                            shape = RoundedCornerShape(10.dp),
                            colors = ButtonDefaults.buttonColors(containerColor = BackgroundElevated)
                        ) {
                            Text("Save Key", color = TextPrimary)
                        }
                    }
                }
            }
        }

        // Capture source selector (Screen/Game vs Camera2 Facecam)
        Spacer(modifier = Modifier.height(14.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            TargetChip(
                label = "Screen / Game",
                selected = captureMode == CaptureMode.SCREEN,
                modifier = Modifier.weight(1f),
                onClick = { onCaptureModeSelected(CaptureMode.SCREEN) }
            )
            TargetChip(
                label = "Camera2 Facecam",
                selected = captureMode == CaptureMode.CAMERA,
                modifier = Modifier.weight(1f),
                onClick = { onCaptureModeSelected(CaptureMode.CAMERA) }
            )
        }

        Spacer(modifier = Modifier.height(24.dp))

        // Quality preset selection
        SectionHeader(icon = Icons.Outlined.VideoSettings, label = "Quality")
        Spacer(modifier = Modifier.height(10.dp))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            presets.forEach { preset ->
                PresetRow(
                    preset = preset,
                    selected = preset == selectedPreset,
                    onSelect = { onPresetSelected(preset) }
                )
            }
        }

        Spacer(modifier = Modifier.height(18.dp))

        // Phase 4A: User-unlocked FPS, Codec, Bitrate & Thermal Mode
        SectionHeader(icon = Icons.Outlined.VideoSettings, label = "Codec & Unlocked FPS (Panel: ${maxDisplayFps}Hz)")
        Spacer(modifier = Modifier.height(8.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            TargetChip(
                label = "H.264",
                selected = codecChoice == VideoCodecChoice.H264,
                modifier = Modifier.weight(1f),
                onClick = { onCodecSelected(VideoCodecChoice.H264) }
            )
            TargetChip(
                label = if (hevcSupported) "HEVC (Cooler)" else "HEVC (N/A)",
                selected = codecChoice == VideoCodecChoice.HEVC,
                modifier = Modifier.weight(1f),
                onClick = { if (hevcSupported) onCodecSelected(VideoCodecChoice.HEVC) }
            )
        }
        Spacer(modifier = Modifier.height(8.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            listOf(30, 60, 90, 120).forEach { fps ->
                TargetChip(
                    label = "${fps}fps",
                    selected = selectedFps == fps,
                    modifier = Modifier.weight(1f),
                    onClick = { onFpsSelected(fps) }
                )
            }
        }

        if (targetMode == StreamTargetMode.PC_USB || targetMode == StreamTargetMode.PC_LAN) {
            Spacer(modifier = Modifier.height(14.dp))
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(BackgroundCard)
                    .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
                    .padding(14.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text("USB / LAN Bitrate", style = MaterialTheme.typography.titleMedium)
                    Text(
                        "${customBitrateMbps} Mbps",
                        style = MaterialTheme.typography.titleMedium.copy(
                            color = AccentBlue,
                            fontWeight = FontWeight.SemiBold
                        )
                    )
                }
                Slider(
                    value = customBitrateMbps.toFloat(),
                    onValueChange = { onBitrateMbpsChanged(it.toInt()) },
                    valueRange = 5f..100f,
                    colors = SliderDefaults.colors(thumbColor = AccentBlue, activeTrackColor = AccentBlue)
                )
            }
        }

        Spacer(modifier = Modifier.height(14.dp))
        SectionHeader(icon = Icons.Outlined.VideoSettings, label = "Power / Thermal Mode")
        Spacer(modifier = Modifier.height(8.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            ThermalMode.values().forEach { mode ->
                TargetChip(
                    label = mode.label,
                    selected = thermalMode == mode,
                    modifier = Modifier.weight(1f),
                    onClick = { onThermalModeSelected(mode) }
                )
            }
        }

        Spacer(modifier = Modifier.height(24.dp))

        // Dual Audio toggles
        SectionHeader(icon = Icons.Outlined.GraphicEq, label = "Audio Tracks (48 kHz PCM)")
        Spacer(modifier = Modifier.height(10.dp))
        ToggleRow(
            icon = Icons.Outlined.GraphicEq,
            title = "Game Audio (Android 10+)",
            subtitle = "Separate AudioPlaybackCapture track",
            checked = enableGameAudio,
            onCheckedChange = onGameAudioToggle
        )
        Spacer(modifier = Modifier.height(8.dp))
        ToggleRow(
            icon = Icons.Outlined.Mic,
            title = "Microphone",
            subtitle = "Separate voice track for PC volume slider",
            checked = enableMicAudio,
            onCheckedChange = onMicAudioToggle
        )

        Spacer(modifier = Modifier.height(16.dp))

        ToggleRow(
            icon = Icons.Outlined.FiberManualRecord,
            title = "Local Recording",
            subtitle = "Save a local MP4 copy in parallel",
            checked = enableLocalRecording,
            onCheckedChange = onLocalRecordingToggle
        )

        if (error != null) {
            Spacer(modifier = Modifier.height(12.dp))
            Text(text = error, style = MaterialTheme.typography.bodyMedium, color = LiveRed)
        }

        Spacer(modifier = Modifier.height(28.dp))

        Button(
            onClick = {
                if (targetMode == StreamTargetMode.PC_LAN || targetMode == StreamTargetMode.PC_USB) {
                    onPcEndpointChanged(hostInput, portInput)
                }
                onGoLive()
            },
            enabled = canGoLive,
            modifier = Modifier
                .fillMaxWidth()
                .height(56.dp),
            shape = RoundedCornerShape(12.dp),
            colors = ButtonDefaults.buttonColors(containerColor = LiveRed)
        ) {
            Box(
                modifier = Modifier
                    .size(8.dp)
                    .background(TextPrimary, shape = RoundedCornerShape(4.dp))
            )
            Spacer(modifier = Modifier.width(10.dp))
            Text(
                text = if (targetMode == StreamTargetMode.RTMP_ONLY) "Go Live" else "Start PC Link",
                style = MaterialTheme.typography.titleMedium.copy(
                    fontWeight = FontWeight.SemiBold,
                    color = TextPrimary
                )
            )
        }
    }
}

@Composable
private fun TargetChip(
    label: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(if (selected) BackgroundCard else BackgroundElevated)
            .border(1.dp, if (selected) AccentBlue else SurfaceStroke, RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(vertical = 12.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.titleMedium.copy(
                color = if (selected) AccentBlue else TextPrimary,
                fontWeight = FontWeight.SemiBold
            )
        )
    }
}

@Composable
private fun ToggleRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(imageVector = icon, contentDescription = null, tint = AccentBlue, modifier = Modifier.size(18.dp))
        Spacer(modifier = Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(text = title, style = MaterialTheme.typography.titleMedium)
            Text(text = subtitle, style = MaterialTheme.typography.bodyMedium, color = TextSecondary)
        }
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(checkedTrackColor = AccentBlue)
        )
    }
}

@Composable
private fun PresetRow(preset: StreamPreset, selected: Boolean, onSelect: () -> Unit) {
    val borderColor = if (selected) AccentBlue else SurfaceStroke
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (selected) BackgroundCard else BackgroundElevated)
            .border(1.dp, borderColor, RoundedCornerShape(12.dp))
            .clickable(onClick = onSelect)
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = preset.label,
                style = MaterialTheme.typography.titleMedium.copy(
                    color = if (selected) AccentBlue else TextPrimary,
                    fontWeight = FontWeight.SemiBold
                )
            )
            Text(
                text = "${preset.displayResolution} - ${preset.bitrateKbps} kbps",
                style = MaterialTheme.typography.bodyMedium
            )
        }
        if (selected) {
            Icon(
                imageVector = Icons.Outlined.Check,
                contentDescription = null,
                tint = AccentBlue,
                modifier = Modifier.size(18.dp)
            )
        }
    }
}

@Composable
private fun SectionHeader(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String
) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(imageVector = icon, contentDescription = null, tint = AccentBlue, modifier = Modifier.size(16.dp))
        Spacer(modifier = Modifier.width(6.dp))
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall.copy(
                color = TextSecondary,
                fontWeight = FontWeight.SemiBold
            )
        )
    }
}

@Composable
private fun textFieldColors() = OutlinedTextFieldDefaults.colors(
    focusedBorderColor = AccentBlue,
    unfocusedBorderColor = SurfaceStroke,
    focusedLabelColor = AccentBlue,
    unfocusedLabelColor = TextSecondary,
    focusedTextColor = TextPrimary,
    unfocusedTextColor = TextPrimary,
    cursorColor = AccentBlue
)
