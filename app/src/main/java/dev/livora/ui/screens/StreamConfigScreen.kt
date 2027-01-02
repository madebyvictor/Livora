package dev.livora.ui.screens

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.R
import dev.livora.core.session.CaptureMode
import dev.livora.core.session.ChatFontSize
import dev.livora.core.session.ChatOverlayConfig
import dev.livora.core.session.ChatPlatform
import dev.livora.core.session.SavedStreamProfile
import dev.livora.core.session.StreamPlatform
import dev.livora.core.session.StreamPreset
import dev.livora.core.session.StreamTargetMode
import dev.livora.core.session.ThermalMode
import kotlin.math.roundToInt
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
import dev.livora.ui.theme.BackgroundElevated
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
    selectedPlatform: StreamPlatform = StreamPlatform.YOUTUBE,
    platformSaved: Map<StreamPlatform, Boolean> = emptyMap(),
    savedRtmpUrl: String = StreamPlatform.YOUTUBE.defaultUrl,
    enableLocalRecording: Boolean,
    enableOverlay: Boolean = true,
    chatConfig: ChatOverlayConfig = ChatOverlayConfig(),
    savedProfiles: List<SavedStreamProfile> = emptyList(),
    codecChoice: VideoCodecChoice = VideoCodecChoice.H264,
    hevcSupported: Boolean = false,
    selectedFps: Int = 60,
    maxDisplayFps: Int = 60,
    customBitrateMbps: Int = 45,
    thermalMode: ThermalMode = ThermalMode.BALANCED,
    onPresetSelected: (StreamPreset) -> Unit,
    onPlatformSelected: (StreamPlatform) -> Unit = {},
    onCodecSelected: (VideoCodecChoice) -> Unit = {},
    onFpsSelected: (Int) -> Unit = {},
    onBitrateMbpsChanged: (Int) -> Unit = {},
    onThermalModeSelected: (ThermalMode) -> Unit = {},
    onTargetModeSelected: (StreamTargetMode) -> Unit,
    onCaptureModeSelected: (CaptureMode) -> Unit = {},
    onPcEndpointChanged: (host: String, portText: String) -> Unit,
    onGameAudioToggle: (Boolean) -> Unit,
    onMicAudioToggle: (Boolean) -> Unit,
    onStreamKeySubmit: (rtmpUrl: String, streamKey: String) -> Boolean,
    onStreamKeyClear: () -> Unit = {},
    onLocalRecordingToggle: (Boolean) -> Unit,
    onOverlayToggle: (Boolean) -> Unit = {},
    onChatConfigChanged: (ChatOverlayConfig) -> Unit = {},
    onSaveProfile: (String) -> Unit = {},
    onApplyProfile: (SavedStreamProfile) -> Unit = {},
    onDeleteProfile: (String) -> Unit = {},
    onGoLive: () -> Unit,
    onOpenGuide: () -> Unit = {},
    onBack: () -> Unit,
    error: String? = null
) {
    val context = LocalContext.current
    var rtmpUrl by remember(selectedPlatform, savedRtmpUrl) {
        mutableStateOf(savedRtmpUrl.ifBlank { selectedPlatform.defaultUrl })
    }
    var streamKey by remember(selectedPlatform) { mutableStateOf("") }
    var showKeyText by remember(selectedPlatform) { mutableStateOf(false) }
    var isEditingKey by remember(selectedPlatform, hasStreamKey) { mutableStateOf(!hasStreamKey) }
    var hostInput by remember(pcHost) { mutableStateOf(pcHost) }
    var portInput by remember(pcPort) { mutableStateOf(pcPort.toString()) }

    BackHandler { onBack() }

    val draftReady = dev.livora.data.prefs.StreamKeyStore.isValidRtmpUrl(rtmpUrl) && streamKey.trim().isNotEmpty()

    val canGoLive = selectedPreset != null && when (targetMode) {
        StreamTargetMode.PC_USB -> true
        StreamTargetMode.PC_LAN -> hostInput.isNotBlank()
        StreamTargetMode.RTMP_ONLY -> (hasStreamKey && !isEditingKey) || draftReady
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
            Spacer(modifier = Modifier.height(16.dp))

            // Quick Saved Profiles (1-tap Instant Setup)
            var showSaveProfile by remember { mutableStateOf(false) }
            var profileNameInput by remember { mutableStateOf("") }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                ObsidianSectionLabel("Profiles")
                Text(
                    text = if (showSaveProfile) "Cancel" else "Save current",
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextPrimary,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium
                    ),
                    modifier = Modifier.clickable { showSaveProfile = !showSaveProfile }
                )
            }
            if (showSaveProfile) {
                Spacer(modifier = Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = profileNameInput,
                        onValueChange = { profileNameInput = it },
                        label = { Text("Profile name") },
                        placeholder = { Text("BGMI YouTube 1080p", fontSize = 12.sp) },
                        modifier = Modifier.weight(1f),
                        colors = textFieldColors(),
                        shape = RoundedCornerShape(8.dp),
                        singleLine = true
                    )
                    Text(
                        text = "Save",
                        style = MaterialTheme.typography.bodyMedium.copy(
                            color = if (profileNameInput.isNotBlank()) BackgroundDeep else TextSecondary,
                            fontWeight = FontWeight.SemiBold
                        ),
                        modifier = Modifier
                            .clip(RoundedCornerShape(8.dp))
                            .background(if (profileNameInput.isNotBlank()) TextPrimary else BackgroundCard)
                            .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
                            .clickable(enabled = profileNameInput.isNotBlank()) {
                                onSaveProfile(profileNameInput)
                                profileNameInput = ""
                                showSaveProfile = false
                            }
                            .padding(horizontal = 14.dp, vertical = 14.dp)
                    )
                }
            }
            if (savedProfiles.isNotEmpty()) {
                Spacer(modifier = Modifier.height(8.dp))
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    savedProfiles.forEach { profile ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(8.dp))
                                .background(BackgroundCard)
                                .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
                                .clickable { onApplyProfile(profile) }
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = profile.name,
                                    style = MaterialTheme.typography.bodyMedium.copy(
                                        color = TextPrimary,
                                        fontWeight = FontWeight.Medium
                                    )
                                )
                                val profileDest = when (profile.targetMode) {
                                    StreamTargetMode.RTMP_ONLY -> profile.platform.label
                                    StreamTargetMode.PC_USB -> "USB"
                                    StreamTargetMode.PC_LAN -> "Wi-Fi"
                                }
                                Text(
                                    text = "$profileDest  /  ${profile.fps}fps  /  ${profile.bitrateMbps}M",
                                    style = MaterialTheme.typography.bodySmall.copy(
                                        color = TextSecondary,
                                        fontSize = 11.sp
                                    )
                                )
                            }
                            Text(
                                text = "Remove",
                                style = MaterialTheme.typography.bodySmall.copy(
                                    color = TextSecondary,
                                    fontSize = 11.sp
                                ),
                                modifier = Modifier
                                    .clickable { onDeleteProfile(profile.id) }
                                    .padding(horizontal = 6.dp, vertical = 4.dp)
                            )
                        }
                    }
                }
            }
            Spacer(modifier = Modifier.height(22.dp))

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
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        ObsidianSectionLabel("Platform")
                        PlatformPickerRow(
                            selected = selectedPlatform,
                            savedMap = platformSaved,
                            onSelect = onPlatformSelected
                        )

                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(8.dp))
                                .background(BackgroundCard)
                                .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            Text(
                                text = selectedPlatform.keyHelp,
                                style = MaterialTheme.typography.bodyMedium.copy(
                                    color = TextSecondary,
                                    fontSize = 12.sp,
                                    lineHeight = 17.sp
                                )
                            )

                            if (hasStreamKey && !isEditingKey) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.SpaceBetween
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(
                                            text = "${selectedPlatform.label} key saved",
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                color = TextPrimary,
                                                fontWeight = FontWeight.Medium
                                            )
                                        )
                                        Text(
                                            text = formatServerHost(savedRtmpUrl.ifBlank { selectedPlatform.defaultUrl }),
                                            style = MaterialTheme.typography.bodySmall.copy(
                                                color = TextSecondary,
                                                fontSize = 12.sp
                                            ),
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis
                                        )
                                    }
                                    Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                                        Text(
                                            text = "Edit",
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                color = TextPrimary,
                                                fontSize = 13.sp,
                                                fontWeight = FontWeight.Medium
                                            ),
                                            modifier = Modifier.clickable { isEditingKey = true }
                                        )
                                        Text(
                                            text = "Clear",
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                color = TextSecondary,
                                                fontSize = 13.sp
                                            ),
                                            modifier = Modifier.clickable {
                                                onStreamKeyClear()
                                                streamKey = ""
                                                rtmpUrl = selectedPlatform.defaultUrl
                                                isEditingKey = true
                                            }
                                        )
                                    }
                                }
                            } else {
                                OutlinedTextField(
                                    value = rtmpUrl,
                                    onValueChange = { rtmpUrl = it },
                                    label = { Text("Server URL") },
                                    placeholder = {
                                        Text(
                                            selectedPlatform.urlPlaceholder,
                                            color = TextSecondary.copy(alpha = 0.6f),
                                            fontSize = 12.sp
                                        )
                                    },
                                    trailingIcon = {
                                        Text(
                                            text = "Paste",
                                            style = MaterialTheme.typography.bodySmall.copy(
                                                color = TextPrimary,
                                                fontSize = 12.sp,
                                                fontWeight = FontWeight.Medium
                                            ),
                                            modifier = Modifier
                                                .clickable {
                                                    readClipboardText(context)?.let { rtmpUrl = it.trim() }
                                                }
                                                .padding(horizontal = 10.dp, vertical = 6.dp)
                                        )
                                    },
                                    modifier = Modifier.fillMaxWidth(),
                                    colors = textFieldColors(),
                                    shape = RoundedCornerShape(8.dp),
                                    singleLine = true
                                )

                                if (selectedPlatform == StreamPlatform.YOUTUBE) {
                                    val isBackup = rtmpUrl.contains("backup=1", ignoreCase = true)
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.End
                                    ) {
                                        Text(
                                            text = if (isBackup) "Switch to Primary server" else "Use Backup server",
                                            style = MaterialTheme.typography.bodySmall.copy(
                                                color = TextSecondary,
                                                fontSize = 11.sp
                                            ),
                                            modifier = Modifier.clickable {
                                                rtmpUrl = if (isBackup) {
                                                    "rtmps://a.rtmps.youtube.com:443/live2"
                                                } else {
                                                    "rtmps://b.rtmps.youtube.com:443/live2?backup=1"
                                                }
                                            }
                                        )
                                    }
                                }

                                OutlinedTextField(
                                    value = streamKey,
                                    onValueChange = { streamKey = it },
                                    label = { Text("Stream Key") },
                                    visualTransformation = if (showKeyText) {
                                        VisualTransformation.None
                                    } else {
                                        PasswordVisualTransformation()
                                    },
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                                    trailingIcon = {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            modifier = Modifier.padding(end = 6.dp)
                                        ) {
                                            Text(
                                                text = if (showKeyText) "Hide" else "Show",
                                                style = MaterialTheme.typography.bodySmall.copy(
                                                    color = TextSecondary,
                                                    fontSize = 12.sp
                                                ),
                                                modifier = Modifier
                                                    .clickable { showKeyText = !showKeyText }
                                                    .padding(horizontal = 6.dp, vertical = 6.dp)
                                            )
                                            Text(
                                                text = "Paste",
                                                style = MaterialTheme.typography.bodySmall.copy(
                                                    color = TextPrimary,
                                                    fontSize = 12.sp,
                                                    fontWeight = FontWeight.Medium
                                                ),
                                                modifier = Modifier
                                                    .clickable {
                                                        readClipboardText(context)?.let { streamKey = it.trim() }
                                                    }
                                                    .padding(horizontal = 6.dp, vertical = 6.dp)
                                            )
                                        }
                                    },
                                    modifier = Modifier.fillMaxWidth(),
                                    colors = textFieldColors(),
                                    shape = RoundedCornerShape(8.dp),
                                    singleLine = true
                                )

                                ObsidianSecondaryButton(
                                    text = "Save Key",
                                    enabled = draftReady,
                                    onClick = {
                                        if (onStreamKeySubmit(rtmpUrl, streamKey)) {
                                            isEditingKey = false
                                            showKeyText = false
                                        }
                                    }
                                )
                            }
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

            // Resolution presets (clean hairline rows)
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
                    val bitrateLabel = if (preset.bitrateKbps % 1000 == 0) {
                        "${preset.bitrateKbps / 1000} Mbps"
                    } else {
                        String.format(java.util.Locale.US, "%.1f Mbps", preset.bitrateKbps / 1000f)
                    }
                    Text(
                        text = "${preset.fps} fps  /  $bitrateLabel",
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
            if (targetMode == StreamTargetMode.RTMP_ONLY) {
                ObsidianSegmentedControl(
                    options = listOf(VideoCodecChoice.H264),
                    selected = VideoCodecChoice.H264,
                    labelFor = { it.label },
                    onSelect = {}
                )
                Spacer(modifier = Modifier.height(6.dp))
                Text(
                    text = "H.264 is locked for YouTube, Kick, and Twitch RTMP compatibility.",
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextSecondary,
                        fontSize = 12.sp
                    )
                )
            } else {
                ObsidianSegmentedControl(
                    options = listOf(VideoCodecChoice.H264, VideoCodecChoice.HEVC),
                    selected = codecChoice,
                    labelFor = { it.label },
                    enabledFor = { it != VideoCodecChoice.HEVC || hevcSupported },
                    onSelect = onCodecSelected
                )
            }

            Spacer(modifier = Modifier.height(20.dp))

            // Frame rate
            ObsidianSectionLabel(
                if (targetMode == StreamTargetMode.RTMP_ONLY) {
                    "Frame Rate"
                } else {
                    "Frame Rate  (Panel ${maxDisplayFps} Hz)"
                }
            )
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = if (targetMode == StreamTargetMode.RTMP_ONLY) listOf(30, 60) else listOf(30, 60, 90, 120),
                selected = if (targetMode == StreamTargetMode.RTMP_ONLY) selectedFps.coerceAtMost(60) else selectedFps,
                labelFor = { "$it" },
                enabledFor = { fps -> fps <= 60 || fps <= maxDisplayFps },
                onSelect = onFpsSelected
            )

            Spacer(modifier = Modifier.height(16.dp))
            if (targetMode == StreamTargetMode.RTMP_ONLY) {
                val minBr = selectedPlatform.minBitrateMbps.toFloat()
                val maxBr = selectedPlatform.maxBitrateMbps.toFloat()
                val clampedBr = customBitrateMbps.toFloat().coerceIn(minBr, maxBr)
                ObsidianSliderRow(
                    label = "Bitrate (CBR)",
                    valueText = "${clampedBr.toInt()} Mbps",
                    value = clampedBr,
                    valueRange = minBr..maxBr,
                    onValueChange = { onBitrateMbpsChanged(it.roundToInt()) }
                )
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = selectedPlatform.bitrateHint,
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextSecondary,
                        fontSize = 12.sp
                    )
                )
            } else {
                ObsidianSliderRow(
                    label = "Bitrate",
                    valueText = "$customBitrateMbps Mbps",
                    value = customBitrateMbps.toFloat().coerceIn(5f, 100f),
                    valueRange = 5f..100f,
                    onValueChange = { onBitrateMbpsChanged(it.roundToInt()) }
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
            var canDrawOverlay by remember {
                mutableStateOf(Settings.canDrawOverlays(context))
            }
            val lifecycleOwner = LocalLifecycleOwner.current
            DisposableEffect(lifecycleOwner) {
                val observer = LifecycleEventObserver { _, event ->
                    if (event == Lifecycle.Event.ON_RESUME) {
                        canDrawOverlay = Settings.canDrawOverlays(context)
                    }
                }
                lifecycleOwner.lifecycle.addObserver(observer)
                onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
            }
            ObsidianToggleRow(
                title = "Floating Overlay",
                subtitle = "Movable logo button for Mic, Game Audio, Clip, Pause, Stats, and Stop",
                checked = enableOverlay,
                onCheckedChange = onOverlayToggle
            )
            if (enableOverlay && !canDrawOverlay) {
                Spacer(modifier = Modifier.height(8.dp))
                ObsidianSecondaryButton(
                    text = "Allow Display Over Other Apps",
                    onClick = {
                        val intent = Intent(
                            Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                            Uri.parse("package:${context.packageName}")
                        )
                        runCatching { context.startActivity(intent) }
                    }
                )
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = "Needed to show floating controls over your game. Controls stay invisible to viewers in single-app capture mode.",
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextSecondary,
                        fontSize = 11.sp,
                        lineHeight = 15.sp
                    )
                )
            } else if (enableOverlay) {
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = "Tip: Pick 'Share a single app' when starting so the overlay stays invisible to viewers.",
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextSecondary,
                        fontSize = 11.sp,
                        lineHeight = 15.sp
                    )
                )
            }
            Spacer(modifier = Modifier.height(6.dp))
            ObsidianHairlineDivider()

            Spacer(modifier = Modifier.height(24.dp))

            // Live Chat Overlay (Phase 2: YouTube, Kick, Twitch)
            ObsidianSectionLabel("Live Chat Overlay")
            Spacer(modifier = Modifier.height(10.dp))
            ObsidianSegmentedControl(
                options = listOf(
                    ChatPlatform.NONE,
                    ChatPlatform.YOUTUBE,
                    ChatPlatform.KICK,
                    ChatPlatform.TWITCH
                ),
                selected = chatConfig.platform,
                labelFor = { it.label },
                onSelect = { onChatConfigChanged(chatConfig.copy(platform = it)) }
            )
            if (chatConfig.platform != ChatPlatform.NONE) {
                Spacer(modifier = Modifier.height(10.dp))
                val chatInputValue = when (chatConfig.platform) {
                    ChatPlatform.YOUTUBE -> chatConfig.youtubeInput
                    ChatPlatform.KICK -> chatConfig.kickUsername
                    ChatPlatform.TWITCH -> chatConfig.twitchUsername
                    ChatPlatform.NONE -> ""
                }
                val chatLabel = when (chatConfig.platform) {
                    ChatPlatform.YOUTUBE -> "YouTube live URL or Video ID"
                    ChatPlatform.KICK -> "Kick username"
                    ChatPlatform.TWITCH -> "Twitch username"
                    ChatPlatform.NONE -> ""
                }
                OutlinedTextField(
                    value = chatInputValue,
                    onValueChange = { v ->
                        val next = when (chatConfig.platform) {
                            ChatPlatform.YOUTUBE -> chatConfig.copy(youtubeInput = v)
                            ChatPlatform.KICK -> chatConfig.copy(kickUsername = v)
                            ChatPlatform.TWITCH -> chatConfig.copy(twitchUsername = v)
                            ChatPlatform.NONE -> chatConfig
                        }
                        onChatConfigChanged(next)
                    },
                    label = { Text(chatLabel) },
                    trailingIcon = {
                        Text(
                            text = "Paste",
                            style = MaterialTheme.typography.bodySmall.copy(
                                color = TextPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium
                            ),
                            modifier = Modifier
                                .clickable {
                                    readClipboardText(context)?.trim()?.let { pasted ->
                                        val next = when (chatConfig.platform) {
                                            ChatPlatform.YOUTUBE -> chatConfig.copy(youtubeInput = pasted)
                                            ChatPlatform.KICK -> chatConfig.copy(kickUsername = pasted)
                                            ChatPlatform.TWITCH -> chatConfig.copy(twitchUsername = pasted)
                                            ChatPlatform.NONE -> chatConfig
                                        }
                                        onChatConfigChanged(next)
                                    }
                                }
                                .padding(horizontal = 10.dp, vertical = 6.dp)
                        )
                    },
                    modifier = Modifier.fillMaxWidth(),
                    colors = textFieldColors(),
                    shape = RoundedCornerShape(8.dp),
                    singleLine = true
                )
                Spacer(modifier = Modifier.height(6.dp))
                Text(
                    text = if (chatConfig.platform == ChatPlatform.YOUTUBE) {
                        val id = ChatOverlayConfig.extractYouTubeVideoId(chatConfig.youtubeInput)
                        if (id != null) "Linked Video ID: $id  (Tip: share a YouTube link to Livora anytime)"
                        else "Paste a YouTube Live link or 11-char Video ID from YouTube Studio."
                    } else {
                        "Target: ${chatConfig.displayTarget}  -- tap Chat in overlay to open; use Chat Lock for touch-through."
                    },
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextSecondary,
                        fontSize = 11.sp
                    )
                )
                Spacer(modifier = Modifier.height(10.dp))
                ObsidianSliderRow(
                    label = "Chat Opacity",
                    valueText = "${chatConfig.opacityPercent}%",
                    value = chatConfig.opacityPercent.toFloat(),
                    valueRange = 25f..95f,
                    onValueChange = { onChatConfigChanged(chatConfig.copy(opacityPercent = it.toInt())) }
                )
                Spacer(modifier = Modifier.height(8.dp))
                ObsidianSectionLabel("Chat Text Size")
                Spacer(modifier = Modifier.height(6.dp))
                ObsidianSegmentedControl(
                    options = listOf(ChatFontSize.SMALL, ChatFontSize.MEDIUM, ChatFontSize.LARGE),
                    selected = chatConfig.fontSize,
                    labelFor = { it.label },
                    onSelect = { onChatConfigChanged(chatConfig.copy(fontSize = it)) }
                )
            }

            Spacer(modifier = Modifier.height(24.dp))
        }

        if (error != null) {
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = error,
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextPrimary,
                    fontSize = 13.sp
                )
            )
        }

        Spacer(modifier = Modifier.height(12.dp))

        ObsidianPrimaryButton(
            text = if (targetMode == StreamTargetMode.RTMP_ONLY) "Go Live on ${selectedPlatform.label}" else "Start",
            enabled = canGoLive,
            onClick = {
                when (targetMode) {
                    StreamTargetMode.PC_LAN, StreamTargetMode.PC_USB -> {
                        onPcEndpointChanged(hostInput, portInput)
                    }
                    StreamTargetMode.RTMP_ONLY -> {
                        if (isEditingKey && draftReady) {
                            if (onStreamKeySubmit(rtmpUrl, streamKey)) {
                                isEditingKey = false
                                showKeyText = false
                            } else {
                                return@ObsidianPrimaryButton
                            }
                        }
                    }
                }
                onGoLive()
            }
        )
    }
}

