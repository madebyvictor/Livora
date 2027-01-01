package dev.livora.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.livora.ui.theme.BackgroundCard
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.BackgroundElevated
import dev.livora.ui.theme.SurfaceStroke
import dev.livora.ui.theme.SurfaceStrokeStrong
import dev.livora.ui.theme.TextDisabled
import dev.livora.ui.theme.TextPrimary
import dev.livora.ui.theme.TextSecondary

/**
 * Pure monochrome Greek Lambda-Aperture vector emblem.
 * Crisp at every scale from 18dp wordmark to 96dp splash mark.
 */
@Composable
fun LivoraEmblem(
    modifier: Modifier = Modifier,
    size: Dp = 24.dp,
    tint: Color = TextPrimary
) {
    Canvas(modifier = modifier.size(size)) {
        val w = this.size.width
        val h = this.size.height
        val inset = w * 0.08f
        val cut = w * 0.16f

        val frame = Path().apply {
            moveTo(inset + cut, inset)
            lineTo(w - inset - cut, inset)
            lineTo(w - inset, inset + cut)
            lineTo(w - inset, h - inset - cut)
            lineTo(w - inset - cut, h - inset)
            lineTo(inset + cut, h - inset)
            lineTo(inset, h - inset - cut)
            lineTo(inset, inset + cut)
            close()
        }
        drawPath(
            path = frame,
            color = tint,
            style = Stroke(width = w * 0.055f, join = StrokeJoin.Miter)
        )

        val lambda = Path().apply {
            moveTo(w * 0.50f, h * 0.27f)
            lineTo(w * 0.74f, h * 0.74f)
            lineTo(w * 0.64f, h * 0.74f)
            lineTo(w * 0.50f, h * 0.45f)
            lineTo(w * 0.36f, h * 0.74f)
            lineTo(w * 0.26f, h * 0.74f)
            close()
        }
        drawPath(path = lambda, color = tint)

        val baseBar = Path().apply {
            moveTo(w * 0.40f, h * 0.70f)
            lineTo(w * 0.60f, h * 0.70f)
            lineTo(w * 0.60f, h * 0.74f)
            lineTo(w * 0.40f, h * 0.74f)
            close()
        }
        drawPath(path = baseBar, color = tint)
    }
}

@Composable
fun ObsidianSectionLabel(
    text: String,
    modifier: Modifier = Modifier
) {
    Text(
        text = text.uppercase(),
        style = MaterialTheme.typography.labelSmall.copy(
            color = TextSecondary,
            fontSize = 11.sp,
            fontWeight = FontWeight.Medium,
            letterSpacing = 1.4.sp
        ),
        modifier = modifier
    )
}

@Composable
fun ObsidianHairlineDivider(modifier: Modifier = Modifier) {
    HorizontalDivider(
        modifier = modifier,
        thickness = 1.dp,
        color = SurfaceStroke
    )
}

/**
 * Monochrome flat segmented control: selected item flips to solid Marble (#F5F3EE)
 * with Obsidian (#000000) text. Zero indicator dots or colored badges.
 */
