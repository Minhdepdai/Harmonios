package org.harmonios.android

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ActivityInfo
import android.os.BatteryManager
import android.os.Bundle
import android.util.Log
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowInsets
import android.view.WindowInsetsController
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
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
import java.io.File
import java.util.concurrent.Executors

/**
 * Full iOS SpringBoard simulator host activity on Android.
 * Mirrors HarmonyOS `HarmoniosSimulatorAbility` + `SimulatorRunner.ets`:
 * - Syncs `features.json` (wallpaper/widgets/deviceModel) and `host_locale.json`
 * - Boots `hm_ios_simulator_start` via `NativeBridge.startIosSimulator`
 * - Forwards normalized multi-touch coordinates (with landscape rotation)
 * - Auto-rotates host orientation when the Metal/Vulkan swapchain reports landscape
 */
class SimulatorActivity : ComponentActivity() {
    @Volatile
    private var simulatorStarted = false
    @Volatile
    private var simulatorStarting = false
    @Volatile
    private var currentSurfaceW = 0
    @Volatile
    private var currentSurfaceH = 0
    @Volatile
    private var lastLandscape = false

    private var statusText by mutableStateOf("Booting iOS simulator...")
    private var showOverlay by mutableStateOf(true)
    private val worker = Executors.newSingleThreadExecutor()
    private val monitorWorker = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val useTurnip = intent.getBooleanExtra(EXTRA_USE_TURNIP, true)
        if (useTurnip) {
            NativeBridge.configureVulkanDriver(applicationInfo.nativeLibraryDir)
        }
        val liquidGlass = intent.getBooleanExtra(EXTRA_LIQUID_GLASS, false)
        NativeBridge.setLiquidGlassEnabled(liquidGlass)

        val iosRoot = File(
            intent.getStringExtra(EXTRA_IOS_ROOT)?.takeIf { it.isNotEmpty() }
                ?: File(filesDir, "guest/sysroot").absolutePath
        )
        val hostFilesDir = filesDir.absolutePath
        val flags = HostConfigWriter.syncAll(this, iosRoot)
        val preset = DevicePresets.find(flags.deviceModel)
        val refreshHz = (display?.refreshRate ?: 60f).toInt().coerceIn(60, 120)

