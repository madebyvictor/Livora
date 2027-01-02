package dev.livora.core.session

/**
 * Supported direct RTMP / RTMPS streaming destinations from Android.
 *
 * Official ingest specifications:
 * - YouTube Live: rtmps://a.rtmps.youtube.com:443/live2 (backup: rtmps://b.rtmps.youtube.com:443/live2?backup=1)
 * - Kick: account-specific personalized rtmps:// URL from Creator Dashboard > Settings > Stream
 * - Twitch: rtmps://ingest.global-contribute.live-video.net/app (legacy: rtmp://live.twitch.tv/app)
 * - Custom: any user-supplied rtmp:// or rtmps:// ingest server
 */
enum class StreamPlatform(
    val id: String,
    val label: String,
    val defaultUrl: String,
    val urlPlaceholder: String,
    val keyHelp: String,
    val bitrateHint: String,
    val defaultBitrateMbps: Int,
    val minBitrateMbps: Int,
    val maxBitrateMbps: Int
) {
    YOUTUBE(
        id = "youtube",
        label = "YouTube",
        defaultUrl = "rtmps://a.rtmps.youtube.com:443/live2",
        urlPlaceholder = "rtmps://a.rtmps.youtube.com:443/live2",
        keyHelp = "YouTube Studio > Go Live > Stream > copy Stream Key.",
        bitrateHint = "Recommended: 4 to 9 Mbps (1080p60) or 3 to 6 Mbps (720p60). Max 51 Mbps.",
        defaultBitrateMbps = 8,
        minBitrateMbps = 2,
        maxBitrateMbps = 51
    ),
    KICK(
        id = "kick",
        label = "Kick",
        defaultUrl = "",
        urlPlaceholder = "rtmps://xxxx.global-contribute.live-video.net/app",
        keyHelp = "Kick.com > Creator Dashboard > Settings > Stream > copy Stream URL & Stream Key.",
        bitrateHint = "Kick limit: up to 8 Mbps CBR, H.264, 1080p60, 2s keyframes.",
        defaultBitrateMbps = 6,
        minBitrateMbps = 2,
        maxBitrateMbps = 8
    ),
    TWITCH(
        id = "twitch",
        label = "Twitch",
        defaultUrl = "rtmps://ingest.global-contribute.live-video.net/app",
        urlPlaceholder = "rtmps://ingest.global-contribute.live-video.net/app",
        keyHelp = "Twitch Creator Dashboard > Settings > Stream > copy Primary Stream Key.",
        bitrateHint = "Twitch limit: up to 8 Mbps CBR, H.264, 1080p60, 2s keyframes.",
        defaultBitrateMbps = 6,
        minBitrateMbps = 2,
        maxBitrateMbps = 8
    ),
    CUSTOM(
        id = "custom",
        label = "Custom",
        defaultUrl = "",
        urlPlaceholder = "rtmps://server/app or rtmp://server/live",
        keyHelp = "Enter your RTMP or RTMPS server URL and stream key.",
        bitrateHint = "H.264 CBR, 48 kHz stereo AAC-LC, 2s keyframe interval.",
        defaultBitrateMbps = 6,
        minBitrateMbps = 1,
        maxBitrateMbps = 50
    );

    companion object {
        fun fromId(id: String?): StreamPlatform {
            return entries.firstOrNull { it.id.equals(id, ignoreCase = true) } ?: YOUTUBE
        }
    }
}
