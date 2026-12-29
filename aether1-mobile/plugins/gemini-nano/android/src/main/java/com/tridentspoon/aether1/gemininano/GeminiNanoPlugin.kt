package com.tridentspoon.aether1.gemininano

import android.app.Activity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.genai.common.DownloadStatus
import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.prompt.Content
import com.google.mlkit.genai.prompt.GenerateContentRequest
import com.google.mlkit.genai.prompt.Generation
import com.google.mlkit.genai.prompt.TextPart
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

@InvokeArg
internal class ChatMessageArg {
    lateinit var role: String
    lateinit var text: String
}

@InvokeArg
internal class GenerateArgs {
    var messages: List<ChatMessageArg> = emptyList()
    var temperature: Float? = null
    var topK: Int? = null
    var maxOutputTokens: Int? = null
}

/**
 * Optional on-device Gemini Nano bridge backed by Android AICore via the
 * ML Kit GenAI Prompt API (`com.google.mlkit:genai-prompt:1.0.0`).
 *
 * Inference runs locally on-device with no API key. Google's ML Kit GenAI API
 * Additional Terms of Service apply. Unsupported devices and devices with
 * unlocked bootloaders report `status = "unavailable"`.
 */
@TauriPlugin
class GeminiNanoPlugin(private val activity: Activity) : Plugin(activity) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Command
    fun status(invoke: Invoke) {
        scope.launch {
            try {
                val model = Generation.getClient()
                when (model.checkStatus()) {
                    FeatureStatus.AVAILABLE -> {
                        val tokenLimit = runCatching { model.getTokenLimit() }.getOrNull()
                        val ret = JSObject().apply {
                            put("status", "available")
                            put("message", "Gemini Nano is ready on this device.")
                            if (tokenLimit != null) {
                                put("tokenLimit", tokenLimit)
                            }
                        }
                        invoke.resolve(ret)
                    }
                    FeatureStatus.DOWNLOADABLE -> {
                        invoke.resolve(
                            JSObject().apply {
                                put("status", "downloadable")
                                put(
                                    "message",
                                    "Gemini Nano is supported on this device and can be downloaded via Android AICore.",
                                )
                            },
                        )
                    }
                    FeatureStatus.DOWNLOADING -> {
                        invoke.resolve(
                            JSObject().apply {
                                put("status", "downloading")
                                put("message", "Gemini Nano is currently downloading via Android AICore.")
                            },
                        )
                    }
                    else -> {
                        invoke.resolve(
                            JSObject().apply {
                                put("status", "unavailable")
                                put(
                                    "message",
                                    "Gemini Nano is unavailable on this device (unsupported hardware, AICore not updated, or unlocked bootloader).",
                                )
                            },
                        )
                    }
                }
            } catch (e: Exception) {
                invoke.resolve(
                    JSObject().apply {
                        put("status", "unavailable")
                        put(
                            "message",
                            "AICore status check failed: ${e.message ?: e.javaClass.simpleName}",
                        )
                    },
                )
            }
        }
    }

    @Command
    fun download(invoke: Invoke) {
        scope.launch {
            try {
                val model = Generation.getClient()
                when (model.checkStatus()) {
                    FeatureStatus.AVAILABLE -> {
                        invoke.resolve(
                            JSObject().apply {
                                put("status", "already_available")
                                put("bytesDownloaded", 0L)
                                put("message", "Gemini Nano is already downloaded and ready.")
                            },
                        )
                        return@launch
                    }
                    FeatureStatus.DOWNLOADING -> {
                        invoke.resolve(
                            JSObject().apply {
                                put("status", "downloading")
                                put("bytesDownloaded", 0L)
                                put("message", "Gemini Nano download is already in progress.")
                            },
                        )
                        return@launch
                    }
                    FeatureStatus.UNAVAILABLE -> {
                        invoke.resolve(
                            JSObject().apply {
                                put("status", "unavailable")
                                put("bytesDownloaded", 0L)
                                put(
                                    "message",
                                    "Gemini Nano is unavailable on this device and cannot be downloaded.",
                                )
                            },
                        )
                        return@launch
                    }
                }

                var bytes = 0L
                var finalStatus = "completed"
                var finalMessage = "Gemini Nano download completed."

                model.download().collect { state ->
                    when (state) {
                        is DownloadStatus.DownloadStarted -> {
                            finalStatus = "downloading"
                            finalMessage = "Gemini Nano download started."
                        }
                        is DownloadStatus.DownloadProgress -> {
                            bytes = state.totalBytesDownloaded
                        }
                        DownloadStatus.DownloadCompleted -> {
                            finalStatus = "completed"
                            finalMessage = "Gemini Nano download completed."
                        }
                        is DownloadStatus.DownloadFailed -> {
                            finalStatus = "failed"
                            finalMessage =
                                "Gemini Nano download failed: ${state.e.message ?: state.e.javaClass.simpleName}"
                        }
                    }
                }

                invoke.resolve(
                    JSObject().apply {
                        put("status", finalStatus)
                        put("bytesDownloaded", bytes)
                        put("message", finalMessage)
                    },
                )
            } catch (e: Exception) {
                invoke.reject("Gemini Nano download failed: ${e.message ?: e.javaClass.simpleName}")
            }
        }
    }

    @Command
    fun generate(invoke: Invoke) {
        val args = try {
            invoke.parseArgs(GenerateArgs::class.java)
        } catch (e: Exception) {
            invoke.reject("Invalid Gemini Nano request: ${e.message ?: e.javaClass.simpleName}")
            return
        }

        if (args.messages.isEmpty()) {
            invoke.reject("Provide at least one message for Gemini Nano.")
            return
        }

        scope.launch {
            try {
                val model = Generation.getClient()
                if (model.checkStatus() != FeatureStatus.AVAILABLE) {
                    invoke.reject(
                        "Gemini Nano is not currently available on this device. Check status or download the model via AICore first.",
                    )
                    return@launch
                }

                val contents = args.messages.map { msg ->
                    val role = if (msg.role.equals("model", ignoreCase = true)) {
                        Content.Role.MODEL
                    } else {
                        Content.Role.USER
                    }
                    Content.Builder()
                        .setRole(role)
                        .addPart(TextPart(msg.text))
                        .build()
                }

                val builder = GenerateContentRequest.Builder(contents)
                args.temperature?.let { builder.temperature = it }
                args.topK?.let { builder.topK = it }
                args.maxOutputTokens?.let { builder.maxOutputTokens = it }

                val response = model.generateContent(builder.build())
                val text = response.candidates.firstOrNull()?.text.orEmpty()
                if (text.isEmpty()) {
                    invoke.reject("Gemini Nano returned an empty response.")
                    return@launch
                }

                invoke.resolve(
                    JSObject().apply {
                        put("text", text)
                        put("model", "gemini-nano")
                    },
                )
            } catch (e: Exception) {
                invoke.reject("Gemini Nano generation failed: ${e.message ?: e.javaClass.simpleName}")
            }
        }
    }
}
