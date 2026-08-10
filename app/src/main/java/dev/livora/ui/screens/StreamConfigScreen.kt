package dev.livora.ui.screens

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
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.FiberManualRecord
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.VideoSettings
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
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
import dev.livora.core.session.StreamPreset
import dev.livora.ui.theme.AccentBlue
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundElevated
import dev.livora.ui.theme.LiveRed
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary

/**
 * Stream configuration screen — shown before going live.
 *
 * Shows only the presets the device can actually sustain (per Phase 0 probe).
 * Collects stream key + RTMP URL (or marks as already configured).
 */
@Composable
fun StreamConfigScreen(
    presets: List<StreamPreset>,
    selectedPreset: StreamPreset?,
    hasStreamKey: Boolean,
    enableLocalRecording: Boolean,
    onPresetSelected: (StreamPreset) -> Unit,
    onStreamKeySubmit: (rtmpUrl: String, streamKey: String) -> Unit,
    onLocalRecordingToggle: (Boolean) -> Unit,
    onGoLive: () -> Unit,
    onBack: () -> Unit,
    error: String? = null
) {
    var rtmpUrl by remember { mutableStateOf("rtmp://a.rtmp.youtube.com/live2") }
    var streamKey by remember { mutableStateOf("") }
    var keyEntered by remember { mutableStateOf(hasStreamKey) }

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
            text = "Configure your stream before going live.",
            style = MaterialTheme.typography.bodyMedium,
            color = TextSecondary
        )

        Spacer(modifier = Modifier.height(28.dp))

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

        Spacer(modifier = Modifier.height(24.dp))

        // Stream key
        SectionHeader(icon = Icons.Outlined.Key, label = "Stream Key")
        Spacer(modifier = Modifier.height(10.dp))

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
                Icon(
                    imageVector = Icons.Outlined.Check,
                    contentDescription = null,
                    tint = AccentBlue,
                    modifier = Modifier.size(18.dp)
                )
                Spacer(modifier = Modifier.width(10.dp))
                Text(
                    text = "Stream key saved",
                    style = MaterialTheme.typography.bodyMedium,
                    color = TextSecondary
                )
                Spacer(modifier = Modifier.weight(1f))
                Text(
                    text = "Change",
                    style = MaterialTheme.typography.labelSmall.copy(color = AccentBlue),
                    modifier = Modifier.clickable { keyEntered = false }
                )
            }
        } else {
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
            Spacer(modifier = Modifier.height(10.dp))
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
            Spacer(modifier = Modifier.height(10.dp))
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

        Spacer(modifier = Modifier.height(24.dp))

        // Local recording toggle
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(BackgroundCard)
                .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
                .padding(14.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon(
                imageVector = Icons.Outlined.FiberManualRecord,
                contentDescription = null,
                tint = LiveRed,
                modifier = Modifier.size(18.dp)
            )
            Spacer(modifier = Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "Local Recording",
                    style = MaterialTheme.typography.titleMedium
                )
                Text(
                    text = "Save a local MP4 copy in parallel",
                    style = MaterialTheme.typography.bodyMedium
                )
            }
            Switch(
                checked = enableLocalRecording,
                onCheckedChange = onLocalRecordingToggle,
                colors = SwitchDefaults.colors(checkedTrackColor = AccentBlue)
            )
        }

        if (error != null) {
            Spacer(modifier = Modifier.height(12.dp))
            Text(
                text = error,
                style = MaterialTheme.typography.bodyMedium,
                color = LiveRed
            )
        }

        Spacer(modifier = Modifier.height(32.dp))

        Button(
            onClick = onGoLive,
            enabled = selectedPreset != null && keyEntered,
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
                text = "Go Live",
                style = MaterialTheme.typography.titleMedium.copy(
                    fontWeight = FontWeight.SemiBold,
                    color = TextPrimary
                )
            )
        }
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
                text = "${preset.displayResolution} \u00b7 ${preset.bitrateKbps} kbps",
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
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = AccentBlue,
            modifier = Modifier.size(16.dp)
        )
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
