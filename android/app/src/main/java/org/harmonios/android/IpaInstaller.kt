package org.harmonios.android

import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID
import java.util.zip.ZipInputStream

object IpaInstaller {
    private const val TAG = "HarmoniosIpaInstaller"

    fun importFromUri(context: Context, uri: Uri, displayName: String?): GuestAppEntry {
        val appsDir = File(context.filesDir, "installed_apps").apply { mkdirs() }
        val appId = "app_" + UUID.randomUUID().toString().take(8)
        val appRoot = File(appsDir, appId).apply { mkdirs() }
        val targetDir = File(appRoot, "target").apply { mkdirs() }
        val dataRoot = File(appRoot, "data").apply { mkdirs() }

        var appBundleRelDir: String? = null
        val input = context.contentResolver.openInputStream(uri)
            ?: error("Unable to open selected file")
        input.use { raw ->
            ZipInputStream(raw.buffered()).use { zis ->
                while (true) {
                    val entry = zis.nextEntry ?: break
                    val name = entry.name.replace('\\', '/')
                    val payloadPrefix = "Payload/"
                    if (name.startsWith(payloadPrefix)) {
                        val rel = name.removePrefix(payloadPrefix)
                        val firstSeg = rel.substringBefore('/')
                        if (firstSeg.endsWith(".app")) {
                            if (appBundleRelDir == null) appBundleRelDir = firstSeg
                            if (rel.isNotEmpty() && !rel.contains("..")) {
                                val outFile = File(targetDir, rel)
                                if (entry.isDirectory) {
                                    outFile.mkdirs()
                                } else {
                                    outFile.parentFile?.mkdirs()
                                    outFile.outputStream().use { out -> zis.copyTo(out) }
                                }
                            }
                        }
                    }
                    zis.closeEntry()
                }
            }
        }

        val bundleDirName = appBundleRelDir
            ?: error("No Payload/*.app bundle found in ${displayName ?: "package"}")
        val bundleDir = File(targetDir, bundleDirName)
        val infoPlistFile = File(bundleDir, "Info.plist")
        val plistMap = if (infoPlistFile.exists()) parsePlistStrings(infoPlistFile.readBytes()) else emptyMap()

        val fallbackName = bundleDirName.removeSuffix(".app")
        val appName = plistMap["CFBundleDisplayName"]
            ?: plistMap["CFBundleName"]
            ?: fallbackName
        val bundleId = plistMap["CFBundleIdentifier"] ?: "local.$appId"
        val version = plistMap["CFBundleShortVersionString"]
            ?: plistMap["CFBundleVersion"]
            ?: "1.0"
        val execName = plistMap["CFBundleExecutable"] ?: fallbackName
        val execFile = File(bundleDir, execName)
        if (!execFile.exists()) {
            error("Executable $execName not found inside $bundleDirName")
        }
        execFile.setExecutable(true)

        // Pick best PNG icon from the bundle.
        val iconFile = bundleDir.listFiles()
            ?.filter { it.isFile && it.name.endsWith(".png", true) && it.name.contains("Icon", true) }
            ?.maxByOrNull { it.length() }
        val savedIcon = File(targetDir, "icon.png")
        if (iconFile != null) {
            runCatching { iconFile.copyTo(savedIcon, overwrite = true) }
        }

        val manifest = JSONObject().apply {
            put("id", appId)
            put("name", appName)
            put("bundleId", bundleId)
            put("version", version)
            put("bundleDirectory", bundleDirName)
            put("executable", execName)
            put("sourceFile", displayName ?: "imported.ipa")
            put("installedAt", System.currentTimeMillis())
        }
        File(targetDir, "manifest.json").writeText(manifest.toString(2))

        // On-device pure-Rust AOT ELF generation (no PC, no clang, no signing required).
        val aotElfFile = File(targetDir, "aot_target.so")
        val aotError = buildTargetElfOnDevice(context, execFile, "libhm_target_$appId.so", aotElfFile)
        val hasAot = aotError == null && aotElfFile.exists() && aotElfFile.length() > 0
        Log.i(TAG, "Imported $appName ($bundleId v$version) hasAot=$hasAot err=$aotError")

        val sysrootPath = File(context.filesDir, "guest/sysroot").absolutePath
        val iconBmp = if (savedIcon.exists()) BitmapFactory.decodeFile(savedIcon.absolutePath) else null
        return GuestAppEntry(
            id = appId,
            name = appName,
            bundleId = bundleId,
            version = version,
            executablePath = execFile.absolutePath,
            sysrootPath = sysrootPath,
            dataRootPath = dataRoot.absolutePath,
            targetElfPath = if (hasAot) aotElfFile.absolutePath else "",
            icon = iconBmp,
            isBundled = false,
            statusNote = if (hasAot) "AOT Ready · On-Device W^X" else "AOT failed: ${aotError ?: "unknown"}"
        )
    }

