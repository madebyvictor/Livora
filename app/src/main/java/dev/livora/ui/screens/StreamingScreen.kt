package dev.livora.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material.icons.outlined.Thermostat
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material.icons.outlined.WifiOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.core.reliability.EndCause
import dev.livora.core.reliability.StreamState
import dev.livora.ui.theme.AccentBlue
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundElevated
import dev.livora.ui.theme.LiveRed
import dev.livora.ui.theme.StatusGreen
import dev.livora.ui.theme.StatusOrange
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary
import kotlinx.coroutines.delay

/**
 * Live streaming screen — shown while a session is active.
 *
 * Displays real-time session state: uptime, stream state, thermal warning, reconnect status.
 * All values are derived from [StreamState] and session metrics — no mocks.
 *
 * This is a control surface, not a preview — the full screen is the game/content.
 * This screen should only overlay the session info the creator needs at a glance.
 */
@Composable
fun StreamingScreen(
    streamState: StreamState,
    sessionStartMs: Long,
    measuredBitrateKbps: Long,
    rttMs: Long = 0L,
    thermalWarning: String?,
    onStop: () -> Unit,
    onClipCapture: () -> Unit,
    onDismiss: () -> Unit
) {
    var uptimeSeconds by remember { mutableLongStateOf(0L) }

    LaunchedEffect(sessionStartMs) {
        while (true) {
            uptimeSeconds = if (sessionStartMs > 0L) {
                ((System.currentTimeMillis() - sessionStartMs) / 1000).coerceAtLeast(0L)
            } else {
                0L
            }
            delay(1000)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(20.dp),
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        // Top bar — stream state + uptime
        Column {
            StreamStatusBar(streamState, uptimeSeconds)

            // Thermal warning banner
            AnimatedVisibility(
                visible = thermalWarning != null,
                enter = fadeIn(),
                exit = fadeOut()
            ) {
                if (thermalWarning != null) {
                    ThermalWarningBanner(message = thermalWarning)
                }
            }

            // Reconnecting detail
            if (streamState is StreamState.Reconnecting) {
                Spacer(modifier = Modifier.height(8.dp))
                ReconnectingBanner(streamState)
            }

            // Ended reason
            if (streamState is StreamState.Ended) {
                Spacer(modifier = Modifier.height(8.dp))
                EndedBanner(streamState.cause, onDismiss)
            }
        }

        // Bottom — stats + action buttons
        Column {
            if (measuredBitrateKbps > 0) {
                StatRow(label = "Bitrate", value = "${measuredBitrateKbps} kbps")
            }
            if (rttMs > 0) {
                StatRow(label = "PC Link RTT", value = "${rttMs} ms")
            }
            StatRow(label = "Uptime", value = formatUptime(uptimeSeconds))

            Spacer(modifier = Modifier.height(16.dp))

            // Active session buttons (Clip + Stop)
            if (streamState !is StreamState.Ended && streamState !is StreamState.Idle) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Button(
                        onClick = onClipCapture,
                        modifier = Modifier
                            .weight(1f)
                            .height(52.dp),
                        shape = RoundedCornerShape(12.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = AccentBlue)
                    ) {
                        Text(
                            text = "[CLIP] Replay",
                            style = MaterialTheme.typography.titleMedium.copy(color = TextPrimary)
                        )
                    }

                    Button(
                        onClick = onStop,
                        modifier = Modifier
                            .weight(1f)
                            .height(52.dp),
                        shape = RoundedCornerShape(12.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = BackgroundCard)
                    ) {
                        Icon(
                            imageVector = Icons.Outlined.Stop,
                            contentDescription = "Stop stream",
                            tint = LiveRed,
                            modifier = Modifier.size(20.dp)
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = "End Stream",
                            style = MaterialTheme.typography.titleMedium.copy(color = LiveRed)
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun StreamStatusBar(state: StreamState, uptimeSeconds: Long) {
    val infiniteTransition = rememberInfiniteTransition(label = "live_dot")
    val dotAlpha by infiniteTransition.animateFloat(
        initialValue = 1f,
        targetValue = 0.2f,
        animationSpec = infiniteRepeatable(
            animation = tween(600, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse
        ),
        label = "dot_alpha"
    )

    val (statusText, statusColor, showDot) = when (state) {
        is StreamState.Live -> Triple("LIVE", LiveRed, true)
        is StreamState.Connecting -> Triple("CONNECTING", StatusOrange, false)
        is StreamState.Degraded -> Triple("LIVE (DEGRADED)", StatusOrange, true)
        is StreamState.Reconnecting -> Triple("RECONNECTING", StatusOrange, false)
        is StreamState.Resumed -> Triple("LIVE", LiveRed, true)
        is StreamState.Ended -> Triple("ENDED", TextSecondary, false)
        is StreamState.Idle -> Triple("IDLE", TextSecondary, false)
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (showDot) {
            Box(
                modifier = Modifier
                    .size(8.dp)
                    .alpha(dotAlpha)
                    .background(LiveRed, CircleShape)
            )
            Spacer(modifier = Modifier.width(10.dp))
        }
        Text(
            text = statusText,
            style = MaterialTheme.typography.titleMedium.copy(
                color = statusColor,
                fontWeight = FontWeight.Bold,
                letterSpacing = 1.sp
            )
        )
        Spacer(modifier = Modifier.weight(1f))
        if (state is StreamState.Live || state is StreamState.Degraded) {
            Icon(
                imageVector = Icons.Outlined.Wifi,
                contentDescription = null,
                tint = StatusGreen,
                modifier = Modifier.size(16.dp)
            )
        } else if (state is StreamState.Reconnecting) {
            Icon(
                imageVector = Icons.Outlined.WifiOff,
                contentDescription = null,
                tint = StatusOrange,
                modifier = Modifier.size(16.dp)
            )
        }
    }
}

@Composable
private fun ThermalWarningBanner(message: String) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 8.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(StatusOrange.copy(alpha = 0.12f))
            .border(1.dp, StatusOrange.copy(alpha = 0.4f), RoundedCornerShape(10.dp))
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(
            imageVector = Icons.Outlined.Thermostat,
            contentDescription = null,
            tint = StatusOrange,
            modifier = Modifier.size(16.dp)
        )
        Spacer(modifier = Modifier.width(8.dp))
        Text(
            text = message,
            style = MaterialTheme.typography.bodyMedium.copy(color = StatusOrange)
        )
    }
}

@Composable
private fun ReconnectingBanner(state: StreamState.Reconnecting) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundElevated)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(10.dp))
            .padding(12.dp)
    ) {
        Text(
            text = "Attempt ${state.attempt} — next in ${state.nextAttemptInMs / 1000}s",
            style = MaterialTheme.typography.bodyMedium
        )
    }
}

@Composable
private fun EndedBanner(cause: EndCause, onDismiss: () -> Unit) {
    val message = when (cause) {
        EndCause.USER_STOPPED -> "Stream ended by you."
        EndCause.MAX_RETRIES_EXHAUSTED -> "Could not reconnect after multiple attempts."
        EndCause.AUTH_REJECTED -> "Stream key rejected. Check your YouTube stream settings."
        EndCause.API_REJECTION -> "Stream rejected by YouTube. Check channel status."
        EndCause.ENCODER_FATAL -> "A hardware encoding error stopped the stream."
        EndCause.CONNECTION_TIMEOUT -> "Initial connection timed out. Check your network."
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(10.dp))
            .padding(14.dp)
    ) {
        Text(
            text = "Stream Ended",
            style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold)
        )
        Spacer(modifier = Modifier.height(4.dp))
        Text(text = message, style = MaterialTheme.typography.bodyMedium)
        Spacer(modifier = Modifier.height(12.dp))
        Button(
            onClick = onDismiss,
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(10.dp),
            colors = ButtonDefaults.buttonColors(containerColor = AccentBlue)
        ) {
            Text("Back", color = TextPrimary)
        }
    }
}

@Composable
private fun StatRow(label: String, value: String) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 4.dp),
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(text = label, style = MaterialTheme.typography.bodyMedium)
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium.copy(
                color = TextPrimary,
                fontWeight = FontWeight.SemiBold
            )
        )
    }
}

private fun formatUptime(seconds: Long): String {
    val h = seconds / 3600
    val m = (seconds % 3600) / 60
    val s = seconds % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}
