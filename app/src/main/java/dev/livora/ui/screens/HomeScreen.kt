package dev.livora.ui.screens

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.provider.Settings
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.livora.R
import dev.livora.core.probe.DeviceProfile
import dev.livora.core.probe.DeviceTier
import dev.livora.core.session.ChatOverlayConfig
import dev.livora.core.session.ChatPlatform
import dev.livora.core.session.SavedStreamProfile
import dev.livora.core.session.StreamPlatform
import dev.livora.core.session.StreamTargetMode
import dev.livora.ui.components.LivoraEmblem
import dev.livora.ui.components.ObsidianHairlineDivider
import dev.livora.ui.components.ObsidianKeyValueRow
import dev.livora.ui.components.ObsidianPrimaryButton
import dev.livora.ui.components.ObsidianSectionLabel
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Action-first OLED Obsidian Home Screen launcher.
 * All statuses, counts, and specs are derived from live system APIs and real user prefs.
 */
@Composable
fun HomeScreen(
    deviceProfile: DeviceProfile,
    targetMode: StreamTargetMode = StreamTargetMode.PC_USB,
    selectedPlatform: StreamPlatform = StreamPlatform.YOUTUBE,
    platformSaved: Map<StreamPlatform, Boolean> = emptyMap(),
    chatConfig: ChatOverlayConfig = ChatOverlayConfig(),
    savedProfiles: List<SavedStreamProfile> = emptyList(),
    resolutionLabel: String = "",
    fpsLabel: Int = 60,
    bitrateMbps: Int = 45,
    codecLabel: String = "H.264",
    onGoLive: () -> Unit = {},
    onQuickSelectPlatform: (StreamPlatform) -> Unit = {},
    onQuickSelectUsb: () -> Unit = {},
    onApplyProfile: (SavedStreamProfile) -> Unit = {},
    onRequestMicPermission: () -> Unit = {},
    onOpenGuide: () -> Unit = {}
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    var canDrawOverlay by remember { mutableStateOf(Settings.canDrawOverlays(context)) }
    var hasMicPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        )
    }
    var clipCount by remember { mutableIntStateOf(0) }
    var showHardware by remember { mutableStateOf(false) }

    // Refresh real permissions on resume (after returning from Android Settings)
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                canDrawOverlay = Settings.canDrawOverlays(context)
                hasMicPermission = ContextCompat.checkSelfPermission(
                    context, Manifest.permission.RECORD_AUDIO
                ) == PackageManager.PERMISSION_GRANTED
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    LaunchedEffect(Unit) {
        clipCount = withContext(Dispatchers.IO) { querySavedClipCount(context) }
    }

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
    val maxBitrateText = "%.1f Mbps".format(deviceProfile.maxValidatedBitrateBps / 1_000_000f)

    val activeTitle = when (targetMode) {
        StreamTargetMode.PC_USB -> "USB Capture Card"
        StreamTargetMode.PC_LAN -> "Wi-Fi PC Link"
        StreamTargetMode.RTMP_ONLY -> "${selectedPlatform.label} Live"
    }
    val effectiveRes = resolutionLabel.ifBlank {
        "${deviceProfile.maxValidatedWidth}x${deviceProfile.maxValidatedHeight}"
    }
    val effectiveCodec = if (targetMode == StreamTargetMode.RTMP_ONLY) "H.264" else codecLabel
    val configSummary = "$effectiveRes  /  ${fpsLabel} fps  /  ${bitrateMbps} Mbps  /  $effectiveCodec"

    val chatSummary = when (chatConfig.platform) {
        ChatPlatform.NONE -> "Off"
        ChatPlatform.YOUTUBE -> {
            val id = ChatOverlayConfig.extractYouTubeVideoId(chatConfig.youtubeInput)
            if (id != null) "YouTube  $id" else "YouTube  Set ID"
        }
        ChatPlatform.KICK -> "Kick  ${chatConfig.displayTarget}"
        ChatPlatform.TWITCH -> "Twitch  ${chatConfig.displayTarget}"
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(BackgroundDeep)
            .padding(horizontal = 24.dp, vertical = 20.dp)
    ) {
        // Minimal header: emblem + wordmark | Guide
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

        Spacer(modifier = Modifier.height(22.dp))

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
        ) {
            // Hero Studio Launch Card (action-first, zero clutter)
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(BackgroundCard)
                    .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
                    .padding(20.dp)
            ) {
                ObsidianSectionLabel("Ready")
                Spacer(modifier = Modifier.height(8.dp))
                Text(
                    text = activeTitle,
                    style = MaterialTheme.typography.displayLarge.copy(
                        color = TextPrimary,
                        fontSize = 28.sp,
                        fontWeight = FontWeight.SemiBold,
                        letterSpacing = (-0.5).sp
                    )
                )
                Spacer(modifier = Modifier.height(6.dp))
                Text(
                    text = configSummary,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = TextSecondary,
                        fontSize = 13.sp,
                        fontFeatureSettings = "tnum"
                    )
                )
                Spacer(modifier = Modifier.height(18.dp))
                ObsidianPrimaryButton(
                    text = "Open Setup",
                    onClick = onGoLive
                )
            }

            Spacer(modifier = Modifier.height(24.dp))

            // Quick Launch Destinations (2x2 real-icon grid)
            ObsidianSectionLabel("Destinations")
            Spacer(modifier = Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                QuickDestinationTile(
                    title = "YouTube",
                    subtitle = if (platformSaved[StreamPlatform.YOUTUBE] == true) "Key saved" else "Set up key",
                    iconRes = R.drawable.ic_platform_youtube,
                    modifier = Modifier.weight(1f),
                    onClick = { onQuickSelectPlatform(StreamPlatform.YOUTUBE) }
                )
                QuickDestinationTile(
                    title = "Kick",
                    subtitle = if (platformSaved[StreamPlatform.KICK] == true) "Key saved" else "Set up key",
                    iconRes = R.drawable.ic_platform_kick,
                    modifier = Modifier.weight(1f),
                    onClick = { onQuickSelectPlatform(StreamPlatform.KICK) }
                )
            }
            Spacer(modifier = Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                QuickDestinationTile(
                    title = "Twitch",
                    subtitle = if (platformSaved[StreamPlatform.TWITCH] == true) "Key saved" else "Set up key",
                    iconRes = R.drawable.ic_platform_twitch,
                    modifier = Modifier.weight(1f),
                    onClick = { onQuickSelectPlatform(StreamPlatform.TWITCH) }
                )
                QuickPcCaptureTile(
                    title = "PC Capture",
                    subtitle = "USB / Wi-Fi",
                    modifier = Modifier.weight(1f),
                    onClick = onQuickSelectUsb
                )
            }

            // Saved Profiles (only shown when user has saved at least one)
            if (savedProfiles.isNotEmpty()) {
                Spacer(modifier = Modifier.height(24.dp))
                ObsidianSectionLabel("Saved Profiles")
                Spacer(modifier = Modifier.height(8.dp))
                ObsidianHairlineDivider()
                savedProfiles.forEach { profile ->
                    val dest = if (profile.targetMode == StreamTargetMode.RTMP_ONLY) {
                        profile.platform.label
                    } else if (profile.targetMode == StreamTargetMode.PC_USB) {
                        "USB"
                    } else {
                        "Wi-Fi"
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { onApplyProfile(profile) }
                            .padding(vertical = 13.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = profile.name,
                            style = MaterialTheme.typography.bodyMedium.copy(
                                color = TextPrimary,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.Medium
                            ),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f)
                        )
                        Text(
                            text = "$dest  /  ${profile.fps}fps  /  ${profile.bitrateMbps}M",
                            style = MaterialTheme.typography.bodySmall.copy(
                                color = TextSecondary,
                                fontSize = 12.sp,
                                fontFeatureSettings = "tnum"
                            )
                        )
                    }
                    ObsidianHairlineDivider()
                }
            }

            Spacer(modifier = Modifier.height(24.dp))

            // Real System Readiness Checklist
            ObsidianSectionLabel("Readiness")
            Spacer(modifier = Modifier.height(8.dp))
            ObsidianHairlineDivider()
            ReadinessRow(
                label = "Floating Overlay",
                value = if (canDrawOverlay) "Ready" else "Allow",
                actionable = !canDrawOverlay,
                onClick = {
                    val intent = Intent(
                        Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                        Uri.parse("package:${context.packageName}")
                    )
                    runCatching { context.startActivity(intent) }
                }
            )
            ObsidianHairlineDivider()
            ReadinessRow(
                label = "Microphone",
                value = if (hasMicPermission) "Ready" else "Allow",
                actionable = !hasMicPermission,
                onClick = onRequestMicPermission
            )
            ObsidianHairlineDivider()
            ReadinessRow(
                label = "Live Chat",
                value = chatSummary,
                actionable = false,
                onClick = onGoLive
            )
            ObsidianHairlineDivider()
            ReadinessRow(
                label = "Saved Clips",
                value = when (clipCount) {
                    0 -> "None yet"
                    1 -> "1 clip"
                    else -> "$clipCount clips"
                },
                actionable = false,
                onClick = {}
            )
            ObsidianHairlineDivider()

            Spacer(modifier = Modifier.height(20.dp))

            // Collapsible Hardware Profile (moved out of the hero spotlight!)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { showHardware = !showHardware }
                    .padding(vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    ObsidianSectionLabel("Device")
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = "$tierText  /  ${deviceProfile.maxValidatedWidth}x${deviceProfile.maxValidatedHeight}  /  ${if (deviceProfile.supports60fps) "60 fps" else "30 fps"}",
                        style = MaterialTheme.typography.bodySmall.copy(
                            color = TextSecondary,
                            fontSize = 12.sp,
                            fontFeatureSettings = "tnum"
                        )
                    )
                }
                Text(
                    text = if (showHardware) "Hide" else "Details",
                    style = MaterialTheme.typography.bodySmall.copy(
                        color = TextPrimary,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium
                    )
                )
            }

            if (showHardware) {
                Spacer(modifier = Modifier.height(4.dp))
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
                ObsidianKeyValueRow(label = "Max Bitrate", value = maxBitrateText)
                ObsidianHairlineDivider()
                ObsidianKeyValueRow(label = "Encoder", value = deviceProfile.encoderName)
                ObsidianHairlineDivider()
                ObsidianKeyValueRow(label = "Codec", value = deviceProfile.primaryCodecMime)
                ObsidianHairlineDivider()
                ObsidianKeyValueRow(label = "Thermal Baseline", value = thermalText)
                ObsidianHairlineDivider()
            }

            Spacer(modifier = Modifier.height(16.dp))
        }
    }
}

