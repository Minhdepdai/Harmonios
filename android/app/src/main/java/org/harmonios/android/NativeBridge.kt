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
    external fun setGuestVisible(handle: Long, visible: Boolean): Boolean
    external fun getTextFocus(handle: Long): Boolean
    external fun dispatchText(handle: Long, operation: Int, text: String, count: Int): Boolean
    external fun pollWebViews(handle: Long): String
    external fun postWebViewEvent(
        handle: Long,
        type: String,
        webViewId: Int,
        evalId: Int,
        arg1: String,
        arg2: String,
        arg3: String,
        flags: Int
    ): Boolean
    external fun pollDocumentPicker(handle: Long): String
    external fun postDocumentPickerResult(
        handle: Long,
        requestId: Long,
        cancelled: Boolean,
        pathsJson: String
    ): Boolean
    external fun pollShare(handle: Long): String
    external fun postShareResult(handle: Long, requestId: Long, completed: Boolean): Boolean
    external fun postOpenUrl(handle: Long, url: String): Boolean
    external fun pollHttpRequests(handle: Long): String
    external fun postHttpResponse(
        handle: Long,
        requestId: Long,
        statusCode: Int,
        headersJson: String,
        bodyBytes: ByteArray,
        errorCode: Int,
        errorMsg: String
    ): Boolean
    external fun pollHapticsDurationMs(): Int
    external fun isSwapchainLandscape(): Boolean
    external fun startIosSimulator(
        iosRoot: String,
        hostFilesDir: String,
        width: Int,
        height: Int,
        ppi: Int,
        refreshHz: Int
    ): String
    external fun stopIosSimulator(): Boolean
    external fun dispatchIosSimulatorTouch(
        finger: Int,
        phase: Int,
        normX: Float,
        normY: Float,
        timeNs: Long
    )
    external fun dispatchIosSimulatorButton(
        usagePage: Int,
        usage: Int,
        down: Boolean,
        timeNs: Long
    )
    external fun setIosSimulatorBattery(percent: Int, charging: Boolean, external: Boolean)
    external fun setIosSimulatorMicPermission(granted: Boolean)
    external fun setIosSimulatorBluetoothState(cbState: Int, poweredOn: Boolean)
    external fun getIosSimulatorBrightness(): Float
    external fun setIosSimulatorLocation(
        lat: Double,
        lon: Double,
        alt: Double,
        acc: Double,
        speed: Double,
        course: Double,
        timestampMs: Long,
        city: String,
        state: String,
        country: String,
        countryCode: String
    )
    external fun openIosSimulatorApp(bundleId: String): Boolean
    external fun getIosSimulatorStatus(): String
    external fun isIosSimulatorLandscape(): Boolean
    external fun runConverterImportIpsw(
        cliPath: String,
        ipswFd: Int,
        sysrootDir: String,
        logPath: String
    ): Int
}
