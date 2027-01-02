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
import dev.livora.core.update.AndroidUpdateInfo
import dev.livora.core.update.UPDATE_PAGE_URL
import dev.livora.core.update.UpdateChecker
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
 * Clean, zero-duplicate OLED Obsidian Home Screen.
 * Every destination appears exactly once with honest live credential status.
 */
@Composable
fun HomeScreen(
    deviceProfile: DeviceProfile,
    targetMode: StreamTargetMode = StreamTargetMode.PC_USB,
    selectedPlatform: StreamPlatform = StreamPlatform.YOUTUBE,
    platformSaved: Map<StreamPlatform, Boolean> = emptyMap(),
    chatConfig: ChatOverlayConfig = ChatOverlayConfig(),
    savedProfiles: List<SavedStreamProfile> = emptyList(),
    onGoLive: () -> Unit = {},
    onQuickSelectPlatform: (StreamPlatform) -> Unit = {},
    onQuickSelectUsb: () -> Unit = {},
    onApplyProfile: (SavedStreamProfile) -> Unit = {},
    onRequestMicPermission: () -> Unit = {},
    onOpenGuide: () -> Unit = {},
    onOpenTouchDeck: () -> Unit = {}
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
    var updateInfo by remember { mutableStateOf<AndroidUpdateInfo?>(null) }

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
        updateInfo = UpdateChecker.checkForUpdate()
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

    val chatSummary = when (chatConfig.platform) {
        ChatPlatform.NONE -> "Off"
        ChatPlatform.YOUTUBE -> {
            val id = ChatOverlayConfig.extractYouTubeVideoId(chatConfig.youtubeInput)
            if (id != null) "YouTube  $id" else "YouTube  Set ID"
        }
        ChatPlatform.KICK -> "Kick  ${chatConfig.displayTarget}"
        ChatPlatform.TWITCH -> "Twitch  ${chatConfig.displayTarget}"
    }

    // Bottom CTA strictly reflects whether the active target is truly ready (no contradiction!)
    val activeKeyReady = when (targetMode) {
        StreamTargetMode.PC_USB -> true
        StreamTargetMode.PC_LAN -> true
        StreamTargetMode.RTMP_ONLY -> platformSaved[selectedPlatform] == true
    }
    val bottomCtaText = when {
        targetMode == StreamTargetMode.RTMP_ONLY && !activeKeyReady -> "Set Up ${selectedPlatform.label}"
        targetMode == StreamTargetMode.RTMP_ONLY -> "Continue to ${selectedPlatform.label}"
        targetMode == StreamTargetMode.PC_USB -> "Open USB Setup"
        else -> "Open Setup"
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

        Spacer(modifier = Modifier.height(26.dp))

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
        ) {
            // Single clean headline (zero duplicated target card)
            Text(
                text = "Go Live",
                style = MaterialTheme.typography.displayLarge.copy(
                    color = TextPrimary,
                    fontSize = 32.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = (-0.6).sp
                )
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "Choose where to stream. No login, no watermarks.",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 13.5.sp
                )
            )

            Spacer(modifier = Modifier.height(24.dp))

            // Single source of truth: each destination appears exactly once
            ObsidianSectionLabel("Destinations")
            Spacer(modifier = Modifier.height(10.dp))
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                DestinationRow(
                    title = "YouTube",
                    status = if (platformSaved[StreamPlatform.YOUTUBE] == true) "Ready" else "Set up key",
                    isReady = platformSaved[StreamPlatform.YOUTUBE] == true,
                    isSelected = targetMode == StreamTargetMode.RTMP_ONLY && selectedPlatform == StreamPlatform.YOUTUBE,
                    iconRes = R.drawable.ic_platform_youtube,
                    onClick = { onQuickSelectPlatform(StreamPlatform.YOUTUBE) }
                )
                DestinationRow(
                    title = "Kick",
                    status = if (platformSaved[StreamPlatform.KICK] == true) "Ready" else "Set up key",
                    isReady = platformSaved[StreamPlatform.KICK] == true,
                    isSelected = targetMode == StreamTargetMode.RTMP_ONLY && selectedPlatform == StreamPlatform.KICK,
                    iconRes = R.drawable.ic_platform_kick,
                    onClick = { onQuickSelectPlatform(StreamPlatform.KICK) }
                )
                DestinationRow(
                    title = "Twitch",
                    status = if (platformSaved[StreamPlatform.TWITCH] == true) "Ready" else "Set up key",
                    isReady = platformSaved[StreamPlatform.TWITCH] == true,
                    isSelected = targetMode == StreamTargetMode.RTMP_ONLY && selectedPlatform == StreamPlatform.TWITCH,
                    iconRes = R.drawable.ic_platform_twitch,
                    onClick = { onQuickSelectPlatform(StreamPlatform.TWITCH) }
                )
                PcCaptureRow(
                    title = "PC Capture",
                    status = "USB / Wi-Fi",
                    isSelected = targetMode != StreamTargetMode.RTMP_ONLY,
                    onClick = onQuickSelectUsb
                )
            }

            // Saved Profiles (shown only when user has saved at least one)
            if (savedProfiles.isNotEmpty()) {
                Spacer(modifier = Modifier.height(24.dp))
                ObsidianSectionLabel("Profiles")
                Spacer(modifier = Modifier.height(8.dp))
                ObsidianHairlineDivider()
                savedProfiles.forEach { profile ->
                    val dest = when (profile.targetMode) {
                        StreamTargetMode.RTMP_ONLY -> profile.platform.label
                        StreamTargetMode.PC_USB -> "USB"
                        StreamTargetMode.PC_LAN -> "Wi-Fi"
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

            // Real System Status
            ObsidianSectionLabel("System")
            Spacer(modifier = Modifier.height(6.dp))
            ObsidianHairlineDivider()
            StatusRow(
                label = "Floating Overlay",
                value = if (canDrawOverlay) "Ready" else "Allow",
                emphasize = !canDrawOverlay,
                onClick = {
                    val intent = Intent(
                        Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                        Uri.parse("package:${context.packageName}")
                    )
                    runCatching { context.startActivity(intent) }
                }
            )
            ObsidianHairlineDivider()
            StatusRow(
                label = "Microphone",
                value = if (hasMicPermission) "Ready" else "Allow",
                emphasize = !hasMicPermission,
                onClick = onRequestMicPermission
            )
            ObsidianHairlineDivider()
            StatusRow(
                label = "Live Chat",
                value = chatSummary,
                emphasize = false,
                onClick = onGoLive
            )
            ObsidianHairlineDivider()
            StatusRow(
                label = "Saved Clips",
                value = when (clipCount) {
                    0 -> "None yet"
                    1 -> "1 clip"
                    else -> "$clipCount clips"
                },
                emphasize = false,
                onClick = null
            )
            ObsidianHairlineDivider()
            val pendingUpdate = updateInfo
            StatusRow(
                label = "App Version",
                value = if (pendingUpdate != null) "Update ${pendingUpdate.versionName}" else dev.livora.BuildConfig.VERSION_NAME,
                emphasize = pendingUpdate != null,
                onClick = {
                    val target = pendingUpdate?.downloadUrl ?: UPDATE_PAGE_URL
                    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(target))) }
                }
            )
            ObsidianHairlineDivider()
            StatusRow(
                label = "PC Touch Deck",
                value = "Remote control",
                emphasize = false,
                onClick = onOpenTouchDeck
            )
            ObsidianHairlineDivider()
            StatusRow(
                label = "Support Livora",
                value = "UPI / Ko-fi / Sponsors",
                emphasize = false,
                onClick = {
                    runCatching {
                        context.startActivity(
                            Intent(Intent.ACTION_VIEW, Uri.parse("https://livora.atlasresearchlabs.online/#support"))
                        )
                    }
                }
            )
            ObsidianHairlineDivider()

            // Collapsible Device row
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { showHardware = !showHardware }
                    .padding(vertical = 13.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "Device",
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = TextSecondary,
                        fontSize = 14.sp
                    )
                )
                Text(
                    text = if (showHardware) "Hide" else "$tierText  /  ${if (deviceProfile.supports60fps) "60 fps" else "30 fps"}",
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = TextPrimary,
                        fontSize = 13.sp,
                        fontFeatureSettings = "tnum"
                    )
                )
            }

            if (showHardware) {
                ObsidianHairlineDivider()
                ObsidianKeyValueRow(label = "Class", value = tierText)
                ObsidianHairlineDivider()
                ObsidianKeyValueRow(
                    label = "Validated Size",
                    value = "${deviceProfile.maxValidatedWidth} x ${deviceProfile.maxValidatedHeight}"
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
            } else {
                ObsidianHairlineDivider()
            }

            Spacer(modifier = Modifier.height(16.dp))
        }

        Spacer(modifier = Modifier.height(12.dp))
        ObsidianPrimaryButton(
            text = bottomCtaText,
            onClick = onGoLive
        )
    }
}

