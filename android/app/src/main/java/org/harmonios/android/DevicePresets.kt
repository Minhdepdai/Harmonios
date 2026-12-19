package org.harmonios.android

import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

enum class DeviceCategory {
    IPHONE,
    IPAD
}

data class DevicePreset(
    val model: String,
    val name: String,
    val category: DeviceCategory,
    val width: Int,
    val height: Int,
    val ppi: Int,
    val displayTag: String, // "island" | "notch" | "home" | "pad"
    val genOrder: Int
)

data class RankedDevicePreset(
    val preset: DevicePreset,
    val recommended: Boolean,
    val ratioDiff: Double,
    val aspectLabel: String
)

object DevicePresets {
    const val DEFAULT_MODEL = "iPhone15,3"

    val ALL: List<DevicePreset> = listOf(
        // iPhone 17 series (2025)
        DevicePreset("iPhone18,2", "iPhone 17 Pro Max", DeviceCategory.IPHONE, 1320, 2868, 460, "island", 172),
        DevicePreset("iPhone18,1", "iPhone 17 Pro", DeviceCategory.IPHONE, 1206, 2622, 460, "island", 171),
        // iPhone 16 series (2024)
        DevicePreset("iPhone17,2", "iPhone 16 Pro Max", DeviceCategory.IPHONE, 1320, 2868, 460, "island", 164),
        DevicePreset("iPhone17,1", "iPhone 16 Pro", DeviceCategory.IPHONE, 1206, 2622, 460, "island", 163),
        DevicePreset("iPhone17,4", "iPhone 16 Plus", DeviceCategory.IPHONE, 1290, 2796, 460, "island", 162),
        DevicePreset("iPhone17,3", "iPhone 16", DeviceCategory.IPHONE, 1179, 2556, 460, "island", 161),
        // iPhone 15 series (2023)
        DevicePreset("iPhone16,2", "iPhone 15 Pro Max", DeviceCategory.IPHONE, 1290, 2796, 460, "island", 154),
        DevicePreset("iPhone16,1", "iPhone 15 Pro", DeviceCategory.IPHONE, 1179, 2556, 460, "island", 153),
        DevicePreset("iPhone15,5", "iPhone 15 Plus", DeviceCategory.IPHONE, 1290, 2796, 460, "island", 152),
        DevicePreset("iPhone15,4", "iPhone 15", DeviceCategory.IPHONE, 1179, 2556, 460, "island", 151),
        // iPhone 14 series (2022)
        DevicePreset("iPhone15,3", "iPhone 14 Pro Max", DeviceCategory.IPHONE, 1290, 2796, 460, "island", 144),
        DevicePreset("iPhone15,2", "iPhone 14 Pro", DeviceCategory.IPHONE, 1179, 2556, 460, "island", 143),
        DevicePreset("iPhone14,8", "iPhone 14 Plus", DeviceCategory.IPHONE, 1284, 2778, 458, "notch", 142),
        DevicePreset("iPhone14,7", "iPhone 14", DeviceCategory.IPHONE, 1170, 2532, 460, "notch", 141),
        // iPhone 13 series (2021)
        DevicePreset("iPhone14,3", "iPhone 13 Pro Max", DeviceCategory.IPHONE, 1284, 2778, 458, "notch", 134),
        DevicePreset("iPhone14,2", "iPhone 13 Pro", DeviceCategory.IPHONE, 1170, 2532, 460, "notch", 133),
        DevicePreset("iPhone14,5", "iPhone 13", DeviceCategory.IPHONE, 1170, 2532, 460, "notch", 132),
        DevicePreset("iPhone14,4", "iPhone 13 mini", DeviceCategory.IPHONE, 1080, 2340, 476, "notch", 131),
        // iPhone SE 3 (2022)
        DevicePreset("iPhone14,6", "iPhone SE (3rd gen)", DeviceCategory.IPHONE, 750, 1334, 326, "home", 125),
        // iPhone 12 series (2020)
        DevicePreset("iPhone13,4", "iPhone 12 Pro Max", DeviceCategory.IPHONE, 1284, 2778, 458, "notch", 124),
        DevicePreset("iPhone13,2", "iPhone 12", DeviceCategory.IPHONE, 1170, 2532, 460, "notch", 122),
        // iPhone 11 series (2019)
        DevicePreset("iPhone12,5", "iPhone 11 Pro Max", DeviceCategory.IPHONE, 1242, 2688, 458, "notch", 114),
        DevicePreset("iPhone12,1", "iPhone 11", DeviceCategory.IPHONE, 828, 1792, 326, "notch", 111),
        // iPad series (newest -> oldest)
        DevicePreset("iPad16,5", "iPad Pro 13\" (M4)", DeviceCategory.IPAD, 2064, 2752, 264, "pad", 244),
        DevicePreset("iPad16,3", "iPad Pro 11\" (M4)", DeviceCategory.IPAD, 1668, 2420, 264, "pad", 243),
        DevicePreset("iPad14,10", "iPad Air 13\" (M2)", DeviceCategory.IPAD, 2048, 2732, 264, "pad", 242),
        DevicePreset("iPad14,8", "iPad Air 11\" (M2)", DeviceCategory.IPAD, 1640, 2360, 264, "pad", 241),
        DevicePreset("iPad16,1", "iPad mini (A17 Pro)", DeviceCategory.IPAD, 1488, 2266, 326, "pad", 240),
        DevicePreset("iPad13,18", "iPad (10th gen)", DeviceCategory.IPAD, 1640, 2360, 264, "pad", 221)
    )

