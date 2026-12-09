package org.harmonios.android

import android.content.Context
import android.net.Uri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

data class IpswImportProgress(
    val percent: Int,
    val message: String
)

object IpswImporter {
    const val RECOMMENDED_IPSW_TITLE = "iOS 27.0 (24A437) · iPhone 14 Plus"
    const val RECOMMENDED_IPSW_FILENAME = "iPhone14,8_27.0_24A437_Restore.ipsw"
    const val RECOMMENDED_IPSW_URL =
        "https://updates.cdn-apple.com/2026FallFCS/5a9846a4-a676-4a3a-baa3-e8aa88bbe6bc/iPhone14,8_27.0_24A437_Restore.ipsw"

    /**
     * Runs our bundled pure-Rust `libhm_converter_cli.so import-ipsw` directly against
     * the user-selected SAF `.ipsw` file descriptor (zero 8 GB copy!) to generate:
     * - `files/guest/sysroot/libhm_ioscache.so`
     * - `files/guest/sysroot/cache-data.pack`
     * - `files/guest/sysroot/cache-info.json`
     * - `files/guest/sysroot/System/Library/{Fonts,Frameworks,PrivateFrameworks}`
     */
    suspend fun importFromUri(
        context: Context,
        ipswUri: Uri,
        onProgress: (IpswImportProgress) -> Unit
    ): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val cli = File(context.applicationInfo.nativeLibraryDir, "libhm_converter_cli.so")
            if (!cli.exists()) {
                error("Bundled converter binary missing: ${cli.absolutePath}")
            }
            val sysrootDir = File(context.filesDir, "guest/sysroot").apply { mkdirs() }
            val logFile = File(context.cacheDir, "ipsw_import.log")
            logFile.writeText("")

            val pfd = context.contentResolver.openFileDescriptor(ipswUri, "r")
                ?: error("Unable to open selected IPSW file")

            onProgress(IpswImportProgress(1, "Opening IPSW firmware..."))

            val tailJob = launch {
                var lastPct = 1
                var lastMsg = "Opening IPSW firmware..."
                while (true) {
                    delay(350)
                    runCatching {
                        if (logFile.exists()) {
                            val lines = logFile.readLines()
                            val lastProg = lines.lastOrNull { it.startsWith("PROGRESS ") }
                            if (lastProg != null) {
                                val parts = lastProg.removePrefix("PROGRESS ").split(" ", limit = 2)
                                val pct = parts.getOrNull(0)?.toIntOrNull()?.coerceIn(0, 100) ?: lastPct
                                val msg = parts.getOrNull(1)?.trim().orEmpty().ifEmpty { lastMsg }
                                if (pct != lastPct || msg != lastMsg) {
                                    lastPct = pct
                                    lastMsg = msg
                                    onProgress(IpswImportProgress(pct, msg))
                                }
                            }
                        }
                    }
                }
            }

            val exitCode = try {
                pfd.use {
                    NativeBridge.runConverterImportIpsw(
                        cli.absolutePath,
                        it.fd,
                        sysrootDir.absolutePath,
                        logFile.absolutePath
                    )
                }
            } finally {
                tailJob.cancel()
            }

            if (exitCode != 0) {
                val tailLines = runCatching { logFile.readLines().takeLast(10) }.getOrDefault(emptyList())
                tailLines.forEach { android.util.Log.e("HarmoniosIpsw", "LOG: $it") }
                error("IPSW import failed (exit=$exitCode)\n${tailLines.joinToString("\n")}")
            }

            val cacheReady = File(sysrootDir, "libhm_ioscache.so").exists()
            val packReady = File(sysrootDir, "cache-data.pack").exists()
            if (!cacheReady || !packReady) {
                error("IPSW import completed but ioscache or cache-data.pack is missing")
            }

            onProgress(IpswImportProgress(100, "iOS system cache & data pack ready"))
            "Imported IPSW successfully — ioscache & cache-data.pack are ready"
        }
    }
}
