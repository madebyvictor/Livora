package dev.livora.ui.screens

import android.app.Activity
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.core.reliability.EndCause
import dev.livora.core.reliability.StreamState
import dev.livora.ui.components.LivoraEmblem
import dev.livora.ui.components.ObsidianHairlineDivider
import dev.livora.ui.components.ObsidianKeyValueRow
import dev.livora.ui.components.ObsidianPrimaryButton
import dev.livora.ui.components.ObsidianSecondaryButton
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary
import kotlinx.coroutines.delay

/**
 * Minimal OLED live session screen.
 * Zero pulsing dots, zero colored stamps, zero indicator circles.
 */
@Composable
fun StreamingScreen(
    streamState: StreamState,
    sessionStartMs: Long,
    measuredBitrateKbps: Long,
    rttMs: Long = 0L,
    thermalWarning: String?,
    lastError: String? = null,
    onStop: () -> Unit,
    onClipCapture: () -> Unit,
    onDismiss: () -> Unit
) {
    val context = LocalContext.current
    var uptimeSeconds by remember { mutableLongStateOf(0L) }
    val isActive = streamState !is StreamState.Ended && streamState !is StreamState.Idle

    BackHandler {
        if (isActive) {
            (context as? Activity)?.moveTaskToBack(true)
        } else {
            onDismiss()
        }
    }

    LaunchedEffect(sessionStartMs, isActive) {
        while (isActive) {
            uptimeSeconds = if (sessionStartMs > 0L) {
                ((System.currentTimeMillis() - sessionStartMs) / 1000).coerceAtLeast(0L)
            } else {
                0L
            }
            delay(1000)
        }
    }

    val statusText = when (streamState) {
        is StreamState.Live -> "LIVE"
        is StreamState.Connecting -> "CONNECTING"
        is StreamState.Degraded -> "LIVE - REDUCED"
        is StreamState.Reconnecting -> "RECONNECTING"
        is StreamState.Resumed -> "LIVE"
        is StreamState.Ended -> "ENDED"
        is StreamState.Idle -> "IDLE"
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(BackgroundDeep)
            .padding(horizontal = 24.dp, vertical = 20.dp),
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        // Top minimal wordmark + plain state text (no dot, no pulse)
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                LivoraEmblem(size = 20.dp, tint = TextSecondary)
                Spacer(modifier = Modifier.padding(start = 10.dp))
                Text(
                    text = "LIVORA",
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = TextSecondary,
                        letterSpacing = 2.6.sp,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium
                    )
                )
            }
            Text(
                text = statusText,
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextPrimary,
                    letterSpacing = 1.8.sp,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold
                )
            )
        }

        // Center calm tabular uptime
        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            Text(
                text = formatUptime(uptimeSeconds),
                style = MaterialTheme.typography.displayLarge.copy(
                    color = TextPrimary,
                    fontSize = 52.sp,
                    fontWeight = FontWeight.Light,
                    fontFeatureSettings = "tnum",
                    letterSpacing = (-1).sp
                )
            )

            if (thermalWarning != null) {
                Spacer(modifier = Modifier.height(16.dp))
                NoticeBox(thermalWarning)
            }

            if (streamState is StreamState.Reconnecting) {
                Spacer(modifier = Modifier.height(16.dp))
                NoticeBox("Reconnect attempt ${streamState.attempt} in ${streamState.nextAttemptInMs / 1000}s")
            }

            if (streamState is StreamState.Ended) {
                Spacer(modifier = Modifier.height(20.dp))
                EndedPanel(streamState.cause, lastError, onDismiss)
            }
        }

        // Bottom clean hairline metrics + actions
        Column {
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(
                label = "Bitrate",
                value = if (measuredBitrateKbps > 0) "${measuredBitrateKbps} kbps" else "--"
            )
            ObsidianHairlineDivider()
            ObsidianKeyValueRow(
                label = "Latency",
                value = if (rttMs > 0) "${rttMs} ms" else "--"
            )
            ObsidianHairlineDivider()

            if (streamState !is StreamState.Ended && streamState !is StreamState.Idle) {
                Spacer(modifier = Modifier.height(20.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    ObsidianSecondaryButton(
                        text = "Save Clip",
                        onClick = onClipCapture,
                        modifier = Modifier.weight(1f)
                    )
                    ObsidianPrimaryButton(
                        text = "Stop",
                        onClick = onStop,
                        modifier = Modifier.weight(1f)
                    )
                }
            }
        }
    }
}

@Composable
private fun NoticeBox(message: String) {
    Text(
        text = message,
        style = MaterialTheme.typography.bodyMedium.copy(
            color = TextSecondary,
            fontSize = 13.sp
        ),
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
            .padding(12.dp)
    )
}

@Composable
private fun EndedPanel(cause: EndCause, lastError: String?, onDismiss: () -> Unit) {
    val defaultMessage = when (cause) {
        EndCause.USER_STOPPED -> "Session ended."
        EndCause.MAX_RETRIES_EXHAUSTED -> "Could not reconnect after multiple attempts."
        EndCause.AUTH_REJECTED -> "Stream key rejected. Check your destination settings."
        EndCause.API_REJECTION -> "Stream rejected by the platform. Check channel status."
        EndCause.ENCODER_FATAL -> "A hardware encoder error stopped the session."
        EndCause.CONNECTION_TIMEOUT -> "Connection timed out. Check your USB cable or network."
    }
    val message = if (cause == EndCause.USER_STOPPED || lastError.isNullOrBlank()) {
        defaultMessage
    } else {
        lastError
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
            .padding(16.dp)
    ) {
        Text(
            text = "Session Ended",
            style = MaterialTheme.typography.titleMedium.copy(
                color = TextPrimary,
                fontWeight = FontWeight.SemiBold
            )
        )
        Spacer(modifier = Modifier.height(6.dp))
        Text(
            text = message,
            style = MaterialTheme.typography.bodyMedium.copy(color = TextSecondary)
        )
        Spacer(modifier = Modifier.height(14.dp))
        ObsidianPrimaryButton(text = "Done", onClick = onDismiss)
    }
}

private fun formatUptime(seconds: Long): String {
    val h = seconds / 3600
    val m = (seconds % 3600) / 60
    val s = seconds % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%02d:%02d".format(m, s)
}
