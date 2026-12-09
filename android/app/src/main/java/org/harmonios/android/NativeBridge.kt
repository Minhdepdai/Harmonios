package org.harmonios.android

import android.view.Surface

object NativeBridge {
    init {
        System.loadLibrary("harmonios")
    }

    external fun configureVulkanDriver(nativeLibDir: String)
    external fun attachRenderSurface(surface: Surface, width: Int, height: Int): String
    external fun detachRenderSurface()
    external fun setRenderSurfaceVisible(visible: Boolean): String
    external fun presentTestPattern(patternId: Int): String
    external fun vulkanPreflight(): String
    external fun metalRenderProbe(): String
    external fun attachGlesSurface(handle: Long, surface: Surface, width: Int, height: Int): Boolean
    external fun detachGlesSurface(handle: Long)
    external fun startGuest(
        executable: String,
        sysroot: String,
        dataRoot: String,
        targetElfPath: String,
        surface: Surface?,
        width: Int,
        height: Int,
        pixelRatio: Double,
        interfaceStyle: Int
    ): Long
    external fun attachGuestSurface(
        handle: Long,
        surface: Surface,
        width: Int,
        height: Int,
        pixelRatio: Double
    ): String
    external fun stopGuest(handle: Long): Boolean
    external fun getGuestState(handle: Long, sampleRoot: Boolean): String
    external fun dispatchTouch(handle: Long, type: Int, x: Double, y: Double): Boolean
    external fun setSafeArea(handle: Long, top: Double, left: Double, bottom: Double, right: Double)
    external fun setInterfaceStyle(handle: Long, style: Int): Boolean
    external fun setLiquidGlassEnabled(enabled: Boolean)
    external fun runConverterImportIpsw(
        cliPath: String,
        ipswFd: Int,
        sysrootDir: String,
        logPath: String
    ): Int
}
