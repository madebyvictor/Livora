package dev.livora.core.ipc

import android.content.Context
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.DataInputStream
import java.io.DataOutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.charset.StandardCharsets
import java.util.concurrent.atomic.AtomicLong

private const val MAX_FRAME_BYTES = 1024 * 1024
private const val IPC_VERSION = 1
private const val DECK_PREFS = "livora_touch_deck_prefs"

data class DeckEndpoint(
    val host: String = "127.0.0.1",
    val port: Int = 19874,
    val token: String = ""
)

data class DeckScene(val id: String, val name: String)

data class DeckState(
    val streaming: Boolean,
    val recording: Boolean,
    val activeSceneId: String,
    val desktopMuted: Boolean,
    val micMuted: Boolean,
    val desktopGain: Float,
    val micGain: Float,
    val ffmpegPid: Int?,
    val activeSource: String
)

data class DeckHealth(
    val outputFps: Float,
    val captureFps: Float,
    val speed: Float,
    val dropFrames: Long,
    val ramMb: Float,
    val cpuPct: Float
)

data class DeckSnapshot(
    val state: DeckState,
    val health: DeckHealth?,
    val activeSceneId: String,
    val scenes: List<DeckScene>
)

object TouchDeckPrefs {
    private fun prefs(context: Context) = run {
        val masterKey = MasterKey.Builder(context)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()
        EncryptedSharedPreferences.create(
            context,
            DECK_PREFS,
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM
        )
    }

    fun load(context: Context): DeckEndpoint = runCatching {
        val p = prefs(context)
        DeckEndpoint(
            host = p.getString("host", "127.0.0.1") ?: "127.0.0.1",
            port = p.getInt("port", 19874),
            token = p.getString("token", "") ?: ""
        )
    }.getOrDefault(DeckEndpoint())

    fun save(context: Context, ep: DeckEndpoint) {
        runCatching {
            prefs(context).edit()
                .putString("host", ep.host.trim())
                .putInt("port", ep.port.coerceIn(1, 65535))
                .putString("token", ep.token.trim())
                .apply()
        }
    }
}

/**
 * Kotlin client implementing the exact `livora-ipc` wire format:
 * 4-byte big-endian payload length + UTF-8 JSON envelope.
 */
object LivoraIpcClient {
    private val nextId = AtomicLong(1)

    suspend fun fetchSnapshot(ep: DeckEndpoint): Result<DeckSnapshot> = withContext(Dispatchers.IO) {
        runCatching {
            openAuthed(ep).use { conn ->
                val stateJson = sendOnSocket(conn.input, conn.output, "get_state", null)
                val state = parseState(stateJson)

                val healthJson = runCatching {
                    sendOnSocket(conn.input, conn.output, "get_health", null)
                }.getOrNull()
                val health = healthJson?.let(::parseHealth)

                val scenesJson = runCatching {
                    sendOnSocket(conn.input, conn.output, "list_scenes", null)
                }.getOrNull()
                val (activeId, scenes) = parseScenes(scenesJson, state.activeSceneId)

                DeckSnapshot(
                    state = state,
                    health = health,
                    activeSceneId = activeId,
                    scenes = scenes
                )
            }
        }
    }