@Composable
private fun PlatformPickerRow(
    selected: StreamPlatform,
    savedMap: Map<StreamPlatform, Boolean>,
    onSelect: (StreamPlatform) -> Unit
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        StreamPlatform.entries.forEach { platform ->
            val isSelected = platform == selected
            val isSaved = savedMap[platform] == true
            val iconRes = when (platform) {
                StreamPlatform.YOUTUBE -> R.drawable.ic_platform_youtube
                StreamPlatform.KICK -> R.drawable.ic_platform_kick
                StreamPlatform.TWITCH -> R.drawable.ic_platform_twitch
                StreamPlatform.CUSTOM -> R.drawable.ic_platform_custom
            }
            Column(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (isSelected) BackgroundElevated else BackgroundCard)
                    .border(
                        width = 1.dp,
                        color = if (isSelected) TextPrimary else SurfaceStroke,
                        shape = RoundedCornerShape(8.dp)
                    )
                    .clickable { onSelect(platform) }
                    .padding(vertical = 12.dp, horizontal = 4.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Image(
                    painter = painterResource(id = iconRes),
                    contentDescription = platform.label,
                    modifier = Modifier.size(22.dp)
                )
                Text(
                    text = platform.label,
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = if (isSelected) TextPrimary else TextSecondary,
                        fontSize = 11.sp,
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal
                    ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                if (isSaved) {
                    Text(
                        text = "Saved",
                        style = MaterialTheme.typography.bodySmall.copy(
                            color = TextSecondary,
                            fontSize = 9.sp,
                            letterSpacing = 0.4.sp
                        ),
                        maxLines = 1
                    )
                }
            }
        }
    }
}

private fun readClipboardText(context: Context): String? {
    return runCatching {
        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()
    }.getOrNull()
}

private fun formatServerHost(url: String): String {
    val clean = url.trim().removePrefix("rtmps://").removePrefix("rtmp://")
    return clean.substringBefore('/').ifBlank { url }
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
