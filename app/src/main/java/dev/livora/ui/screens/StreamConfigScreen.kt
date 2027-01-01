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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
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
import androidx.compose.ui.unit.sp
import dev.livora.core.session.CaptureMode
import dev.livora.core.session.StreamPreset
import dev.livora.core.session.StreamTargetMode
import dev.livora.core.session.ThermalMode
import dev.livora.core.session.VideoCodecChoice
import dev.livora.ui.components.ObsidianHairlineDivider
import dev.livora.ui.components.ObsidianPrimaryButton
import dev.livora.ui.components.ObsidianSecondaryButton
import dev.livora.ui.components.ObsidianSectionLabel
import dev.livora.ui.components.ObsidianSegmentedControl
import dev.livora.ui.components.ObsidianSliderRow
import dev.livora.ui.components.ObsidianToggleRow
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundDeep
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
    onOpenGuide: () -> Unit = {},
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
            .background(BackgroundDeep)
            .padding(horizontal = 24.dp, vertical = 20.dp)
    ) {
        // Header
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Text(
                text = "Back",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 14.sp
                ),
                modifier = Modifier
                    .clickable(onClick = onBack)
                    .padding(vertical = 6.dp, horizontal = 2.dp)
            )
            Text(
                text = "Guide",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 14.sp
                ),
                modifier = Modifier
                    .clickable(onClick = onOpenGuide)
                    .padding(vertical = 6.dp, horizontal = 2.dp)
            )
        }

        Spacer(modifier = Modifier.height(14.dp))

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
        ) {
            Text(
                text = "Setup",
                style = MaterialTheme.typography.displayLarge.copy(
                    color = TextPrimary,
                    fontSize = 30.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = (-0.5).sp
                )
            )
            Spacer(modifier = Modifier.height(24.dp))

            // Link target
            ObsidianSectionLabel("Link")
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = listOf(
                    StreamTargetMode.PC_USB,
                    StreamTargetMode.PC_LAN,
                    StreamTargetMode.RTMP_ONLY
                ),
                selected = targetMode,
                labelFor = {
                    when (it) {
                        StreamTargetMode.PC_USB -> "USB"
                        StreamTargetMode.PC_LAN -> "Wi-Fi"
                        StreamTargetMode.RTMP_ONLY -> "RTMP"
                    }
                },
                onSelect = onTargetModeSelected
            )

            Spacer(modifier = Modifier.height(12.dp))

            when (targetMode) {
                StreamTargetMode.PC_USB -> {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(BackgroundCard)
                            .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
                            .padding(14.dp)
                    ) {
                        Text(
                            text = "Connect phone to PC with a USB data cable.",
                            style = MaterialTheme.typography.bodyMedium.copy(
                                color = TextSecondary,
                                fontSize = 13.sp
                            )
                        )
                        Spacer(modifier = Modifier.height(10.dp))
                        OutlinedTextField(
                            value = portInput,
                            onValueChange = {
                                portInput = it
                                onPcEndpointChanged(hostInput, it)
                            },
                            label = { Text("Port") },
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.fillMaxWidth(),
                            colors = textFieldColors(),
                            shape = RoundedCornerShape(8.dp),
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
                            label = { Text("PC IP Address") },
                            modifier = Modifier.fillMaxWidth(),
                            colors = textFieldColors(),
                            shape = RoundedCornerShape(8.dp),
                            singleLine = true
                        )
                        OutlinedTextField(
                            value = portInput,
                            onValueChange = {
                                portInput = it
                                onPcEndpointChanged(hostInput, it)
                            },
                            label = { Text("Port") },
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.fillMaxWidth(),
                            colors = textFieldColors(),
                            shape = RoundedCornerShape(8.dp),
                            singleLine = true
                        )
                    }
                }
                StreamTargetMode.RTMP_ONLY -> {
                    if (keyEntered) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(8.dp))
                                .background(BackgroundCard)
                                .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
                                .padding(horizontal = 14.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Text(
                                "Stream key saved",
                                style = MaterialTheme.typography.bodyMedium.copy(color = TextPrimary)
                            )
                            Text(
                                text = "Change",
                                style = MaterialTheme.typography.bodyMedium.copy(
                                    color = TextSecondary,
                                    fontWeight = FontWeight.Medium
                                ),
                                modifier = Modifier.clickable { keyEntered = false }
                            )
                        }
                    } else {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            OutlinedTextField(
                                value = rtmpUrl,
                                onValueChange = { rtmpUrl = it },
                                label = { Text("RTMP URL") },
                                modifier = Modifier.fillMaxWidth(),
                                colors = textFieldColors(),
                                shape = RoundedCornerShape(8.dp),
                                singleLine = true
                            )
                            OutlinedTextField(
                                value = streamKey,
                                onValueChange = { streamKey = it },
                                label = { Text("Stream Key") },
                                visualTransformation = PasswordVisualTransformation(),
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                                modifier = Modifier.fillMaxWidth(),
                                colors = textFieldColors(),
                                shape = RoundedCornerShape(8.dp),
                                singleLine = true
                            )
                            ObsidianSecondaryButton(
                                text = "Save Key",
                                onClick = {
                                    if (rtmpUrl.isNotBlank() && streamKey.isNotBlank()) {
                                        onStreamKeySubmit(rtmpUrl, streamKey)
                                        keyEntered = true
                                    }
                                }
                            )
                        }
                    }
                }
            }

            Spacer(modifier = Modifier.height(24.dp))

            // Source
            ObsidianSectionLabel("Source")
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = listOf(CaptureMode.SCREEN, CaptureMode.CAMERA),
                selected = captureMode,
                labelFor = { if (it == CaptureMode.SCREEN) "Screen" else "Camera" },
                onSelect = onCaptureModeSelected
            )

            Spacer(modifier = Modifier.height(24.dp))

            // Resolution presets (clean hairline rows, zero dots/check clutter)
            ObsidianSectionLabel("Resolution")
            Spacer(modifier = Modifier.height(8.dp))
            ObsidianHairlineDivider()
            presets.forEach { preset ->
                val isSelected = preset == selectedPreset
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(if (isSelected) TextPrimary else BackgroundDeep)
                        .clickable { onPresetSelected(preset) }
                        .padding(horizontal = 12.dp, vertical = 14.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = preset.displayResolution,
                        style = MaterialTheme.typography.titleMedium.copy(
                            color = if (isSelected) BackgroundDeep else TextPrimary,
                            fontSize = 15.sp,
                            fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                            fontFeatureSettings = "tnum"
                        )
                    )
                    Text(
                        text = "${preset.fps} fps  /  ${preset.bitrateKbps / 1000} Mbps",
                        style = MaterialTheme.typography.bodyMedium.copy(
                            color = if (isSelected) BackgroundDeep else TextSecondary,
                            fontSize = 13.sp,
                            fontFeatureSettings = "tnum"
                        )
                    )
                }
                ObsidianHairlineDivider()
            }

            Spacer(modifier = Modifier.height(24.dp))

            // Codec
            ObsidianSectionLabel("Codec")
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = listOf(VideoCodecChoice.H264, VideoCodecChoice.HEVC),
                selected = codecChoice,
                labelFor = { it.label },
                enabledFor = { it != VideoCodecChoice.HEVC || hevcSupported },
                onSelect = onCodecSelected
            )

            Spacer(modifier = Modifier.height(20.dp))

            // Frame rate
            ObsidianSectionLabel("Frame Rate  (Panel ${maxDisplayFps} Hz)")
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = listOf(30, 60, 90, 120),
                selected = selectedFps,
                labelFor = { "$it" },
                onSelect = onFpsSelected
            )

            if (targetMode == StreamTargetMode.PC_USB || targetMode == StreamTargetMode.PC_LAN) {
                Spacer(modifier = Modifier.height(16.dp))
                ObsidianSliderRow(
                    label = "Bitrate",
                    valueText = "$customBitrateMbps Mbps",
                    value = customBitrateMbps.toFloat(),
                    valueRange = 5f..100f,
                    onValueChange = { onBitrateMbpsChanged(it.toInt()) }
                )
            }

            Spacer(modifier = Modifier.height(20.dp))

            // Power / Thermal mode
            ObsidianSectionLabel("Power Mode")
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = listOf(
                    ThermalMode.MAX_PERFORMANCE,
                    ThermalMode.BALANCED,
                    ThermalMode.COOL_STREAM
                ),
                selected = thermalMode,
                labelFor = {
                    when (it) {
                        ThermalMode.MAX_PERFORMANCE -> "Max"
                        ThermalMode.BALANCED -> "Balanced"
                        ThermalMode.COOL_STREAM -> "Cool"
                    }
                },
                onSelect = onThermalModeSelected
            )

            Spacer(modifier = Modifier.height(24.dp))

            // Audio & Recording toggles
            ObsidianSectionLabel("Audio & Recording")
            Spacer(modifier = Modifier.height(6.dp))
            ObsidianHairlineDivider()
            ObsidianToggleRow(
                title = "Game Audio",
                subtitle = "Internal audio as a separate stereo track",
                checked = enableGameAudio,
                onCheckedChange = onGameAudioToggle
            )
            ObsidianHairlineDivider()
            ObsidianToggleRow(
                title = "Microphone",
                subtitle = "Clean voice track without call-mode filtering",
                checked = enableMicAudio,
                onCheckedChange = onMicAudioToggle
            )
            ObsidianHairlineDivider()
            ObsidianToggleRow(
                title = "Local MP4 Recording",
                subtitle = "Save a local copy alongside the stream",
                checked = enableLocalRecording,
                onCheckedChange = onLocalRecordingToggle
            )
            ObsidianHairlineDivider()

            if (error != null) {
                Spacer(modifier = Modifier.height(14.dp))
                Text(
                    text = error,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = TextPrimary,
                        fontSize = 13.sp
                    )
                )
            }

            Spacer(modifier = Modifier.height(24.dp))
        }

        Spacer(modifier = Modifier.height(12.dp))

        ObsidianPrimaryButton(
            text = if (targetMode == StreamTargetMode.RTMP_ONLY) "Go Live" else "Start",
            enabled = canGoLive,
            onClick = {
                if (targetMode == StreamTargetMode.PC_LAN || targetMode == StreamTargetMode.PC_USB) {
                    onPcEndpointChanged(hostInput, portInput)
                }
                onGoLive()
            }
        )
    }
}

@Composable
private fun textFieldColors() = OutlinedTextFieldDefaults.colors(
    focusedBorderColor = TextPrimary,
    unfocusedBorderColor = SurfaceStroke,
    focusedLabelColor = TextPrimary,
    unfocusedLabelColor = TextSecondary,
    focusedTextColor = TextPrimary,
    unfocusedTextColor = TextPrimary,
    cursorColor = TextPrimary,
    focusedContainerColor = BackgroundCard,
    unfocusedContainerColor = BackgroundCard
)
