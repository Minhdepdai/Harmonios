package org.harmonios.android

import android.app.ActivityManager
import android.graphics.BitmapFactory
import android.os.Bundle
import android.util.Log
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import java.io.File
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
import java.util.concurrent.Executors

open class GuestRunnerActivity : ComponentActivity() {
    @Volatile
    private var guestHandle: Long = 0L
    @Volatile
    private var guestLaunching: Boolean = false
    private var statusText by mutableStateOf("Launching iOS guest...")
    private var showOverlay by mutableStateOf(true)
    private val worker = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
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
                                        val existing = guestHandle
                                        if (existing != 0L) {
                                            NativeBridge.attachGuestSurface(
                                                existing, holder.surface, width, height, density
                                            )
                                            NativeBridge.setRenderSurfaceVisible(true)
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
                                            NativeBridge.dispatchTouch(
                                                handle,
                                                phase,
                                                event.x.toDouble() / density,
                                                event.y.toDouble() / density
                                            )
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

    override fun onDestroy() {
        super.onDestroy()
        val h = guestHandle
        guestHandle = 0L
        if (h != 0L) {
            NativeBridge.stopGuest(h)
        }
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