    suspend fun sendCommand(
        ep: DeckEndpoint,
        cmd: String,
        payload: JSONObject? = null
    ): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            openAuthed(ep).use { conn ->
                val rep = sendOnSocket(conn.input, conn.output, cmd, payload)
                when (rep.optString("status")) {
                    "ack" -> rep.optJSONObject("data")?.optString("message") ?: "OK"
                    "error" -> error(rep.optJSONObject("data")?.optString("message") ?: "Command failed")
                    "state" -> "Updated"
                    "pong" -> {
                        val ver = rep.optJSONObject("data")?.optString("engine_version") ?: ""
                        "Connected (v$ver)"
                    }
                    else -> "OK"
                }
            }
        }
    }

    private class Conn(val socket: Socket, val input: DataInputStream, val output: DataOutputStream) : AutoCloseable {
        override fun close() {
            runCatching { socket.close() }
        }
    }

    private fun openAuthed(ep: DeckEndpoint): Conn {
        require(ep.host.isNotBlank()) { "Enter PC host (127.0.0.1 for USB adb reverse or LAN IP)" }
        require(ep.token.isNotBlank()) { "Enter the session token from %APPDATA%\\Livora\\engine.token" }
        val socket = Socket()
        socket.connect(InetSocketAddress(ep.host.trim(), ep.port), 2_500)
        socket.soTimeout = 3_500
        socket.tcpNoDelay = true
        val input = DataInputStream(socket.getInputStream())
        val output = DataOutputStream(socket.getOutputStream())
        val authPayload = JSONObject().put("token", ep.token.trim())
        val authReply = sendOnSocket(input, output, "auth", authPayload)
        if (authReply.optString("status") == "error") {
            socket.close()
            error(authReply.optJSONObject("data")?.optString("message") ?: "Unauthorized token")
        }
        return Conn(socket, input, output)
    }

    private fun sendOnSocket(
        input: DataInputStream,
        output: DataOutputStream,
        cmd: String,
        payload: JSONObject?
    ): JSONObject {
        val env = JSONObject()
            .put("id", nextId.getAndIncrement())
            .put("version", IPC_VERSION)
            .put("cmd", cmd)
        if (payload != null) {
            env.put("payload", payload)
        }
        val bytes = env.toString().toByteArray(StandardCharsets.UTF_8)
        require(bytes.size <= MAX_FRAME_BYTES) { "Frame too large" }
        output.writeInt(bytes.size)
        output.write(bytes)
        output.flush()

        val respLen = input.readInt()
        require(respLen in 1..MAX_FRAME_BYTES) { "Invalid IPC reply length: $respLen" }
        val respBytes = ByteArray(respLen)
        input.readFully(respBytes)
        return JSONObject(String(respBytes, StandardCharsets.UTF_8))
    }

    private fun parseState(reply: JSONObject): DeckState {
        if (reply.optString("status") == "error") {
            error(reply.optJSONObject("data")?.optString("message") ?: "Engine error")
        }
        val d = reply.getJSONObject("data")
        return DeckState(
            streaming = d.optBoolean("streaming", false),
            recording = d.optBoolean("recording", false),
            activeSceneId = d.optString("active_scene_id", "0"),
            desktopMuted = d.optBoolean("desktop_muted", false),
            micMuted = d.optBoolean("mic_muted", false),
            desktopGain = d.optDouble("desktop_gain", 1.0).toFloat(),
            micGain = d.optDouble("mic_gain", 1.0).toFloat(),
            ffmpegPid = if (d.isNull("ffmpeg_pid")) null else d.optInt("ffmpeg_pid"),
            activeSource = d.optString("active_source", "")
        )
    }

    private fun parseHealth(reply: JSONObject): DeckHealth? {
        if (reply.optString("status") != "health") return null
        val d = reply.optJSONObject("data") ?: return null
        return DeckHealth(
            outputFps = d.optDouble("output_fps", 0.0).toFloat(),
            captureFps = d.optDouble("capture_fps", 0.0).toFloat(),
            speed = d.optDouble("speed", 0.0).toFloat(),
            dropFrames = d.optLong("drop_frames", 0L),
            ramMb = d.optDouble("process_ram_mb", 0.0).toFloat(),
            cpuPct = d.optDouble("system_cpu_pct", 0.0).toFloat()
        )
    }

    private fun parseScenes(reply: JSONObject?, fallbackActive: String): Pair<String, List<DeckScene>> {
        if (reply == null || reply.optString("status") != "scenes") {
            return fallbackActive to emptyList()
        }
        val d = reply.optJSONObject("data") ?: return fallbackActive to emptyList()
        val active = d.optString("active_id", fallbackActive)
        val arr: JSONArray = d.optJSONArray("items") ?: JSONArray()
        val out = ArrayList<DeckScene>(arr.length())
        for (i in 0 until arr.length()) {
            val item = arr.optJSONObject(i) ?: continue
            out.add(DeckScene(id = item.optString("id"), name = item.optString("name")))
        }
        return active to out
    }
}
