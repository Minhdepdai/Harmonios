package org.harmonios.android

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.util.Base64
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors
import java.util.zip.GZIPInputStream

/**
 * Android host-side Kit bridges for running iOS guests:
 * - NSURLSession HTTP/HTTPS bridge (HttpURLConnection pool)
 * - CoreHaptics / UIFeedbackGenerator bridge (VibratorManager)
 * - UIActivityViewController / openURL Share bridge (Intent.ACTION_SEND / ACTION_VIEW)
 */
class GuestKitBridges(private val context: Context) {
    private val httpPool = Executors.newFixedThreadPool(6)

    fun pollAndDispatch(
        handle: Long,
        onDocumentPickerRequest: (requestId: Long, multiple: Boolean, dataRoot: String) -> Unit
    ) {
        if (handle == 0L) return

        // 1. Haptics
        val hapticMs = NativeBridge.pollHapticsDurationMs()
        if (hapticMs > 0) {
            triggerHaptic(hapticMs)
        }

        // 2. NSURLSession HTTP requests
        val httpJson = NativeBridge.pollHttpRequests(handle)
        if (httpJson.isNotEmpty() && httpJson.startsWith("[")) {
            runCatching {
                val arr = JSONArray(httpJson)
                for (i in 0 until arr.length()) {
                    val req = arr.getJSONObject(i)
                    dispatchHttpRequest(handle, req)
                }
            }.onFailure { err ->
                Log.w(TAG, "pollHttpRequests parse error: ${err.message}")
            }
        }

        // 3. Share Sheet / OpenURL
        val shareJson = NativeBridge.pollShare(handle)
        if (shareJson.isNotEmpty() && shareJson.startsWith("{")) {
            runCatching {
                val obj = JSONObject(shareJson)
                val reqId = obj.optLong("id", 0L)
                val items = obj.optJSONArray("items")
                handleShareRequest(handle, reqId, items)
            }.onFailure { err ->
                Log.w(TAG, "pollShare error: ${err.message}")
            }
        }

        // 4. Document Picker
        val pickerJson = NativeBridge.pollDocumentPicker(handle)
        if (pickerJson.isNotEmpty() && pickerJson.startsWith("{")) {
            runCatching {
                val obj = JSONObject(pickerJson)
                val reqId = obj.optLong("id", 0L)
                val multiple = obj.optBoolean("multiple", false)
                val dataRoot = obj.optString("dataRoot", "")
                if (reqId != 0L) {
                    onDocumentPickerRequest(reqId, multiple, dataRoot)
                }
            }.onFailure { err ->
                Log.w(TAG, "pollDocumentPicker error: ${err.message}")
            }
        }
    }

    private fun dispatchHttpRequest(handle: Long, req: JSONObject) {
        val reqId = req.optLong("id", 0L)
        val urlStr = req.optString("url", "")
        val method = req.optString("method", "GET").uppercase().ifEmpty { "GET" }
        val timeoutMs = req.optInt("timeoutMs", 30000).coerceIn(3000, 120000)
        val bodyB64 = req.optString("bodyBase64", "")
        val headersArr = req.optJSONArray("headers")

        httpPool.execute {
            var conn: HttpURLConnection? = null
            try {
                val url = URL(urlStr)
                conn = (url.openConnection() as HttpURLConnection).apply {
                    requestMethod = method
                    connectTimeout = timeoutMs
                    readTimeout = timeoutMs
                    instanceFollowRedirects = true
                    doInput = true
                }
                if (headersArr != null) {
                    for (h in 0 until headersArr.length()) {
                        val pair = headersArr.optJSONArray(h) ?: continue
                        val k = pair.optString(0, "")
                        val v = pair.optString(1, "")
                        if (k.isNotEmpty()) {
                            conn.addRequestProperty(k, v)
                        }
                    }
                }
                if (bodyB64.isNotEmpty()) {
                    val bodyBytes = Base64.decode(bodyB64, Base64.DEFAULT)
                    if (bodyBytes.isNotEmpty() && method != "GET" && method != "HEAD") {
                        conn.doOutput = true
                        conn.outputStream.use { it.write(bodyBytes) }
                    }
                }

                val statusCode = conn.responseCode
                val rawStream: InputStream? = if (statusCode in 200..399) conn.inputStream else conn.errorStream
                val encoding = conn.contentEncoding?.lowercase().orEmpty()
                val decompressed = encoding.contains("gzip")
                val bodyBytes = if (rawStream != null) {
                    val stream = if (decompressed) GZIPInputStream(rawStream) else rawStream
                    stream.use { input ->
                        val out = ByteArrayOutputStream()
                        val buf = ByteArray(16384)
                        while (true) {
                            val n = input.read(buf)
                            if (n <= 0) break
                            out.write(buf, 0, n)
                        }
                        out.toByteArray()
                    }
                } else {
                    ByteArray(0)
                }

                val respHeaders = JSONObject()
                conn.headerFields?.forEach { (k, values) ->
                    if (!k.isNullOrEmpty() && !values.isNullOrEmpty()) {
                        val lower = k.lowercase()
                        if (decompressed && (lower == "content-encoding" || lower == "content-length")) {
                            return@forEach
                        }
                        respHeaders.put(k, values.joinToString(", "))
                    }
                }
                NativeBridge.postHttpResponse(
                    handle,
                    reqId,
                    statusCode,
                    respHeaders.toString(),
                    bodyBytes,
                    0,
                    ""
                )
            } catch (e: Throwable) {
                Log.w(TAG, "HTTP $method $urlStr failed: ${e.message}")
                NativeBridge.postHttpResponse(
                    handle,
                    reqId,
                    0,
                    "{}",
                    ByteArray(0),
                    -1009,
                    e.message ?: "Network error"
                )
            } finally {
                conn?.disconnect()
            }
        }
    }

    private fun triggerHaptic(durationMs: Int) {
        runCatching {
            val vibrator = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val vm = context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager
                vm?.defaultVibrator
            } else {
                @Suppress("DEPRECATION")
                context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
            } ?: return
            if (!vibrator.hasVibrator()) return
            vibrator.vibrate(
                VibrationEffect.createOneShot(
                    durationMs.toLong().coerceIn(5L, 120L),
                    VibrationEffect.DEFAULT_AMPLITUDE
                )
            )
        }
    }

    private fun handleShareRequest(handle: Long, reqId: Long, items: JSONArray?) {
        val textParts = mutableListOf<String>()
        var openUrl: String? = null
        if (items != null) {
            for (i in 0 until items.length()) {
                val item = items.optJSONObject(i) ?: continue
                val type = item.optString("type", "")
                val value = item.optString("value", "")
                if (value.isNotEmpty()) {
                    if (type == "url" && openUrl == null) openUrl = value
                    textParts.add(value)
                }
            }
        }
        val sent = runCatching {
            if (textParts.isEmpty()) return@runCatching false
            val sendIntent = Intent(Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(Intent.EXTRA_TEXT, textParts.joinToString("\n"))
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            val chooser = Intent.createChooser(sendIntent, "Share").apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(chooser)
            true
        }.getOrDefault(false)
        NativeBridge.postShareResult(handle, reqId, sent)
    }

    fun shutdown() {
        httpPool.shutdownNow()
    }

    companion object {
        private const val TAG = "HarmoniosKits"
    }
}