    fun find(model: String?): DevicePreset {
        val target = model?.trim().orEmpty().ifEmpty { DEFAULT_MODEL }
        return ALL.firstOrNull { it.model == target }
            ?: ALL.firstOrNull { it.model == DEFAULT_MODEL }
            ?: ALL.first()
    }

    fun formatAspectRatio(width: Int, height: Int): String {
        val shortSide = max(1, min(width, height)).toDouble()
        val longSide = max(width, height).toDouble()
        val ratio = longSide / shortSide
        return when {
            abs(ratio - 16.0 / 9.0) < 0.04 -> "16:9"
            abs(ratio - 4.0 / 3.0) < 0.04 -> "4:3"
            abs(ratio - 19.5 / 9.0) < 0.08 -> "19.5:9"
            else -> String.format("%.1f:9", ratio * 9.0)
        }
    }

    fun rankForHost(
        hostWidth: Int,
        hostHeight: Int,
        filter: DeviceCategory? = null
    ): List<RankedDevicePreset> {
        val hostShort = max(1, min(hostWidth, hostHeight)).toDouble()
        val hostLong = max(hostWidth, hostHeight).toDouble()
        val hostRatio = hostLong / hostShort

        val pool = if (filter == null) ALL else ALL.filter { it.category == filter }
        val scored = pool.map { preset ->
            val devShort = max(1, min(preset.width, preset.height)).toDouble()
            val devLong = max(preset.width, preset.height).toDouble()
            val devRatio = devLong / devShort
            val ratioDiff = abs(devRatio - hostRatio)
            val pxDiff = abs(devShort - hostShort) / hostShort
            RankedDevicePreset(
                preset = preset,
                recommended = false,
                ratioDiff = ratioDiff + pxDiff * 0.15,
                aspectLabel = formatAspectRatio(preset.width, preset.height)
            )
        }

        val recModels = scored.sortedWith(
            compareBy<RankedDevicePreset> { it.ratioDiff }
                .thenByDescending { it.preset.genOrder }
        )
            .take(2)
            .filter { it.ratioDiff <= 0.65 }
            .map { it.preset.model }
            .toSet()

        return scored
            .map { it.copy(recommended = recModels.contains(it.preset.model)) }
            .sortedWith { a, b ->
                when {
                    a.recommended != b.recommended -> if (a.recommended) -1 else 1
                    a.recommended && b.recommended && abs(a.ratioDiff - b.ratioDiff) > 0.01 ->
                        a.ratioDiff.compareTo(b.ratioDiff)
                    a.preset.category != b.preset.category ->
                        if (a.preset.category == DeviceCategory.IPHONE) -1 else 1
                    else -> b.preset.genOrder.compareTo(a.preset.genOrder)
                }
            }
    }
}
