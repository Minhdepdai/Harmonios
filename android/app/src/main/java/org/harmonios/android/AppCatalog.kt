package org.harmonios.android

import android.content.Context
import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import org.json.JSONObject
import java.io.File

data class GuestAppEntry(
    val id: String,
    val name: String,
    val bundleId: String,
    val version: String,
    val executablePath: String,
    val sysrootPath: String,
    val dataRootPath: String,
    val targetElfPath: String = "",
    val icon: Bitmap?,
    val isBundled: Boolean,
    val statusNote: String = ""
)

object AppCatalog {
    fun ensureBundledGuestStaged(context: Context): GuestAppEntry? {
        val guestRoot = File(context.filesDir, "guest")
        val targetDir = File(guestRoot, "target")
        val sysrootDir = File(guestRoot, "sysroot")
        val dataRootDir = File(guestRoot, "data").apply { mkdirs() }

        val marker = File(guestRoot, ".staged_v2")
        if (!marker.exists()) {
            copyAssetTree(context.assets, "target/manifest.json", File(targetDir, "manifest.json"))
            runCatching {
                copyAssetTree(context.assets, "target/icon.png", File(targetDir, "icon.png"))
            }
            val manifestPreview = JSONObject(File(targetDir, "manifest.json").readText())
            val bundleDirName = manifestPreview.getString("bundleDirectory")
            copyAssetTree(context.assets, "target/bundle", File(targetDir, bundleDirName))
            copyAssetTree(context.assets, "sysroot", sysrootDir)
            marker.writeText("ok")
        } else {
            val iconOut = File(targetDir, "icon.png")
            if (!iconOut.exists()) {
                runCatching { copyAssetTree(context.assets, "target/icon.png", iconOut) }
            }
        }

        val manifestFile = File(targetDir, "manifest.json")
        if (!manifestFile.exists()) return null
        val manifest = JSONObject(manifestFile.readText())
        val bundleDir = manifest.getString("bundleDirectory")
        val execName = manifest.getString("executable")
        val execFile = File(File(targetDir, bundleDir), execName)
        execFile.setExecutable(true)

        val iconFile = File(targetDir, "icon.png")
        val iconBmp = if (iconFile.exists()) BitmapFactory.decodeFile(iconFile.absolutePath) else null

        return GuestAppEntry(
            id = "bundled-calculator",
            name = manifest.optString("name", execName),
            bundleId = manifest.optString("bundleId", "unknown"),
            version = manifest.optString("version", "1.0"),
            executablePath = execFile.absolutePath,
            sysrootPath = sysrootDir.absolutePath,
            dataRootPath = dataRootDir.absolutePath,
            icon = iconBmp,
            isBundled = true,
            statusNote = "AOT Ready · Turnip Vulkan 1.4"
        )
    }

    fun listImportedPackages(context: Context): List<File> {
        val dir = File(context.filesDir, "imported")
        if (!dir.exists()) return emptyList()
        return dir.listFiles()
            ?.filter { it.isFile && (it.name.endsWith(".ipa", true) || it.name.endsWith(".tipa", true) || it.name.endsWith(".deb", true)) }
            ?.sortedByDescending { it.lastModified() }
            ?: emptyList()
    }

    fun copyAssetTree(am: AssetManager, assetPath: String, outDir: File) {
        val entries = am.list(assetPath) ?: return
        if (entries.isEmpty()) {
            outDir.parentFile?.mkdirs()
            am.open(assetPath).use { input ->
                outDir.outputStream().use { output ->
                    input.copyTo(output)
                }
            }
        } else {
            outDir.mkdirs()
            for (entry in entries) {
                copyAssetTree(am, "$assetPath/$entry", File(outDir, entry))
            }
        }
    }
}
