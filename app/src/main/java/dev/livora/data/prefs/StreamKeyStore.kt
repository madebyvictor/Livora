package dev.livora.data.prefs

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import dev.livora.core.session.StreamPlatform

private const val TAG = "[LivoraKeyStore]"
private const val PREFS_FILE = "livora_stream_keys"
private const val LEGACY_KEY_RTMP_URL = "rtmp_url"
private const val LEGACY_KEY_STREAM_KEY = "stream_key"
private const val KEY_SELECTED_PLATFORM = "selected_platform"

/**
 * Encrypted per-platform storage for RTMP/RTMPS ingest URLs and stream keys.
 *
 * Uses [EncryptedSharedPreferences] backed by Android Keystore -- stream keys are
 * never written to disk in plaintext and are never logged.
 */
class StreamKeyStore(context: Context) {

    private val prefs: SharedPreferences by lazy {
        val masterKey = MasterKey.Builder(context)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()

        val encrypted = EncryptedSharedPreferences.create(
            context,
            PREFS_FILE,
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM
        )
        migrateLegacyIfNeeded(encrypted)
        encrypted
    }

    private fun migrateLegacyIfNeeded(sp: SharedPreferences) {
        val legacyUrl = sp.getString(LEGACY_KEY_RTMP_URL, null)?.trim()
        val legacyKey = sp.getString(LEGACY_KEY_STREAM_KEY, null)?.trim()
        if (legacyUrl.isNullOrBlank() || legacyKey.isNullOrBlank()) return

        val inferred = when {
            legacyUrl.contains("youtube", ignoreCase = true) -> StreamPlatform.YOUTUBE
            legacyUrl.contains("kick", ignoreCase = true) -> StreamPlatform.KICK
            legacyUrl.contains("twitch", ignoreCase = true) -> StreamPlatform.TWITCH
            else -> StreamPlatform.CUSTOM
        }
        val urlKey = urlKeyFor(inferred)
        val streamKeyName = streamKeyFor(inferred)
        if (sp.getString(streamKeyName, null).isNullOrBlank()) {
            sp.edit()
                .putString(urlKey, legacyUrl.trimEnd('/'))
                .putString(streamKeyName, legacyKey)
                .putString(KEY_SELECTED_PLATFORM, inferred.id)
                .remove(LEGACY_KEY_RTMP_URL)
                .remove(LEGACY_KEY_STREAM_KEY)
                .apply()
            Log.i(TAG, "[INFO] Migrated legacy stream key to ${inferred.id}")
        } else {
            sp.edit()
                .remove(LEGACY_KEY_RTMP_URL)
                .remove(LEGACY_KEY_STREAM_KEY)
                .apply()
        }
    }

    private fun urlKeyFor(platform: StreamPlatform): String = "rtmp_url_${platform.id}"
    private fun streamKeyFor(platform: StreamPlatform): String = "stream_key_${platform.id}"

    fun selectedPlatform(): StreamPlatform {
        return StreamPlatform.fromId(prefs.getString(KEY_SELECTED_PLATFORM, StreamPlatform.YOUTUBE.id))
    }

    fun saveSelectedPlatform(platform: StreamPlatform) {
        prefs.edit().putString(KEY_SELECTED_PLATFORM, platform.id).apply()
    }

    /** Returns true if a stream key (and valid URL) has been saved for [platform]. */
    fun hasCredentials(platform: StreamPlatform): Boolean {
        val url = rtmpUrl(platform)
        val key = streamKey(platform)
        return !url.isNullOrBlank() && !key.isNullOrBlank()
    }

    /**
     * Save the ingest URL and stream key for [platform]. Both are encrypted at rest.
     */
    fun save(platform: StreamPlatform, rtmpUrl: String, streamKey: String) {
        val cleanUrl = rtmpUrl.trim().trimEnd('/')
        val cleanKey = streamKey.trim().trimStart('/')
        require(isValidRtmpUrl(cleanUrl)) {
            "Enter a valid rtmp:// or rtmps:// URL with a server host"
        }
        require(cleanKey.isNotBlank()) { "Stream key must not be blank" }
        prefs.edit()
            .putString(KEY_SELECTED_PLATFORM, platform.id)
            .putString(urlKeyFor(platform), cleanUrl)
            .putString(streamKeyFor(platform), cleanKey)
            .apply()
        Log.i(TAG, "[INFO] Saved encrypted credentials for ${platform.id}")
    }

    /** Returns the saved URL for [platform], or its official default URL if empty. */
    fun rtmpUrl(platform: StreamPlatform = selectedPlatform()): String? {
        val saved = prefs.getString(urlKeyFor(platform), null)?.trim()
        return if (!saved.isNullOrBlank()) saved else platform.defaultUrl.ifBlank { null }
    }

    /**
     * Returns the stream key in memory. Handle carefully -- never log this value.
     */
    fun streamKey(platform: StreamPlatform = selectedPlatform()): String? {
        return prefs.getString(streamKeyFor(platform), null)?.trim()?.takeIf { it.isNotEmpty() }
    }

    /** Remove saved credentials for [platform]. */
    fun clear(platform: StreamPlatform) {
        prefs.edit()
            .remove(urlKeyFor(platform))
            .remove(streamKeyFor(platform))
            .apply()
        Log.i(TAG, "[INFO] Cleared credentials for ${platform.id}")
    }

    companion object {
        fun isValidRtmpUrl(url: String): Boolean {
            val trimmed = url.trim().trimEnd('/')
            val rest = when {
                trimmed.startsWith("rtmps://", ignoreCase = true) -> trimmed.substring(8)
                trimmed.startsWith("rtmp://", ignoreCase = true) -> trimmed.substring(7)
                else -> return false
            }
            val host = rest.substringBefore('/').substringBefore(':').trim()
            return host.isNotEmpty()
        }
    }
}
