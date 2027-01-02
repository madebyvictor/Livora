package dev.livora.core.update

import android.util.Log
import dev.livora.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

private const val TAG = "[LivoraUpdate]"
const val UPDATE_MANIFEST_URL = "https://livora.atlasresearchlabs.online/api/version.json"
const val UPDATE_PAGE_URL = "https://livora.atlasresearchlabs.online/download"

data class AndroidUpdateInfo(
    val versionName: String,
    val versionCode: Int,
    val downloadUrl: String,
    val sha256: String,
    val releaseNotes: String,
    val commit: String
)

object UpdateChecker {
    /**
     * Fetches the live version manifest from livora.atlasresearchlabs.online.
     * Returns [AndroidUpdateInfo] only if remote `versionCode` is strictly newer
     * than the installed [BuildConfig.VERSION_CODE]. Fails silently when offline.
     */
    suspend fun checkForUpdate(): AndroidUpdateInfo? = withContext(Dispatchers.IO) {
        val raw = fetchManifestJson() ?: return@withContext null
        runCatching {
            val root = JSONObject(raw)
            val android = root.optJSONObject("android") ?: return@runCatching null
            val remoteCode = android.optInt("versionCode", 0)
            val remoteName = android.optString("versionName", "").trim()
            val url = android.optString("url", UPDATE_PAGE_URL).trim()
            if (remoteCode <= BuildConfig.VERSION_CODE || remoteName.isEmpty()) {
                return@runCatching null
            }
            if (!url.startsWith("https://")) {
                return@runCatching null
            }
            AndroidUpdateInfo(
                versionName = remoteName,
                versionCode = remoteCode,
                downloadUrl = url,
                sha256 = android.optString("sha256", ""),
                releaseNotes = root.optString("releaseNotes", ""),
                commit = root.optString("commit", "")
            )
        }.onFailure {
            Log.w(TAG, "[WARN] Update manifest parse failed: ${it.message}")
        }.getOrNull()
    }

    suspend fun fetchCurrentManifestSummary(): String? = withContext(Dispatchers.IO) {
        val raw = fetchManifestJson() ?: return@withContext null
        runCatching {
            val root = JSONObject(raw)
            val android = root.optJSONObject("android") ?: return@runCatching null
            val code = android.optInt("versionCode", 0)
            val name = android.optString("versionName", "")
            if (code > BuildConfig.VERSION_CODE) {
                "Update available: $name"
            } else {
                "Up to date (${BuildConfig.VERSION_NAME})"
            }
        }.getOrNull()
    }

    private fun fetchManifestJson(): String? {
        var conn: HttpURLConnection? = null
        return try {
            conn = (URL(UPDATE_MANIFEST_URL).openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 5_000
                readTimeout = 5_000
                useCaches = false
                setRequestProperty("Accept", "application/json")
            }
            if (conn.responseCode != HttpURLConnection.HTTP_OK) return null
            conn.inputStream.bufferedReader().use { it.readText() }
        } catch (e: Exception) {
            Log.i(TAG, "[INFO] Update check skipped: ${e.message}")
            null
        } finally {
            conn?.disconnect()
        }
    }
}
