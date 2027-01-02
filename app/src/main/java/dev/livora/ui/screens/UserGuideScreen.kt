package dev.livora.ui.screens

import androidx.activity.compose.BackHandler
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
import dev.livora.ui.components.ObsidianHairlineDivider
import dev.livora.ui.components.ObsidianSectionLabel
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary

/**
 * Built-in offline User Guide rendered in pure OLED monochrome.
 */
@Composable
fun UserGuideScreen(onBack: () -> Unit) {
    BackHandler { onBack() }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(BackgroundDeep)
            .padding(horizontal = 24.dp, vertical = 20.dp)
    ) {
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
                text = "USER GUIDE",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 11.sp,
                    letterSpacing = 1.6.sp
                )
            )
        }

        Spacer(modifier = Modifier.height(14.dp))

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
        ) {
            Text(
                text = "Guide",
                style = MaterialTheme.typography.displayLarge.copy(
                    color = TextPrimary,
                    fontSize = 30.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = (-0.5).sp
                )
            )
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = "Offline reference for USB capture, audio, OBS, and performance.",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 14.sp
                )
            )

            Spacer(modifier = Modifier.height(28.dp))

            GuideSection(
                title = "1. USB Plug-and-Play",
                body = "Enable Developer Options and USB Debugging on your phone. Connect to your Windows PC using a USB-C to C or rear USB 3.x data cable. Open Livora on Windows -- it sets up the tunnel automatically and launches capture on your phone."
            )
            GuideSection(
                title = "2. Single-App Privacy Mode",
                body = "When Android asks what to share, choose 'A single app' and pick your game. Notifications, chats, and home screens stay hidden. In USB/LAN PC capture mode, Livora resizes cleanly between portrait and landscape automatically; direct RTMP keeps a fixed 16:9 canvas for YouTube, Kick, and Twitch compatibility."
            )
            GuideSection(
                title = "3. Crisp Stereo Audio (Bluetooth Headphones)",
                body = "If Bluetooth headphones connected to your laptop sound like a muffled phone call with no left/right separation, Windows is using the headset Hands-Free mic profile. Open Windows Sound settings: set Output to Headphones (Stereo) and Input to your laptop Microphone Array. Optionally disable the Bluetooth Headset mic in mmsys.cpl -> Recording."
            )
            GuideSection(
                title = "4. Codec, FPS & Bitrate",
                body = "In USB/LAN PC capture mode, H.264 gives maximum compatibility while HEVC (H.265) delivers sharper detail at lower bitrate and supports 30, 60, 90, or 120 fps depending on your phone hardware (30 to 45 Mbps ideal; up to 100 Mbps for flagship hardware). Direct RTMP locks H.264 and max 60 fps for platform compatibility."
            )
            GuideSection(
                title = "5. Power Modes",
                body = "Max keeps your chosen bitrate and only warns if thermal limits are exceeded. Balanced reduces bitrate if the phone gets hot. Cool steps bitrate down earlier and warns you to drop to 30 fps if temperatures keep climbing."
            )
            GuideSection(
                title = "6. Direct Live Streaming (YouTube, Kick, Twitch)",
                body = "In Setup, select Link -> RTMP, then tap YouTube, Kick, Twitch, or Custom. No PC is required.\n\nYouTube: Server URL is pre-filled (rtmps://a.rtmps.youtube.com:443/live2). Open YouTube Studio -> Go Live -> Stream, copy your Stream Key, paste it in Livora, and tap Go Live. Use 'Use Backup server' if your primary server ever drops.\n\nKick: Kick assigns a unique server URL to every account. Open Kick.com -> Creator Dashboard -> Settings -> Stream, then copy both the Stream URL (rtmps://...) and Stream Key into Livora. Keep bitrate at 6 to 8 Mbps CBR.\n\nTwitch: Server URL is pre-filled (rtmps://ingest.global-contribute.live-video.net/app). Open Twitch Creator Dashboard -> Settings -> Stream and paste your Primary Stream Key. Keep bitrate at 6 to 8 Mbps CBR.\n\nAll keys are stored encrypted with Android Keystore and are never written to logs. H.264, 48 kHz stereo AAC-LC audio, and 2-second keyframes are applied automatically for RTMP compatibility."
            )
            GuideSection(
                title = "7. Floating Overlay, Live Chat & Quick Controls",
                body = "Enable Floating Overlay in Setup and grant 'Display over other apps'. While streaming, a small round floating Livora button appears that you can drag and place anywhere (remembered separately for portrait and landscape). Tap it to open quick controls and tap anywhere outside the panel to close it.\n\nControls: Mic, Game Audio (mutes outgoing game sound without muting your headphones), Clip (saves up to the last 30s / 48 MB, video-only), Pause (shows a STREAM PAUSED / BE RIGHT BACK slate and mutes both audio tracks), Stats (touch-through strip with uptime, Mbps, FPS, and battery temperature), Chat, Chat Lock/Move, More (live Mic/Game gain, emergency bitrate step, chat opacity), and 2-tap Stop.\n\nLive Chat: Configure YouTube (paste live URL/Video ID or share any YouTube link straight to Livora), Kick username, or Twitch username in Setup. When Chat Lock is on, 100% of game touches pass right through the chat box. Switch to Chat Move to drag or resize it.\n\nInstant Setup: Save reusable Profiles at the top of Setup and add the Livora Quick Settings tile in Android's shade for one-tap access. Pick 'Share a single app' so the overlay stays completely invisible to viewers."
            )
            GuideSection(
                title = "8. OBS Studio & PC Multistream",
                body = "On Windows, capture the Livora window with Window Capture (press Tab to hide Menu and H to hide Stats). You can also relay your phone stream to multiple RTMP/RTMPS/SRT platforms at once from Menu -> Multistream on PC."
            )
            GuideSection(
                title = "9. Windows Keyboard Shortcuts",
                body = "PC Studio:\nF9: toggle Low-RAM Game Mode\nF8: start/stop local recording\nCtrl+Shift+F10: save Instant Replay clip (while focused)\nF1: toggle User Guide\nF11: toggle Fullscreen\nEsc: close User Guide / exit Fullscreen\n\nPhone Capture:\nTab: toggle Menu drawer\nH: toggle Stats overlay\nR: rotate preview 90 degrees\nCtrl+Shift+F9: save 60-second Instant Replay clip\nF1: toggle User Guide\nF11: toggle Fullscreen"
            )
            GuideSection(
                title = "10. Stopping Cleanly",
                body = "Tap Stop inside Livora, from the Android notification shade, or double-tap Stop inside the floating overlay. All three stop encoding, release audio, remove the overlay, and close the connection cleanly. Pressing Back while live keeps your stream running in the background."
            )

            Spacer(modifier = Modifier.height(24.dp))
        }
    }
}

@Composable
private fun GuideSection(title: String, body: String) {
    Column(modifier = Modifier.fillMaxWidth()) {
        ObsidianHairlineDivider()
        Spacer(modifier = Modifier.height(16.dp))
        ObsidianSectionLabel(title)
        Spacer(modifier = Modifier.height(8.dp))
        Text(
            text = body,
            style = MaterialTheme.typography.bodyMedium.copy(
                color = TextPrimary,
                fontSize = 14.sp,
                lineHeight = 21.sp
            )
        )
        Spacer(modifier = Modifier.height(16.dp))
    }
}
