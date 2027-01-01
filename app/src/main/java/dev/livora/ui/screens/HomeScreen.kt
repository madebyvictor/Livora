package dev.livora.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.core.probe.DeviceProfile
import dev.livora.core.probe.DeviceTier
import dev.livora.ui.components.LivoraEmblem
import dev.livora.ui.components.ObsidianHairlineDivider
import dev.livora.ui.components.ObsidianKeyValueRow
import dev.livora.ui.components.ObsidianPrimaryButton
import dev.livora.ui.components.ObsidianSectionLabel
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary

@Composable
fun HomeScreen(
    deviceProfile: DeviceProfile,
    onGoLive: () -> Unit = {},
    onOpenGuide: () -> Unit = {}
) {
    val tierText = when (deviceProfile.tier) {
        DeviceTier.FLAGSHIP -> "Flagship"
        DeviceTier.MID -> "Mid-range"
        DeviceTier.LOW -> "Entry"
    }
    val thermalText = if (deviceProfile.thermalHeadroomAfterBenchmark < 0f) {
        "Unavailable"
    } else {
        "%.2f".format(deviceProfile.thermalHeadroomAfterBenchmark)
    }
    val bitrateMbps = "%.1f Mbps".format(deviceProfile.maxValidatedBitrateBps / 1_000_000f)

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(BackgroundDeep)
            .padding(horizontal = 24.dp, vertical = 20.dp)
    ) {
        // Minimal header: emblem + wordmark | User Guide
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                LivoraEmblem(size = 24.dp, tint = TextPrimary)
                Spacer(modifier = Modifier.width(12.dp))
                Text(
                    text = "LIVORA",
                    style = MaterialTheme.typography.titleMedium.copy(
                        color = TextPrimary,
                        fontWeight = FontWeight.SemiBold,
                        letterSpacing = 3.2.sp,
                        fontSize = 15.sp
                    )
                )
            }
            Text(
                text = "Guide",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 14.sp
                ),
                modifier = Modifier
                    .clickable(onClick = onOpenGuide)
                    .padding(vertical = 6.dp, horizontal = 4.dp)
            )
        }

        Spacer(modifier = Modifier.height(36.dp))

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
        ) {
            Text(
                text = "Device",
                style = MaterialTheme.typography.displayLarge.copy(
                    color = TextPrimary,
                    fontSize = 30.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = (-0.5).sp
                )
            )
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = "Zero-watermark USB capture card and live streaming.",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 14.sp
                )
            )

            Spacer(modifier = Modifier.height(32.dp))

            ObsidianSectionLabel("Hardware Profile")
            Spacer(modifier = Modifier.height(8.dp))
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(label = "Class", value = tierText)
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(
                label = "Validated Size",
                value = "${deviceProfile.maxValidatedWidth} x ${deviceProfile.maxValidatedHeight}"
            )
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(
                label = "60 fps Support",
                value = if (deviceProfile.supports60fps) "Yes" else "No"
            )
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(label = "Max Bitrate", value = bitrateMbps)
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(label = "Encoder", value = deviceProfile.encoderName)
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(label = "Codec", value = deviceProfile.primaryCodecMime)
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(label = "Thermal Baseline", value = thermalText)
            ObsidianHairlineDivider()
        }

        Spacer(modifier = Modifier.height(16.dp))

        ObsidianPrimaryButton(
            text = "Setup Stream",
            onClick = onGoLive
        )
    }
}
