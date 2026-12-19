package org.harmonios.android

import android.app.ActivityManager
import android.content.pm.ActivityInfo
import android.graphics.BitmapFactory
import android.graphics.PixelFormat
import android.net.Uri
import android.os.Bundle
import android.util.Log
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowInsets
import android.view.WindowInsetsController
import java.io.File
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import org.json.JSONArray
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject
import java.util.concurrent.Executors

open class GuestRunnerActivity : ComponentActivity() {
    @Volatile
    private var guestHandle: Long = 0L
    @Volatile
    private var guestLaunching: Boolean = false
    @Volatile
    private var pendingDocPickerReqId: Long = 0L
    @Volatile
    private var pendingDocPickerDataRoot: String = ""
    @Volatile
    private var lastLandscape: Boolean = false
    @Volatile
    private var currentSurfaceW: Int = 0
    @Volatile
    private var currentSurfaceH: Int = 0
    private var statusText by mutableStateOf("Launching iOS guest...")
    private var showOverlay by mutableStateOf(true)
    private var glesActive by mutableStateOf(false)
    private val worker = Executors.newSingleThreadExecutor()
    private val kitsWorker = Executors.newSingleThreadExecutor()
    private lateinit var kitBridges: GuestKitBridges

    private val docPickerLauncher = registerForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments()
    ) { uris: List<Uri> ->
        val handle = guestHandle
        val reqId = pendingDocPickerReqId
        val dataRoot = pendingDocPickerDataRoot
        pendingDocPickerReqId = 0L
        if (handle == 0L || reqId == 0L) return@registerForActivityResult
        if (uris.isEmpty()) {
            NativeBridge.postDocumentPickerResult(handle, reqId, true, "[]")
            return@registerForActivityResult
        }
        worker.execute {
            val outPaths = JSONArray()
            val tmpDir = File(dataRoot.ifEmpty { cacheDir.absolutePath }, "tmp/picked").apply { mkdirs() }
            uris.forEachIndexed { idx, uri ->
                runCatching {
                    val dest = File(tmpDir, "picked_${System.currentTimeMillis()}_$idx")
                    contentResolver.openInputStream(uri)?.use { input ->
                        dest.outputStream().use { output -> input.copyTo(output) }
                    }
                    if (dest.exists()) outPaths.put(dest.absolutePath)
                }
            }
            NativeBridge.postDocumentPickerResult(handle, reqId, outPaths.length() == 0, outPaths.toString())
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        kitBridges = GuestKitBridges(applicationContext)
        val useTurnip = intent.getBooleanExtra(EXTRA_USE_TURNIP, true)
        if (useTurnip) {
            NativeBridge.configureVulkanDriver(applicationInfo.nativeLibraryDir)
        }
        val liquidGlass = intent.getBooleanExtra(EXTRA_LIQUID_GLASS, false)
        NativeBridge.setLiquidGlassEnabled(liquidGlass)

        val appName = intent.getStringExtra(EXTRA_APP_NAME) ?: "iOS App"
        val execPath = intent.getStringExtra(EXTRA_EXEC_PATH) ?: ""
        val sysrootPath = intent.getStringExtra(EXTRA_SYSROOT_PATH) ?: ""
        val dataRootPath = intent.getStringExtra(EXTRA_DATA_ROOT) ?: ""
        val targetElfPath = intent.getStringExtra(EXTRA_TARGET_ELF_PATH) ?: ""
        val iconPath = intent.getStringExtra(EXTRA_ICON_PATH) ?: ""
        val interfaceStyle = intent.getIntExtra(EXTRA_INTERFACE_STYLE, 1)
        if (sysrootPath.isNotEmpty()) {
            HostConfigWriter.syncAll(this, File(sysrootPath))
        }

        // Set Document task label & icon in Android Recents (compatible with API 28-37).
        val iconBmp = if (iconPath.isNotEmpty() && File(iconPath).exists()) {
            BitmapFactory.decodeFile(iconPath)
        } else {
            null
        }
        @Suppress("DEPRECATION")
        val taskDesc = if (iconBmp != null) {
            ActivityManager.TaskDescription(appName, iconBmp)
        } else {
            ActivityManager.TaskDescription.Builder().setLabel(appName).build()
        }
        setTaskDescription(taskDesc)

        statusText = "Launching $appName..."
        window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        enableEdgeToEdge()

        setContent {
            MaterialTheme(colorScheme = darkColorScheme()) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color.Black)
                ) {
                    AndroidView(
                        modifier = Modifier.fillMaxSize(),
                        factory = { ctx ->
                            val density = ctx.resources.displayMetrics.density.toDouble()
                            SurfaceView(ctx).apply {
                                holder.addCallback(object : SurfaceHolder.Callback {
                                    override fun surfaceCreated(holder: SurfaceHolder) {}
                                    override fun surfaceChanged(
                                        holder: SurfaceHolder,
                                        format: Int,
                                        width: Int,
                                        height: Int
                                    ) {
                                        currentSurfaceW = width
                                        currentSurfaceH = height
                                        val existing = guestHandle
                                        if (existing != 0L) {
                                            NativeBridge.attachGuestSurface(
                                                existing, holder.surface, width, height, density
                                            )
                                            NativeBridge.setRenderSurfaceVisible(true)
                                            NativeBridge.setGuestVisible(existing, true)
                                        } else if (!guestLaunching && execPath.isNotEmpty()) {
                                            guestLaunching = true
                                            worker.execute {
                                                startGuestSession(
                                                    appName, execPath, sysrootPath, dataRootPath,
                                                    targetElfPath, holder, width, height, density, interfaceStyle
                                                )
                                            }
                                        }
                                    }

                                    override fun surfaceDestroyed(holder: SurfaceHolder) {
                                        val existing = guestHandle
                                        if (existing != 0L) {
                                            NativeBridge.setGuestVisible(existing, false)
                                        }
                                        NativeBridge.setRenderSurfaceVisible(false)
                                        NativeBridge.detachRenderSurface()
                                    }
                                })
                                setOnTouchListener { _, event ->
                                    val handle = guestHandle
                                    if (handle != 0L) {
                                        // Native hm_dispatch_guest_touch uses HarmonyOS TouchType:
                                        // 0 = Down, 1 = Up, 2 = Move, 3 = Cancel.
                                        val phase = when (event.actionMasked) {
                                            MotionEvent.ACTION_DOWN -> 0
                                            MotionEvent.ACTION_UP -> 1
                                            MotionEvent.ACTION_MOVE -> 2
                                            MotionEvent.ACTION_CANCEL -> 3
                                            else -> -1
                                        }
                                        if (phase >= 0) {
                                            val sw = currentSurfaceW.coerceAtLeast(1).toDouble()
                                            val sh = currentSurfaceH.coerceAtLeast(1).toDouble()
                                            val tx = if (sw > sh) (sh - event.y.toDouble()) / density else event.x.toDouble() / density
                                            val ty = if (sw > sh) event.x.toDouble() / density else event.y.toDouble() / density
                                            NativeBridge.dispatchTouch(
                                                handle,
                                                phase,
                                                tx,
                                                ty
                                            )
                                        }
                                    }
                                    true
                                }
                            }
                        }
                    )

                    if (glesActive) {
                        AndroidView(
                            modifier = Modifier.fillMaxSize(),
                            factory = { ctx ->
                                SurfaceView(ctx).apply {
                                    setZOrderMediaOverlay(true)
                                    holder.setFormat(PixelFormat.TRANSLUCENT)
                                    holder.addCallback(object : SurfaceHolder.Callback {
                                        override fun surfaceCreated(holder: SurfaceHolder) {}
                                        override fun surfaceChanged(
                                            holder: SurfaceHolder,
                                            format: Int,
                                            width: Int,
                                            height: Int
                                        ) {
                                            val h = guestHandle
                                            if (h != 0L && width > 0 && height > 0) {
                                                NativeBridge.attachGlesSurface(h, holder.surface, width, height)
                                            }
                                        }
                                        override fun surfaceDestroyed(holder: SurfaceHolder) {
                                            val h = guestHandle
                                            if (h != 0L) NativeBridge.detachGlesSurface(h)
                                        }
                                    })
                                }
                            }
                        )
                    }

                    if (showOverlay) {
                        Text(
                            text = statusText,
                            color = Color.White,
                            fontSize = 12.sp,
                            lineHeight = 16.sp,
                            modifier = Modifier
                                .align(Alignment.TopStart)
                                .fillMaxWidth()
                                .background(Color(0x99000000))
                                .statusBarsPadding()
                                .padding(horizontal = 12.dp, vertical = 8.dp)
                        )
                    }
                }
            }
        }
    }

    private fun startGuestSession(
        appName: String,
        execPath: String,
        sysrootPath: String,
        dataRootPath: String,
        targetElfPath: String,
        holder: SurfaceHolder,
        width: Int,
        height: Int,
        density: Double,
        interfaceStyle: Int
    ) {
        try {
            Log.i(TAG, "Starting guest $appName exec=$execPath targetElf=$targetElfPath")
            val handle = NativeBridge.startGuest(
                execPath,
                sysrootPath,
                dataRootPath,
                targetElfPath,
                holder.surface,
                width,
                height,
                density,
                interfaceStyle
            )
            guestHandle = handle
            if (handle == 0L) {
                statusText = "Failed to start $appName (see logcat)"
                guestLaunching = false
                return
            }

            val topInsetPx = window.decorView.rootWindowInsets?.getInsets(
                android.view.WindowInsets.Type.statusBars()
            )?.top ?: 0
            val bottomInsetPx = window.decorView.rootWindowInsets?.getInsets(
                android.view.WindowInsets.Type.navigationBars()
            )?.bottom ?: 0
            NativeBridge.setSafeArea(
                handle,
                topInsetPx / density,
                0.0,
                bottomInsetPx / density,
                0.0
            )

            startKitBridgesLoop(handle)

            for (i in 0 until 60) {
                Thread.sleep(300)
                if (guestHandle == 0L) break
                val stateJson = NativeBridge.getGuestState(handle, false)
                val obj = runCatching { JSONObject(stateJson) }.getOrNull()
                val paints = obj?.optInt("scenePaints", 0) ?: 0
                val validFrames = obj?.optInt("validFrameCount", 0) ?: 0
                if (paints > 0 || validFrames > 0) {
                    showOverlay = false
                    break
                } else if (obj?.optBoolean("crashed", false) == true) {
                    statusText = "$appName crashed: ${obj.optString("crashSummary", "unknown")}"
                    break
                } else {
                    statusText = "Starting $appName (${i * 300}ms)..."
                }
            }
        } catch (t: Throwable) {
            Log.e(TAG, "startGuestSession failed", t)
            statusText = "Error: ${t.message}"
            guestLaunching = false
        }
    }

    private fun startKitBridgesLoop(handle: Long) {
        kitsWorker.execute {
            var tick = 0
            var lastHidden: Boolean? = null
            var lastLightStatusIcons: Boolean? = null
            while (guestHandle == handle && !Thread.currentThread().isInterrupted) {
                try {
                    kitBridges.pollAndDispatch(handle) { reqId, _, dataRoot ->
                        pendingDocPickerReqId = reqId
                        pendingDocPickerDataRoot = dataRoot
                        runOnUiThread {
                            runCatching { docPickerLauncher.launch(arrayOf("*/*")) }
                                .onFailure {
                                    NativeBridge.postDocumentPickerResult(handle, reqId, true, "[]")
                                }
                        }
                    }
                    if (tick % 4 == 0) {
                        val landscape = NativeBridge.isSwapchainLandscape()
                        if (landscape != lastLandscape) {
                            lastLandscape = landscape
                            runOnUiThread {
                                requestedOrientation = if (landscape) {
                                    ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                                } else {
                                    ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                                }
                            }
                        }
                    }
                    if (tick % 8 == 0) {
                        val stateJson = NativeBridge.getGuestState(handle, false)
                        val obj = runCatching { JSONObject(stateJson) }.getOrNull()
                        if (obj != null) {
                            if (showOverlay && (obj.optInt("scenePaints", 0) > 0 || obj.optInt("validFrameCount", 0) > 0)) {
                                showOverlay = false
                            }
                            val activeGles = obj.optBoolean("glesActive", false)
                            if (activeGles != glesActive) {
                                glesActive = activeGles
                            }
                            val hidden = obj.optBoolean("statusBarHidden", false)
                            val sbStyle = obj.optInt("statusBarStyle", 0)
                            // iOS UIStatusBarStyleDarkContent = 3 -> light status bar (dark icons)
                            val darkIcons = sbStyle == 3
                            if (hidden != lastHidden || darkIcons != lastLightStatusIcons) {
                                lastHidden = hidden
                                lastLightStatusIcons = darkIcons
                                runOnUiThread { applyStatusBarState(hidden, darkIcons) }
                            }
                        }
                    }
                    tick += 1
                    Thread.sleep(35)
                } catch (_: InterruptedException) {
                    break
                } catch (t: Throwable) {
                    Log.w(TAG, "kitBridgesLoop error: ${t.message}")
                }
            }
        }
    }

    private fun applyStatusBarState(hidden: Boolean, darkIcons: Boolean) {
        val controller = window.insetsController ?: return
        if (hidden) {
            controller.hide(WindowInsets.Type.statusBars())
            controller.systemBarsBehavior =
                WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        } else {
            controller.show(WindowInsets.Type.statusBars())
        }
        controller.setSystemBarsAppearance(
            if (darkIcons) WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS else 0,
            WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
        )
    }

    override fun onDestroy() {
        super.onDestroy()
        val h = guestHandle
        guestHandle = 0L
        if (h != 0L) {
            NativeBridge.stopGuest(h)
        }
        kitsWorker.shutdownNow()
        kitBridges.shutdown()
        worker.shutdownNow()
    }

    companion object {
        private const val TAG = "HarmoniosGuestRunner"
        const val EXTRA_APP_NAME = "app_name"
        const val EXTRA_EXEC_PATH = "exec_path"
        const val EXTRA_SYSROOT_PATH = "sysroot_path"
        const val EXTRA_DATA_ROOT = "data_root"
        const val EXTRA_TARGET_ELF_PATH = "target_elf_path"
        const val EXTRA_ICON_PATH = "icon_path"
        const val EXTRA_INTERFACE_STYLE = "interface_style"
        const val EXTRA_USE_TURNIP = "use_turnip"
        const val EXTRA_LIQUID_GLASS = "liquid_glass"
    }
}

class GuestSlot0Activity : GuestRunnerActivity()
class GuestSlot1Activity : GuestRunnerActivity()
class GuestSlot2Activity : GuestRunnerActivity()
class GuestSlot3Activity : GuestRunnerActivity()
