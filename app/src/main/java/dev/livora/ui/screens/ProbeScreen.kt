package dev.livora.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.ui.components.LivoraEmblem
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary

@Composable
fun ProbeScreen(error: String? = null) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(BackgroundDeep)
            .padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center
    ) {
        LivoraEmblem(size = 56.dp, tint = TextPrimary)
        Spacer(modifier = Modifier.height(20.dp))
        Text(
            text = "LIVORA",
            style = MaterialTheme.typography.headlineMedium.copy(
                color = TextPrimary,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 4.sp,
                fontSize = 20.sp
            )
        )
        Spacer(modifier = Modifier.height(24.dp))
        if (error == null) {
            LinearProgressIndicator(
                modifier = Modifier
                    .width(120.dp)
                    .height(2.dp),
                color = TextPrimary,
                trackColor = SurfaceStroke
            )
            Spacer(modifier = Modifier.height(14.dp))
            Text(
                text = "Checking hardware encoder",
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextSecondary,
                    fontSize = 13.sp
                )
            )
        } else {
            Text(
                text = "Hardware check failed",
                style = MaterialTheme.typography.titleMedium.copy(color = TextPrimary)
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = error,
                style = MaterialTheme.typography.bodyMedium.copy(color = TextSecondary),
                textAlign = TextAlign.Center
            )
        }
    }
}