@Composable
private fun DestinationRow(
    title: String,
    status: String,
    isReady: Boolean,
    isSelected: Boolean,
    iconRes: Int,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundCard)
            .border(
                width = 1.dp,
                color = if (isSelected) TextPrimary else SurfaceStroke,
                shape = RoundedCornerShape(10.dp)
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Image(
            painter = painterResource(id = iconRes),
            contentDescription = title,
            modifier = Modifier.size(24.dp)
        )
        Spacer(modifier = Modifier.width(14.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium.copy(
                color = TextPrimary,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold
            ),
            modifier = Modifier.weight(1f)
        )
        Text(
            text = status,
            style = MaterialTheme.typography.bodySmall.copy(
                color = if (isReady) TextPrimary else TextSecondary,
                fontSize = 12.5.sp,
                fontWeight = if (isReady) FontWeight.Medium else FontWeight.Normal
            )
        )
    }
}

@Composable
private fun PcCaptureRow(
    title: String,
    status: String,
    isSelected: Boolean,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundCard)
            .border(
                width = 1.dp,
                color = if (isSelected) TextPrimary else SurfaceStroke,
                shape = RoundedCornerShape(10.dp)
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        LivoraEmblem(size = 24.dp, tint = TextPrimary)
        Spacer(modifier = Modifier.width(14.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium.copy(
                color = TextPrimary,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold
            ),
            modifier = Modifier.weight(1f)
        )
        Text(
            text = status,
            style = MaterialTheme.typography.bodySmall.copy(
                color = TextSecondary,
                fontSize = 12.5.sp
            )
        )
    }
}

@Composable
private fun StatusRow(
    label: String,
    value: String,
    emphasize: Boolean,
    onClick: (() -> Unit)?
) {
    val baseMod = Modifier.fillMaxWidth()
    val rowMod = if (onClick != null) baseMod.clickable(onClick = onClick) else baseMod
    Row(
        modifier = rowMod.padding(vertical = 13.dp),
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
                fontSize = 13.5.sp,
                fontWeight = if (emphasize) FontWeight.SemiBold else FontWeight.Normal,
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
            @Suppress("DEPRECATION")
            val dir = java.io.File(
                android.os.Environment.getExternalStoragePublicDirectory(android.os.Environment.DIRECTORY_MOVIES),
                "Livora/Clips"
            )
            if (!dir.exists()) return 0
            dir.listFiles { f -> f.extension.equals("mp4", ignoreCase = true) }?.size ?: 0
        }
    }.getOrDefault(0)
}
