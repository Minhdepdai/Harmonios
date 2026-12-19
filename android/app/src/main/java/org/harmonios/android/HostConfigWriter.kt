package org.harmonios.android

import android.content.Context
import android.os.LocaleList
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class SimFeatureFlags(
    val wallpaperEnabled: Boolean = false,
    val widgetsEnabled: Boolean = false,
    val deviceModel: String = DevicePresets.DEFAULT_MODEL
)

/**
 * Persists Android simulator configuration and writes the JSON config files
 * consumed by the shared Rust/C++ runtime under
 * `<iosRoot>/System/Library/Caches/harmonios/`:
 * - `features.json` (`wallpaperEnabled`, `widgetsEnabled`, `deviceModel`)
 * - `host_locale.json` (`locale`, `region`, `languages`)
 */
object HostConfigWriter {
    private const val TAG = "HarmoniosHostConfig"
    private const val PREFS_NAME = "harmonios_prefs"
    private const val KEY_WALLPAPER = "feature_wallpaper_enabled"
    private const val KEY_WIDGETS = "feature_widgets_enabled"
    private const val KEY_DEVICE_MODEL = "sim_device_model"

    fun loadFeatureFlags(context: Context): SimFeatureFlags {
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        return SimFeatureFlags(
            wallpaperEnabled = prefs.getBoolean(KEY_WALLPAPER, false),
            widgetsEnabled = prefs.getBoolean(KEY_WIDGETS, false),
            deviceModel = prefs.getString(KEY_DEVICE_MODEL, DevicePresets.DEFAULT_MODEL)
                ?.takeIf { it.isNotBlank() }
                ?: DevicePresets.DEFAULT_MODEL
        )
    }

    fun saveFeatureFlags(context: Context, flags: SimFeatureFlags, iosRoot: File? = null) {
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        prefs.edit()
            .putBoolean(KEY_WALLPAPER, flags.wallpaperEnabled)
            .putBoolean(KEY_WIDGETS, flags.widgetsEnabled)
            .putString(KEY_DEVICE_MODEL, flags.deviceModel)
            .apply()
        val root = iosRoot ?: File(context.filesDir, "guest/sysroot")
        writeFeaturesJson(root, flags)
    }

    fun writeFeaturesJson(iosRoot: File, flags: SimFeatureFlags) {
        runCatching {
            val cacheDir = File(iosRoot, "System/Library/Caches/harmonios").apply { mkdirs() }
            val json = JSONObject().apply {
                put("wallpaperEnabled", flags.wallpaperEnabled)
                put("widgetsEnabled", flags.widgetsEnabled)
                put("deviceModel", flags.deviceModel)
            }
            File(cacheDir, "features.json").writeText(json.toString(2))
        }.onFailure { err ->
            Log.w(TAG, "Failed to write features.json: ${err.message}")
        }
    }

    fun writeHostLocaleJson(iosRoot: File) {
        runCatching {
            val cacheDir = File(iosRoot, "System/Library/Caches/harmonios").apply { mkdirs() }
            val localeList = LocaleList.getDefault()
            val primary = if (localeList.size() > 0) localeList.get(0) else java.util.Locale.getDefault()
            val localeTag = primary.toLanguageTag().ifEmpty { "en-US" }
            val region = primary.country.orEmpty().ifEmpty { "US" }
            val languages = JSONArray()
            for (i in 0 until localeList.size().coerceAtMost(4)) {
                val tag = localeList.get(i).toLanguageTag()
                if (tag.isNotEmpty()) {
                    languages.put(tag)
                }
            }
            if (languages.length() == 0) {
                languages.put(localeTag)
            }
            val json = JSONObject().apply {
                put("locale", localeTag)
                put("region", region)
                put("languages", languages)
            }
            File(cacheDir, "host_locale.json").writeText(json.toString())
        }.onFailure { err ->
            Log.w(TAG, "Failed to write host_locale.json: ${err.message}")
        }
    }

    fun syncAll(context: Context, iosRoot: File? = null): SimFeatureFlags {
        val root = iosRoot ?: File(context.filesDir, "guest/sysroot")
        val flags = loadFeatureFlags(context)
        writeFeaturesJson(root, flags)
        writeHostLocaleJson(root)
        return flags
    }
}
