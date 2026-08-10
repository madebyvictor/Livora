package dev.livora.data.prefs

import android.content.Context
import android.content.SharedPreferences
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import android.util.Log

private const val TAG = "[LivoraKeyStore]"
private const val PREFS_FILE = "livora_stream_keys"
private const val KEY_RTMP_URL = "rtmp_url"
private const val KEY_STREAM_KEY = "stream_key"

/**
 * Encrypted storage for the stream key and RTMP URL.
 *
 * Uses [EncryptedSharedPreferences] backed by Android Keystore — the stream key
 * is never written to disk in plaintext. If the device doesn't have a keystore
 * (emulators, some custom ROMs), [EncryptedSharedPreferences] will fall back to
 * software encryption.
 *
 * The stream key is loaded into memory only when a session is about to start
 * and cleared from the [StreamDestination.RtmpEndpoint] object when the session ends.
 * It is never logged or passed through telemetry.
 */
class StreamKeyStore(context: Context) {

    private val prefs: SharedPreferences by lazy {
        val masterKey = MasterKey.Builder(context)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()

        EncryptedSharedPreferences.create(
            context,
            PREFS_FILE,
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM
        )
    }

    /** Returns true if a stream key has been saved. */
    val hasStreamKey: Boolean
        get() = prefs.getString(KEY_STREAM_KEY, null)?.isNotBlank() == true

    /**
     * Save the stream key and RTMP ingest URL.
     * Both are stored encrypted at rest.
     */
    fun save(rtmpUrl: String, streamKey: String) {
        require(rtmpUrl.isNotBlank()) { "RTMP URL must not be blank" }
        require(streamKey.isNotBlank()) { "Stream key must not be blank" }
        prefs.edit()
            .putString(KEY_RTMP_URL, rtmpUrl)
            .putString(KEY_STREAM_KEY, streamKey)
            .apply()
        Log.i(TAG, "[INFO] Stream key saved (encrypted)")
    }

    /** Returns the saved RTMP URL, or null if not set. */
    fun rtmpUrl(): String? = prefs.getString(KEY_RTMP_URL, null)

    /**
     * Returns the stream key in memory. Handle carefully — do not log this value.
     * Clear the reference as soon as the session is over.
     */
    fun streamKey(): String? = prefs.getString(KEY_STREAM_KEY, null)

    /** Remove saved credentials. Called if the user logs out or rotates their stream key. */
    fun clear() {
        prefs.edit().clear().apply()
        Log.i(TAG, "[INFO] Stream key cleared")
    }
}
