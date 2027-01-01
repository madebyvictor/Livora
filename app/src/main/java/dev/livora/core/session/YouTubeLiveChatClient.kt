package dev.livora.core.session

import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL
import java.util.LinkedHashSet

private const val TAG = "[LivoraYTChat]"
private const val DESKTOP_UA =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"

data class LiveChatMessage(
    val id: String,
    val author: String,
    val text: String,
    val meta: String = ""
)

/**
 * Zero-login, zero-API-key YouTube Live Chat client powered by YouTube's public InnerTube
 * `get_live_chat` JSON endpoint.
 *
 * - Works on Public and Unlisted streams (no Google login or OAuth required).
 * - Never loads Chromium/WebView (~200 KB RAM vs ~80 MB WebView).
 * - Cleanly reports Private / unavailable / disabled streams instead of showing error pages.
 */
class YouTubeLiveChatClient(
    private val videoId: String,
    private val onStatus: (String) -> Unit,
    private val onMessages: (List<LiveChatMessage>) -> Unit
) {
    private val seenIds = LinkedHashSet<String>()
    @Volatile private var activeConnection: HttpURLConnection? = null

    suspend fun run() = withContext(Dispatchers.IO) {
        try {
        onStatus("Connecting to YouTube chat...")
        val init = fetchInitSession(videoId)
        if (init == null) {
            onStatus("Could not reach YouTube chat. Check internet or Video ID.")
            return@withContext
        }
        if (init.errorMessage != null) {
            onStatus(init.errorMessage)
            return@withContext
        }
        val apiKey = init.apiKey
        val clientVersion = init.clientVersion
        var continuation = init.continuation

        if (init.initialMessages.isNotEmpty()) {
            val fresh = filterNew(init.initialMessages)
            if (fresh.isNotEmpty()) onMessages(fresh)
        }
        onStatus("Connected -- waiting for messages")

        var consecutiveFailures = 0
        while (isActive && continuation != null) {
            try {
                val page = fetchNextPage(apiKey, clientVersion, continuation)
                consecutiveFailures = 0
                if (page.messages.isNotEmpty()) {
                    val fresh = filterNew(page.messages)
                    if (fresh.isNotEmpty()) onMessages(fresh)
                }
                continuation = page.nextContinuation
                if (continuation == null) {
                    onStatus("Stream chat ended.")
                    break
                }
                delay(page.timeoutMs.coerceIn(1500L, 6000L))
            } catch (ce: CancellationException) {
                throw ce
            } catch (e: Exception) {
                consecutiveFailures++
                Log.w(TAG, "[WARN] Chat poll error (#$consecutiveFailures): ${e.message}")
                if (consecutiveFailures >= 5) {
                    onStatus("Disconnected from YouTube chat. Tap Reload.")
                    break
                }
                onStatus("Reconnecting to YouTube chat...")
                delay((consecutiveFailures * 1500L).coerceAtMost(5000L))
            }
        }
        } finally {
            runCatching { activeConnection?.disconnect() }
            activeConnection = null
        }
    }

    private fun filterNew(items: List<LiveChatMessage>): List<LiveChatMessage> {
        val out = mutableListOf<LiveChatMessage>()
        for (m in items) {
            if (seenIds.add(m.id)) {
                out.add(m)
            }
        }
        while (seenIds.size > 200) {
            val it = seenIds.iterator()
            if (it.hasNext()) {
                it.next()
                it.remove()
            } else break
        }
        return out
    }

    private data class InitResult(
        val apiKey: String = "",
        val clientVersion: String = "2.20250101.00.00",
        val continuation: String? = null,
        val initialMessages: List<LiveChatMessage> = emptyList(),
        val errorMessage: String? = null
    )

    private data class PageResult(
        val messages: List<LiveChatMessage>,
        val nextContinuation: String?,
        val timeoutMs: Long
    )

    private fun fetchInitSession(vid: String): InitResult? {
        // Try watch page first (gives clear status for Private/Unlisted/Public streams)
        val urls = listOf(
            "https://www.youtube.com/live_chat?is_popout=1&v=$vid&dark_theme=1",
            "https://www.youtube.com/watch?v=$vid&hl=en"
        )
        for (url in urls) {
            val html = httpGet(url) ?: continue
            if (html.contains("\"playabilityStatus\":{\"status\":\"LOGIN_REQUIRED\"") ||
                html.contains("\"reason\":\"Private video\"") ||
                html.contains("This video is private", ignoreCase = true)
            ) {
                return InitResult(
                    errorMessage = "Stream is Private. Set YouTube visibility to Unlisted or Public for no-login chat."
                )
            }
            val apiKey = API_KEY_REGEX.find(html)?.groupValues?.get(1) ?: continue
            val clientVersion = CLIENT_VER_REGEX.find(html)?.groupValues?.get(1) ?: "2.20250101.00.00"
            val initialDataStr = extractInitialDataJson(html) ?: continue
            val json = runCatching { JSONObject(initialDataStr) }.getOrNull() ?: continue

            val cont = findInitialContinuation(json)
            val initMsgs = extractMessages(
                json.optJSONObject("continuationContents")?.optJSONObject("liveChatContinuation")?.optJSONArray("actions")
            )
            if (cont != null) {
                Log.i(TAG, "[PASS] YouTube chat initialized for $vid (initMsgs=${initMsgs.size})")
                return InitResult(
                    apiKey = apiKey,
                    clientVersion = clientVersion,
                    continuation = cont,
                    initialMessages = initMsgs
                )
            }
        }
        return InitResult(
            errorMessage = "Chat unavailable. Check that the Video ID is live and set to Unlisted or Public."
        )
    }

    private fun fetchNextPage(apiKey: String, clientVersion: String, continuation: String): PageResult {
        val endpoint = "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?key=$apiKey"
        val body = JSONObject().apply {
            put("context", JSONObject().apply {
                put("client", JSONObject().apply {
                    put("clientName", "WEB")
                    put("clientVersion", clientVersion)
                    put("hl", "en")
                })
            })
            put("continuation", continuation)
        }.toString()

        val respStr = httpPostJson(endpoint, body)
        val json = JSONObject(respStr)
        val chatCont = json.optJSONObject("continuationContents")?.optJSONObject("liveChatContinuation")
        val actions = chatCont?.optJSONArray("actions")
        val messages = extractMessages(actions)
        val (nextCont, timeoutMs) = extractNextContinuation(chatCont?.optJSONArray("continuations"))
        return PageResult(messages = messages, nextContinuation = nextCont, timeoutMs = timeoutMs)
    }

    private fun extractMessages(actions: JSONArray?): List<LiveChatMessage> {
        if (actions == null) return emptyList()
        val list = mutableListOf<LiveChatMessage>()
        for (i in 0 until actions.length()) {
            val item = actions.optJSONObject(i)
                ?.optJSONObject("addChatItemAction")
                ?.optJSONObject("item") ?: continue

            item.optJSONObject("liveChatTextMessageRenderer")?.let { r ->
                val id = r.optString("id", "").ifBlank { return@let }
                val author = r.optJSONObject("authorName")?.optString("simpleText", "") ?: ""
                val text = readRunsText(r.optJSONObject("message")?.optJSONArray("runs"))
                if (text.isNotBlank()) {
                    list.add(LiveChatMessage(id = id, author = author, text = text))
                }
            }
            item.optJSONObject("liveChatPaidMessageRenderer")?.let { r ->
                val id = r.optString("id", "").ifBlank { return@let }
                val author = r.optJSONObject("authorName")?.optString("simpleText", "") ?: ""
                val amount = r.optJSONObject("purchaseAmountText")?.optString("simpleText", "") ?: ""
                val text = readRunsText(r.optJSONObject("message")?.optJSONArray("runs"))
                list.add(
                    LiveChatMessage(
                        id = id,
                        author = author,
                        text = text.ifBlank { amount },
                        meta = amount
                    )
                )
            }
            item.optJSONObject("liveChatMembershipItemRenderer")?.let { r ->
                val id = r.optString("id", "").ifBlank { return@let }
                val author = r.optJSONObject("authorName")?.optString("simpleText", "") ?: ""
                val sub = readRunsText(r.optJSONObject("headerSubtext")?.optJSONArray("runs"))
                if (sub.isNotBlank()) {
                    list.add(LiveChatMessage(id = id, author = author, text = sub, meta = "Member"))
                }
            }
        }
        return list
    }

    private fun readRunsText(runs: JSONArray?): String {
        if (runs == null) return ""
        val sb = StringBuilder()
        for (i in 0 until runs.length()) {
            val run = runs.optJSONObject(i) ?: continue
            val t = run.optString("text", "")
            if (t.isNotEmpty()) {
                sb.append(t)
            } else {
                val emoji = run.optJSONObject("emoji")
                val shortcut = emoji?.optJSONArray("shortcuts")?.optString(0, "") ?: ""
                if (shortcut.isNotEmpty()) sb.append(shortcut)
            }
        }
        return sb.toString().trim()
    }

    private fun findInitialContinuation(json: JSONObject): String? {
        // Direct path on /live_chat?is_popout=1
        val direct = json.optJSONObject("continuationContents")
            ?.optJSONObject("liveChatContinuation")
            ?.optJSONArray("continuations")
        val (directTok, _) = extractNextContinuation(direct)
        if (!directTok.isNullOrBlank()) return directTok

        // Path on /watch?v=
        val liveChat = json.optJSONObject("contents")
            ?.optJSONObject("twoColumnWatchNextResults")
            ?.optJSONObject("conversationBar")
            ?.optJSONObject("liveChatRenderer")
        val watchCont = liveChat?.optJSONArray("continuations")
        val (watchTok, _) = extractNextContinuation(watchCont)
        if (!watchTok.isNullOrBlank()) return watchTok

        return findTokenRecursive(json, 0)
    }

    private fun extractNextContinuation(continuations: JSONArray?): Pair<String?, Long> {
        if (continuations == null) return null to 2500L
        for (i in 0 until continuations.length()) {
            val obj = continuations.optJSONObject(i) ?: continue
            val inv = obj.optJSONObject("invalidationContinuationData")
                ?: obj.optJSONObject("timedContinuationData")
                ?: obj.optJSONObject("reloadContinuationData")
                ?: continue
            val tok = inv.optString("continuation", "").takeIf { it.isNotBlank() }
            val timeout = inv.optLong("timeoutMs", 2500L)
            if (tok != null) return tok to timeout
        }
        return null to 2500L
    }

    private fun findTokenRecursive(node: Any?, depth: Int): String? {
        if (node == null || depth > 14) return null
        when (node) {
            is JSONObject -> {
                if (node.has("continuationCommand")) {
                    val tok = node.optJSONObject("continuationCommand")?.optString("token", "")
                    if (!tok.isNullOrBlank()) return tok
                }
                if (node.has("invalidationContinuationData")) {
                    val tok = node.optJSONObject("invalidationContinuationData")?.optString("continuation", "")
                    if (!tok.isNullOrBlank()) return tok
                }
                val keys = node.keys()
                while (keys.hasNext()) {
                    val found = findTokenRecursive(node.opt(keys.next()), depth + 1)
                    if (found != null) return found
                }
            }
            is JSONArray -> {
                for (i in 0 until node.length()) {
                    val found = findTokenRecursive(node.opt(i), depth + 1)
                    if (found != null) return found
                }
            }
        }
        return null
    }

    private fun extractInitialDataJson(html: String): String? {
        val markers = listOf(
            "window[\"ytInitialData\"] = ",
            "var ytInitialData = "
        )
        for (marker in markers) {
            val idx = html.indexOf(marker)
            if (idx < 0) continue
            val start = idx + marker.length
            val braceStart = html.indexOf('{', start)
            if (braceStart < 0 || braceStart - start > 10) continue
            val end = findMatchingBrace(html, braceStart)
            if (end > braceStart) {
                return html.substring(braceStart, end + 1)
            }
        }
        return null
    }

    private fun findMatchingBrace(s: String, openIndex: Int): Int {
        var depth = 0
        var inString = false
        var escape = false
        for (i in openIndex until s.length) {
            val c = s[i]
            if (escape) {
                escape = false
                continue
            }
            if (c == '\\' && inString) {
                escape = true
                continue
            }
            if (c == '"') {
                inString = !inString
                continue
            }
            if (!inString) {
                if (c == '{') depth++
                else if (c == '}') {
                    depth--
                    if (depth == 0) return i
                }
            }
        }
        return -1
    }

    private fun httpGet(urlStr: String): String? {
        val conn = (URL(urlStr).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("User-Agent", DESKTOP_UA)
            setRequestProperty("Accept-Language", "en-US,en;q=0.9")
            setRequestProperty("Cookie", "CONSENT=YES+1")
        }
        activeConnection = conn
        return try {
            val stream = if (conn.responseCode in 200..299) conn.inputStream else return null
            stream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] GET failed for $urlStr: ${e.message}")
            null
        } finally {
            if (activeConnection === conn) activeConnection = null
            conn.disconnect()
        }
    }

    private fun httpPostJson(urlStr: String, body: String): String {
        val conn = (URL(urlStr).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("User-Agent", DESKTOP_UA)
            setRequestProperty("Content-Type", "application/json; charset=UTF-8")
            setRequestProperty("Origin", "https://www.youtube.com")
            setRequestProperty("Accept-Language", "en-US,en;q=0.9")
        }
        activeConnection = conn
        return try {
            OutputStreamWriter(conn.outputStream, Charsets.UTF_8).use { it.write(body) }
            val code = conn.responseCode
            if (code !in 200..299) {
                throw IllegalStateException("HTTP $code")
            }
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            if (activeConnection === conn) activeConnection = null
            conn.disconnect()
        }
    }

    companion object {
        private val API_KEY_REGEX = Regex(""""INNERTUBE_API_KEY"\s*:\s*"([^"]+)"""")
        private val CLIENT_VER_REGEX = Regex(""""INNERTUBE_CLIENT_VERSION"\s*:\s*"([^"]+)"""")
    }
}