@Composable
fun <T> ObsidianSegmentedControl(
    options: List<T>,
    selected: T,
    labelFor: (T) -> String,
    enabledFor: (T) -> Boolean = { true },
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(BackgroundCard)
            .border(1.dp, SurfaceStroke, RoundedCornerShape(8.dp))
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        options.forEach { option ->
            val isSelected = option == selected
            val isEnabled = enabledFor(option)
            val bg by animateColorAsState(
                targetValue = if (isSelected) TextPrimary else Color.Transparent,
                animationSpec = tween(140),
                label = "seg_bg"
            )
            val fg = when {
                isSelected -> BackgroundDeep
                !isEnabled -> TextDisabled
                else -> TextSecondary
            }
            Box(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(6.dp))
                    .background(bg)
                    .clickable(enabled = isEnabled) { onSelect(option) }
                    .padding(vertical = 10.dp, horizontal = 4.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    text = labelFor(option),
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = fg,
                        fontSize = 13.sp,
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium
                    ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}

/**
 * Minimal architectural monochrome toggle switch.
 */
@Composable
fun ObsidianToggle(
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier
) {
    val trackColor by animateColorAsState(
        targetValue = if (checked) TextPrimary else BackgroundElevated,
        animationSpec = tween(140),
        label = "toggle_track"
    )
    val thumbColor by animateColorAsState(
        targetValue = if (checked) BackgroundDeep else TextSecondary,
        animationSpec = tween(140),
        label = "toggle_thumb"
    )
    val borderColor = if (checked) TextPrimary else SurfaceStrokeStrong
    val thumbOffset by animateDpAsState(
        targetValue = if (checked) 20.dp else 2.dp,
        animationSpec = tween(140),
        label = "toggle_offset"
    )

    Box(
        modifier = modifier
            .size(width = 44.dp, height = 24.dp)
            .clip(CircleShape)
            .background(trackColor)
            .border(1.dp, borderColor, CircleShape)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null
            ) { onCheckedChange(!checked) },
        contentAlignment = Alignment.CenterStart
    ) {
        Box(
            modifier = Modifier
                .offset(x = thumbOffset)
                .size(18.dp)
                .background(thumbColor, CircleShape)
        )
    }
}

@Composable
fun ObsidianToggleRow(
    title: String,
    subtitle: String? = null,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium.copy(
                    color = TextPrimary,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Medium
                )
            )
            if (!subtitle.isNullOrBlank()) {
                Spacer(modifier = Modifier.height(2.dp))
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        color = TextSecondary,
                        fontSize = 13.sp
                    )
                )
            }
        }
        Spacer(modifier = Modifier.width(12.dp))
        ObsidianToggle(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
fun ObsidianKeyValueRow(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    valueColor: Color = TextPrimary
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 12.dp),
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
        Spacer(modifier = Modifier.width(16.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium.copy(
                color = valueColor,
                fontSize = 14.sp,
                fontWeight = FontWeight.Medium,
                fontFeatureSettings = "tnum"
            ),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun ObsidianSliderRow(
    label: String,
    valueText: String,
    value: Float,
    valueRange: ClosedFloatingPointRange<Float>,
    onValueChange: (Float) -> Unit,
    modifier: Modifier = Modifier
) {
    Column(modifier = modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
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
                text = valueText,
                style = MaterialTheme.typography.bodyMedium.copy(
                    color = TextPrimary,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFeatureSettings = "tnum"
                )
            )
        }
        Slider(
            value = value,
            onValueChange = onValueChange,
            valueRange = valueRange,
            colors = SliderDefaults.colors(
                thumbColor = TextPrimary,
                activeTrackColor = TextPrimary,
                inactiveTrackColor = SurfaceStroke,
                activeTickColor = Color.Transparent,
                inactiveTickColor = Color.Transparent
            )
        )
    }
}

@Composable
fun ObsidianPrimaryButton(
    text: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    modifier: Modifier = Modifier
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(52.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (enabled) TextPrimary else BackgroundElevated)
            .border(
                width = 1.dp,
                color = if (enabled) TextPrimary else SurfaceStroke,
                shape = RoundedCornerShape(8.dp)
            )
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.titleMedium.copy(
                color = if (enabled) BackgroundDeep else TextDisabled,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 0.4.sp
            )
        )
    }
}

@Composable
fun ObsidianSecondaryButton(
    text: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    modifier: Modifier = Modifier
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(52.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(BackgroundDeep)
            .border(
                width = 1.dp,
                color = if (enabled) SurfaceStrokeStrong else SurfaceStroke,
                shape = RoundedCornerShape(8.dp)
            )
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.titleMedium.copy(
                color = if (enabled) TextPrimary else TextDisabled,
                fontSize = 15.sp,
                fontWeight = FontWeight.Medium,
                letterSpacing = 0.4.sp
            )
        )
    }
}