    fun buildTargetElfOnDevice(
        context: Context,
        execFile: File,
        soname: String,
        outElf: File
    ): String? {
        val nativeDir = File(context.applicationInfo.nativeLibraryDir)
        val converterBin = File(nativeDir, "libhm_converter_cli.so")
        val localIosCache = File(context.filesDir, "guest/sysroot/libhm_ioscache.so")
        val splitIosCache = File(nativeDir, "libhm_ioscache.so")
        val iosCache = when {
            localIosCache.exists() -> localIosCache
            splitIosCache.exists() -> splitIosCache
            else -> null
        }
        if (!converterBin.exists()) return "libhm_converter_cli.so missing"
        if (iosCache == null) return "libhm_ioscache.so missing (import an .ipsw in Setup Wizard first)"
        val cacheInfoFile = File(context.filesDir, "guest/sysroot/cache-info.json")
        if (!cacheInfoFile.exists()) {
            runCatching {
                AppCatalog.copyAssetTree(context.assets, "cache-info.json", cacheInfoFile)
            }
        }
        return runCatching {
            val pb = ProcessBuilder(
                converterBin.absolutePath,
                "build-target-elf",
                execFile.absolutePath,
                iosCache.absolutePath,
                soname,
                outElf.absolutePath
            )
            if (cacheInfoFile.exists()) {
                pb.environment()["HM_CACHE_INFO"] = cacheInfoFile.absolutePath
            }
            val dataPackFile = File(context.filesDir, "guest/sysroot/cache-data.pack")
            if (dataPackFile.exists()) {
                pb.environment()["HM_CACHE_DATA_PACK"] = dataPackFile.absolutePath
            }
            val proc = pb.redirectErrorStream(true).start()
            val output = proc.inputStream.bufferedReader().readText()
            val code = proc.waitFor()
            Log.i(TAG, "converter exit=$code output=${output.take(400)}")
            if (code == 0 && outElf.exists()) null else "exit=$code: ${output.trim().takeLast(200)}"
        }.getOrElse { it.message ?: "exec-error" }
    }

    fun listInstalledApps(context: Context): List<GuestAppEntry> {
        val appsDir = File(context.filesDir, "installed_apps")
        if (!appsDir.exists()) return emptyList()
        val sysrootPath = File(context.filesDir, "guest/sysroot").absolutePath
        return appsDir.listFiles()
            ?.filter { it.isDirectory }
            ?.mapNotNull { appRoot ->
                val targetDir = File(appRoot, "target")
                val manifestFile = File(targetDir, "manifest.json")
                if (!manifestFile.exists()) return@mapNotNull null
                runCatching {
                    val m = JSONObject(manifestFile.readText())
                    val bundleDir = m.getString("bundleDirectory")
                    val execName = m.getString("executable")
                    val execFile = File(File(targetDir, bundleDir), execName)
                    val iconFile = File(targetDir, "icon.png")
                    val iconBmp = if (iconFile.exists()) BitmapFactory.decodeFile(iconFile.absolutePath) else null
                    val aotFile = File(targetDir, "aot_target.so")
                    val hasAot = aotFile.exists() && aotFile.length() > 0
                    GuestAppEntry(
                        id = m.optString("id", appRoot.name),
                        name = m.optString("name", execName),
                        bundleId = m.optString("bundleId", "unknown"),
                        version = m.optString("version", "1.0"),
                        executablePath = execFile.absolutePath,
                        sysrootPath = sysrootPath,
                        dataRootPath = File(appRoot, "data").apply { mkdirs() }.absolutePath,
                        targetElfPath = if (hasAot) aotFile.absolutePath else "",
                        icon = iconBmp,
                        isBundled = false,
                        statusNote = if (hasAot) "AOT Ready · On-Device W^X" else "Imported IPA · Needs AOT"
                    )
                }.getOrNull()
            }
            ?.sortedBy { it.name.lowercase() }
            ?: emptyList()
    }