        enableEdgeToEdge()
        window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hideSystemBars()
        syncBattery()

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
                                        NativeBridge.attachRenderSurface(holder.surface, width, height)
                                        NativeBridge.setRenderSurfaceVisible(true)
                                        if (!simulatorStarted && !simulatorStarting) {
                                            simulatorStarting = true
                                            worker.execute {
                                                bootSimulator(iosRoot, hostFilesDir, preset, refreshHz)
                                            }
                                        }
                                    }

                                    override fun surfaceDestroyed(holder: SurfaceHolder) {
                                        NativeBridge.setRenderSurfaceVisible(false)
                                        NativeBridge.detachRenderSurface()
                                    }
                                })

                                setOnTouchListener { _, event ->
                                    if (!simulatorStarted) return@setOnTouchListener true
                                    val w = currentSurfaceW.coerceAtLeast(1).toFloat()
                                    val h = currentSurfaceH.coerceAtLeast(1).toFloat()
                                    val landscape = w > h
                                    val phase = when (event.actionMasked) {
                                        MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> 0
                                        MotionEvent.ACTION_MOVE -> 1
                                        MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> 2
                                        MotionEvent.ACTION_CANCEL -> 3
                                        else -> -1
                                    }
                                    if (phase >= 0) {
                                        val actionIdx = event.actionIndex
                                        val timeNs = event.eventTime * 1_000_000L
                                        val indices = if (event.actionMasked == MotionEvent.ACTION_MOVE) {
                                            0 until event.pointerCount
                                        } else {
                                            actionIdx..actionIdx
                                        }
                                        for (i in indices) {
                                            val finger = event.getPointerId(i)
                                            val nx = (event.getX(i) / w).coerceIn(0f, 1f)
                                            val ny = (event.getY(i) / h).coerceIn(0f, 1f)
                                            // Rotate touch back to backboardd portrait coords when landscape.
                                            val rx = if (landscape) 1f - ny else nx
                                            val ry = if (landscape) nx else ny
                                            NativeBridge.dispatchIosSimulatorTouch(finger, phase, rx, ry, timeNs)
                                        }
                                    }
                                    true
                                }
                            }
                        }
                    )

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

    private fun bootSimulator(
        iosRoot: File,
        hostFilesDir: String,
        preset: DevicePreset,
        refreshHz: Int
    ) {
        val springBoard = File(iosRoot, "System/Library/CoreServices/SpringBoard.app/SpringBoard")
        val launchdPlist = File(iosRoot, "System/Library/LaunchDaemons/com.apple.SpringBoard.plist")
        val iosCache = File(iosRoot, "libhm_ioscache.so")
        Log.i(
            TAG,
            "bootSimulator iosRoot=${iosRoot.absolutePath} cache=${iosCache.exists()} springBoard=${springBoard.exists()} sbPlist=${launchdPlist.exists()}"
        )
        if (!iosCache.exists() && !File(applicationInfo.nativeLibraryDir, "libhm_ioscache.so").exists()) {
            statusText = "Missing libhm_ioscache.so — import an .ipsw in Setup Wizard first"
            simulatorStarting = false
            return
        }
        if (!springBoard.exists()) {
            statusText = "Full iOS RootFS (SpringBoard.app) not extracted yet in ${iosRoot.absolutePath}"
            simulatorStarting = false
            return
        }
        try {
            val resJson = NativeBridge.startIosSimulator(
                iosRoot.absolutePath,
                hostFilesDir,
                preset.width,
                preset.height,
                preset.ppi,
                refreshHz
            )
            val obj = runCatching { JSONObject(resJson) }.getOrNull()
            val ok = obj?.optBoolean("success", false) == true
            if (!ok) {
                val err = obj?.optString("error", "unknown").orEmpty()
                statusText = "Simulator start failed: $err"
                simulatorStarting = false
                Log.e(TAG, "startIosSimulator failed: $resJson")
                return
            }
            simulatorStarted = true
            simulatorStarting = false
            startMonitorLoop()
        } catch (t: Throwable) {
            Log.e(TAG, "bootSimulator error", t)
            statusText = "Error: ${t.message}"
            simulatorStarting = false
        }
    }

    private fun startMonitorLoop() {
        monitorWorker.execute {
            var tick = 0
            while (simulatorStarted && !Thread.currentThread().isInterrupted) {
                try {
                    val landscape = NativeBridge.isSwapchainLandscape() || NativeBridge.isIosSimulatorLandscape()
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

                    if (tick % 4 == 0 && showOverlay) {
                        val stJson = NativeBridge.getIosSimulatorStatus()
                        val st = runCatching { JSONObject(stJson) }.getOrNull()
                        val running = st?.optBoolean("running", false) == true
                        val procs = st?.optInt("liveProcesses", 0) ?: 0
                        if (running && procs >= 2 && tick >= 8) {
                            showOverlay = false
                        } else {
                            statusText = "Booting iOS simulator (procs=$procs)..."
                        }
                    }
                    if (tick % 120 == 0) {
                        syncBattery()
                    }
                    tick += 1
                    Thread.sleep(250)
                } catch (_: InterruptedException) {
                    break
                } catch (t: Throwable) {
                    Log.w(TAG, "monitorLoop error: ${t.message}")
                }
            }
        }
    }

    private fun syncBattery() {
        runCatching {
            val status = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            if (status != null) {
                val level = status.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
                val scale = status.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
                val plugged = status.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0)
                if (level >= 0 && scale > 0) {
                    val pct = (level * 100) / scale
                    NativeBridge.setIosSimulatorBattery(pct, plugged != 0, plugged != 0)
                }
            }
        }
    }

    private fun hideSystemBars() {
        window.insetsController?.let { controller ->
            controller.hide(WindowInsets.Type.systemBars())
            controller.systemBarsBehavior =
                WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        if (simulatorStarted) {
            simulatorStarted = false
            NativeBridge.stopIosSimulator()
        }
        monitorWorker.shutdownNow()
        worker.shutdownNow()
    }

    companion object {
        private const val TAG = "HarmoniosSimActivity"
        const val EXTRA_IOS_ROOT = "ios_root"
        const val EXTRA_USE_TURNIP = "use_turnip"
        const val EXTRA_LIQUID_GLASS = "liquid_glass"

        fun createIntent(
            context: Context,
            iosRoot: String? = null,
            useTurnip: Boolean = true,
            liquidGlass: Boolean = false
        ): Intent = Intent(context, SimulatorActivity::class.java).apply {
            if (!iosRoot.isNullOrEmpty()) putExtra(EXTRA_IOS_ROOT, iosRoot)
            putExtra(EXTRA_USE_TURNIP, useTurnip)
            putExtra(EXTRA_LIQUID_GLASS, liquidGlass)
        }
    }
}
