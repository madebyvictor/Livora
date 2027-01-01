package dev.livora.core.session

import android.content.Context
import android.content.SharedPreferences

enum class ChatPlatform(val id: String, val label: String) {
    NONE("none", "Off"),
    YOUTUBE("youtube", "YouTube"),
    KICK("kick", "Kick"),
    TWITCH("twitch", "Twitch");

    companion object {
        fun fromId(id: String?): ChatPlatform {
            return entries.firstOrNull { it.id.equals(id, ignoreCase = true) } ?: NONE
        }
    }
}

enum class ChatFontSize(val id: String, val label: String, val cssPx: Int) {
    SMALL("s", "S", 12),
    MEDIUM("m", "M", 14),
    LARGE("l", "L", 16);

    companion object {
        fun fromId(id: String?): ChatFontSize {
            return entries.firstOrNull { it.id.equals(id, ignoreCase = true) } ?: MEDIUM
        }
    }
}

data class ChatOverlayConfig(
    val platform: ChatPlatform = ChatPlatform.NONE,
    val youtubeInput: String = "",
    val kickUsername: String = "",
    val twitchUsername: String = "",
    val opacityPercent: Int = 65,
    val fontSize: ChatFontSize = ChatFontSize.MEDIUM,
    val locked: Boolean = true
) {
    val activeUrl: String?
        get() = buildChatUrl(this)

    val displayTarget: String
        get() = when (platform) {
            ChatPlatform.NONE -> "Off"
            ChatPlatform.YOUTUBE -> extractYouTubeVideoId(youtubeInput) ?: "No video ID"
            ChatPlatform.KICK -> kickUsername.trim().removePrefix("@").ifBlank { "No username" }
            ChatPlatform.TWITCH -> twitchUsername.trim().removePrefix("@").ifBlank { "No username" }
        }

    companion object {
        private val YT_ID_REGEX = Regex("^[A-Za-z0-9_-]{11}$")
        private val YT_URL_PATTERNS = listOf(
            Regex("""youtu\.be/([A-Za-z0-9_-]{11})"""),
            Regex("""youtube\.com/live/([A-Za-z0-9_-]{11})"""),
            Regex("""youtube\.com/video/([A-Za-z0-9_-]{11})"""),
            Regex("""studio\.youtube\.com/video/([A-Za-z0-9_-]{11})"""),
            Regex("""[?&]v=([A-Za-z0-9_-]{11})"""),
            Regex("""youtube\.com/shorts/([A-Za-z0-9_-]{11})""")
        )

        fun extractYouTubeVideoId(raw: String): String? {
            val trimmed = raw.trim()
            if (trimmed.isEmpty()) return null
            if (YT_ID_REGEX.matches(trimmed)) return trimmed
            for (pattern in YT_URL_PATTERNS) {
                val match = pattern.find(trimmed)
                if (match != null) return match.groupValues[1]
            }
            return null
        }

        fun buildChatUrl(config: ChatOverlayConfig): String? {
            return when (config.platform) {
                ChatPlatform.NONE -> null
                ChatPlatform.YOUTUBE -> {
                    val vid = extractYouTubeVideoId(config.youtubeInput) ?: return null
                    "https://www.youtube.com/live_chat?is_popout=1&v=$vid&dark_theme=1"
                }
                ChatPlatform.KICK -> {
                    val user = config.kickUsername.trim().removePrefix("@").substringAfterLast('/')
                    if (user.isBlank()) null else "https://kick.com/popout/$user/chat"
                }
                ChatPlatform.TWITCH -> {
                    val user = config.twitchUsername.trim().removePrefix("@").substringAfterLast('/')
                    if (user.isBlank()) null else "https://www.twitch.tv/popout/$user/chat?darkpopout"
                }
            }
        }

        fun buildOledCss(platform: ChatPlatform, fontSize: ChatFontSize): String {
            val px = fontSize.cssPx
            val common = """
                html, body {
                    background: transparent !important;
                    background-color: transparent !important;
                    font-size: ${px}px !important;
                    color: #F5F3EE !important;
                    margin: 0 !important;
                    padding: 0 !important;
                    overflow-x: hidden !important;
                }
                * {
                    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.92) !important;
                }
                ::-webkit-scrollbar { width: 0 !important; height: 0 !important; display: none !important; }
            """.trimIndent()
            val platformCss = when (platform) {
                ChatPlatform.YOUTUBE -> """
                    yt-live-chat-app, yt-live-chat-renderer, #chat, #item-scroller, #items, #item-list {
                        background: transparent !important;
                    }
                    yt-live-chat-header-renderer, yt-live-chat-message-input-renderer,
                    yt-live-chat-ticker-renderer, yt-live-chat-viewer-engagement-message-renderer,
                    #input-panel, #panel-pages, #show-more, yt-live-chat-banner-manager {
                        display: none !important;
                    }
                    yt-live-chat-text-message-renderer {
                        background: transparent !important;
                        padding: 2px 6px !important;
                        font-size: ${px}px !important;
                    }
                    #message, #author-name { color: #F5F3EE !important; }
                    #author-name { opacity: 0.78 !important; font-weight: 600 !important; }
                """.trimIndent()
                ChatPlatform.KICK -> """
                    body, #root, main, [class*="chat"], [id*="chat"] {
                        background: transparent !important;
                        background-color: transparent !important;
                    }
                    header, form, textarea, [class*="input"], [class*="footer"], [class*="banner"] {
                        display: none !important;
                    }
                    span, p, div { color: #F5F3EE !important; }
                """.trimIndent()
                ChatPlatform.TWITCH -> """
                    .stream-chat, .chat-shell, .chat-list--default, .chat-scrollable-area__message-container {
                        background: transparent !important;
                    }
                    .stream-chat-header, .chat-input, .community-highlight-stack__card--wide,
                    .chat-room__content > div:first-child {
                        display: none !important;
                    }
                    .chat-line__message {
                        padding: 2px 6px !important;
                        font-size: ${px}px !important;
                        color: #F5F3EE !important;
                    }
                """.trimIndent()
                ChatPlatform.NONE -> ""
            }
            return "$common\n$platformCss"
        }
    }
}

class ChatOverlayStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_CHAT, Context.MODE_PRIVATE)

    fun load(): ChatOverlayConfig {
        return ChatOverlayConfig(
            platform = ChatPlatform.fromId(prefs.getString(KEY_PLATFORM, ChatPlatform.NONE.id)),
            youtubeInput = prefs.getString(KEY_YT, "") ?: "",
            kickUsername = prefs.getString(KEY_KICK, "") ?: "",
            twitchUsername = prefs.getString(KEY_TWITCH, "") ?: "",
            opacityPercent = prefs.getInt(KEY_OPACITY, 65).coerceIn(25, 95),
            fontSize = ChatFontSize.fromId(prefs.getString(KEY_FONT, ChatFontSize.MEDIUM.id)),
            locked = prefs.getBoolean(KEY_LOCKED, true)
        )
    }

    fun save(config: ChatOverlayConfig) {
        prefs.edit()
            .putString(KEY_PLATFORM, config.platform.id)
            .putString(KEY_YT, config.youtubeInput.trim())
            .putString(KEY_KICK, config.kickUsername.trim())
            .putString(KEY_TWITCH, config.twitchUsername.trim())
            .putInt(KEY_OPACITY, config.opacityPercent.coerceIn(25, 95))
            .putString(KEY_FONT, config.fontSize.id)
            .putBoolean(KEY_LOCKED, config.locked)
            .apply()
    }

    fun setLocked(locked: Boolean) {
        prefs.edit().putBoolean(KEY_LOCKED, locked).apply()
    }

    fun setOpacity(percent: Int) {
        prefs.edit().putInt(KEY_OPACITY, percent.coerceIn(25, 95)).apply()
    }

    companion object {
        private const val PREFS_CHAT = "livora_chat_prefs"
        private const val KEY_PLATFORM = "chat_platform"
        private const val KEY_YT = "chat_youtube"
        private const val KEY_KICK = "chat_kick"
        private const val KEY_TWITCH = "chat_twitch"
        private const val KEY_OPACITY = "chat_opacity"
        private const val KEY_FONT = "chat_font"
        private const val KEY_LOCKED = "chat_locked"
    }
}