    fun deleteInstalledApp(context: Context, appId: String): Boolean {
        val dir = File(File(context.filesDir, "installed_apps"), appId)
        return dir.exists() && dir.deleteRecursively()
    }

    /** Minimal XML + Apple binary plist (bplist00) top-level string extractor. */
    private fun parsePlistStrings(bytes: ByteArray): Map<String, String> {
        if (bytes.size >= 8 && bytes.copyOfRange(0, 8).decodeToString() == "bplist00") {
            return parseBinaryPlistStrings(bytes)
        }
        val text = bytes.decodeToString()
        val result = mutableMapOf<String, String>()
        val regex = Regex("<key>([^<]+)</key>\\s*<string>([^<]*)</string>")
        for (m in regex.findAll(text)) {
            result[m.groupValues[1]] = m.groupValues[2]
        }
        return result
    }

    private fun parseBinaryPlistStrings(data: ByteArray): Map<String, String> {
        if (data.size < 40) return emptyMap()
        return runCatching {
            val trailerOff = data.size - 32
            val offsetSize = data[trailerOff + 6].toInt() and 0xFF
            val refSize = data[trailerOff + 7].toInt() and 0xFF
            val numObjects = ByteBuffer.wrap(data, trailerOff + 8, 8).order(ByteOrder.BIG_ENDIAN).long.toInt()
            val topObject = ByteBuffer.wrap(data, trailerOff + 16, 8).order(ByteOrder.BIG_ENDIAN).long.toInt()
            val offsetTableStart = ByteBuffer.wrap(data, trailerOff + 24, 8).order(ByteOrder.BIG_ENDIAN).long.toInt()

            fun readUInt(pos: Int, len: Int): Int {
                var v = 0
                for (i in 0 until len) v = (v shl 8) or (data[pos + i].toInt() and 0xFF)
                return v
            }

            fun objOffset(idx: Int): Int = readUInt(offsetTableStart + idx * offsetSize, offsetSize)

            fun readLength(pos: Int, lowNibble: Int): Pair<Int, Int> {
                if (lowNibble != 0x0F) return lowNibble to (pos + 1)
                val intMarker = data[pos + 1].toInt() and 0xFF
                val intBytes = 1 shl (intMarker and 0x0F)
                return readUInt(pos + 2, intBytes) to (pos + 2 + intBytes)
            }

            fun readString(idx: Int): String? {
                if (idx !in 0 until numObjects) return null
                val off = objOffset(idx)
                val marker = data[off].toInt() and 0xFF
                val type = marker ushr 4
                val (len, start) = readLength(off, marker and 0x0F)
                return when (type) {
                    0x5 -> String(data, start, len, Charsets.US_ASCII)
                    0x6 -> String(data, start, len * 2, Charsets.UTF_16BE)
                    else -> null
                }
            }

            val topOff = objOffset(topObject)
            val topMarker = data[topOff].toInt() and 0xFF
            if ((topMarker ushr 4) != 0xD) return emptyMap()
            val (count, refsStart) = readLength(topOff, topMarker and 0x0F)
            val out = mutableMapOf<String, String>()
            for (i in 0 until count) {
                val keyIdx = readUInt(refsStart + i * refSize, refSize)
                val valIdx = readUInt(refsStart + (count + i) * refSize, refSize)
                val k = readString(keyIdx)
                val v = readString(valIdx)
                if (k != null && v != null) out[k] = v
            }
            out
        }.getOrDefault(emptyMap())
    }
}
