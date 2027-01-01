package dev.livora.core.session

import android.content.Context
import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

/**
 * User-saved one-tap stream profiles for instant setup.
 * Stores real user choices only (never hardcoded fake keys or mock stats).
 */
data class SavedStreamProfile(
    val id: String,
    val name: String,
    val targetMode: StreamTargetMode,
    val platform: StreamPlatform,
    val captureMode: CaptureMode,
    val codecChoice: VideoCodecChoice,
    val fps: Int,
    val bitrateMbps: Int,
    val thermalMode: ThermalMode,
    val enableGameAudio: Boolean,
    val enableMicAudio: Boolean,
    val enableOverlay: Boolean
)

class StreamProfileStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_PROFILES, Context.MODE_PRIVATE)

    fun loadAll(): List<SavedStreamProfile> {
        val raw = prefs.getString(KEY_LIST, null) ?: return emptyList()
        return runCatching {
            val arr = JSONArray(raw)
            buildList {
                for (i in 0 until arr.length()) {
                    val o = arr.getJSONObject(i)
                    add(
                        SavedStreamProfile(
                            id = o.optString("id", i.toString()),
                            name = o.optString("name", "Profile"),
                            targetMode = runCatching {
                                StreamTargetMode.valueOf(o.optString("targetMode", StreamTargetMode.PC_USB.name))
                            }.getOrDefault(StreamTargetMode.PC_USB),
                            platform = StreamPlatform.fromId(o.optString("platform", StreamPlatform.YOUTUBE.id)),
                            captureMode = runCatching {
                                CaptureMode.valueOf(o.optString("captureMode", CaptureMode.SCREEN.name))
                            }.getOrDefault(CaptureMode.SCREEN),
                            codecChoice = runCatching {
                                VideoCodecChoice.valueOf(o.optString("codec", VideoCodecChoice.H264.name))
                            }.getOrDefault(VideoCodecChoice.H264),
                            fps = o.optInt("fps", 60).coerceIn(30, 120),
                            bitrateMbps = o.optInt("bitrateMbps", 8).coerceIn(1, 100),
                            thermalMode = runCatching {
                                ThermalMode.valueOf(o.optString("thermalMode", ThermalMode.BALANCED.name))
                            }.getOrDefault(ThermalMode.BALANCED),
                            enableGameAudio = o.optBoolean("gameAudio", true),
                            enableMicAudio = o.optBoolean("micAudio", true),
                            enableOverlay = o.optBoolean("overlay", true)
                        )
                    )
                }
            }
        }.getOrDefault(emptyList())
    }

    fun save(profile: SavedStreamProfile): List<SavedStreamProfile> {
        val current = loadAll().filterNot { it.id == profile.id || it.name.equals(profile.name, ignoreCase = true) }
        val updated = (listOf(profile) + current).take(MAX_PROFILES)
        persist(updated)
        return updated
    }

    fun delete(id: String): List<SavedStreamProfile> {
        val updated = loadAll().filterNot { it.id == id }
        persist(updated)
        return updated
    }

    private fun persist(list: List<SavedStreamProfile>) {
        val arr = JSONArray()
        list.forEach { p ->
            arr.put(
                JSONObject().apply {
                    put("id", p.id)
                    put("name", p.name)
                    put("targetMode", p.targetMode.name)
                    put("platform", p.platform.id)
                    put("captureMode", p.captureMode.name)
                    put("codec", p.codecChoice.name)
                    put("fps", p.fps)
                    put("bitrateMbps", p.bitrateMbps)
                    put("thermalMode", p.thermalMode.name)
                    put("gameAudio", p.enableGameAudio)
                    put("micAudio", p.enableMicAudio)
                    put("overlay", p.enableOverlay)
                }
            )
        }
        prefs.edit().putString(KEY_LIST, arr.toString()).apply()
    }

    companion object {
        private const val PREFS_PROFILES = "livora_stream_profiles"
        private const val KEY_LIST = "profiles_json"
        private const val MAX_PROFILES = 6
    }
}
