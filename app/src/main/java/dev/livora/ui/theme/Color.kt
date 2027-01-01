package dev.livora.ui.theme

import androidx.compose.ui.graphics.Color

// --- Pure OLED Obsidian Monochrome Palette ---
// True #000000 black background, alabaster marble foreground, hairline divisions.
// Zero neon accents, zero colorful stamps, zero indicator dots.

val BackgroundDeep     = Color(0xFF000000) // Obsidian (OLED true black)
val BackgroundCard     = Color(0xFF0A0A0A) // Onyx
val BackgroundElevated = Color(0xFF141414) // Basalt
val SurfaceStroke      = Color(0xFF242424) // Hairline divider
val SurfaceStrokeStrong = Color(0xFF3E3E3E) // Secondary button / active outline

// Monochrome Marble hierarchy
val AccentBlue         = Color(0xFFF5F3EE) // Mapped to Marble for active state compatibility
val AccentBlueLight    = Color(0xFFE8E4DC)
val AccentBlueDark     = Color(0xFF1A1A1A)

val LiveRed            = Color(0xFFF5F3EE) // Monochrome -- no loud colored stamps
val LiveRedDim         = Color(0xFF2A2A2A)

val StatusGreen        = Color(0xFFF5F3EE)
val StatusOrange       = Color(0xFFC8C4BC)
val StatusRed          = Color(0xFFF5F3EE)

// Text hierarchy
val TextPrimary        = Color(0xFFF5F3EE) // Marble white
val TextSecondary      = Color(0xFF8F8B84) // Stone gray
val TextDisabled       = Color(0xFF4D4A45) // Ash gray