@Composable
private fun QuickDestinationTile(
    title: String,
    subtitle: String,
    iconRes: Int,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(14.dp)
    ) {
        Image(
            painter = painterResource(id = iconRes),
            contentDescription = title,
            modifier = Modifier.size(22.dp)
        )
        Spacer(modifier = Modifier.height(12.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium.copy(
                color = TextPrimary,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Spacer(modifier = Modifier.height(2.dp))
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodySmall.copy(
                color = TextSecondary,
                fontSize = 12.sp
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun QuickPcCaptureTile(
    title: String,
    subtitle: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(14.dp)
    ) {
        LivoraEmblem(size = 22.dp, tint = TextPrimary)
        Spacer(modifier = Modifier.height(12.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium.copy(
                color = TextPrimary,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Spacer(modifier = Modifier.height(2.dp))
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodySmall.copy(
                color = TextSecondary,
                fontSize = 12.sp
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun ReadinessRow(
    label: String,
    value: String,
    actionable: Boolean,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(vertical = 13.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium.copy(
                color = TextSecondary,
                fontSize = 14.sp
            )
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium.copy(
                color = TextPrimary,
                fontSize = 14.sp,
                fontWeight = if (actionable) FontWeight.SemiBold else FontWeight.Normal,
                fontFeatureSettings = "tnum"
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

private fun querySavedClipCount(context: Context): Int {
    return runCatching {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val projection = arrayOf(MediaStore.Video.Media._ID)
            val selection = "${MediaStore.Video.Media.RELATIVE_PATH} LIKE ?"
            val args = arrayOf("%Livora/Clips%")
            context.contentResolver.query(
                MediaStore.Video.Media.EXTERNAL_CONTENT_URI,
                projection,
                selection,
                args,
                null
            )?.use { it.count } ?: 0
        } else {
            val dir = context.getExternalFilesDir("clips") ?: return 0
            dir.listFiles { f -> f.extension.equals("mp4", ignoreCase = true) }?.size ?: 0
        }
    }.getOrDefault(0)
}
