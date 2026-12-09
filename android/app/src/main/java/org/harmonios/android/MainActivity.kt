package org.harmonios.android

import android.content.res.AssetManager
import android.os.Bundle
import android.util.Log
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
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
import androidx.compose.runtime.Composable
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

class MainActivity : ComponentActivity() {
    @Volatile
    private var guestHandle: Long = 0L
    @Volatile
    private var guestLaunching: Boolean = false
    private var statusText by mutableStateOf("Harmonios Android\nStaging guest bundle...")
    private var showOverlay by mutableStateOf(true)
    private val worker = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        NativeBridge.configureVulkanDriver(applicationInfo.nativeLibraryDir)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(colorScheme = darkColorScheme()) {
                HostScreen(
                    statusText = statusText,
                    showOverlay = showOverlay,
                    onSurfaceChanged = { holder, width, height ->
                        val density = resources.displayMetrics.density.toDouble()
                        Log.i(TAG, "surfaceChanged ${width}x${height} density=$density")
                        val existing = guestHandle
                        if (existing != 0L) {
                            NativeBridge.attachGuestSurface(
                                existing, holder.surface, width, height, density
                            )
                        } else if (!guestLaunching) {
                            guestLaunching = true
                            worker.execute {
                                launchBundledGuest(holder, width, height, density)
                            }
                        }
                    },
                    onSurfaceDestroyed = {
                        Log.i(TAG, "surfaceDestroyed")
                        NativeBridge.detachRenderSurface()
                    },
                    onTouchEvent = { event, density ->
                        val handle = guestHandle
                        if (handle != 0L) {
                            val phase = when (event.actionMasked) {
                                MotionEvent.ACTION_DOWN -> 0
                                MotionEvent.ACTION_MOVE -> 1
                                MotionEvent.ACTION_UP -> 2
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
                    }
                )
            }
        }
    }

    private fun launchBundledGuest(
        holder: SurfaceHolder,
        width: Int,
        height: Int,
        density: Double
    ) {
        try {
            val guestRoot = File(filesDir, "guest")
            val targetDir = File(guestRoot, "target")
            val sysrootDir = File(guestRoot, "sysroot")
            val dataRootDir = File(guestRoot, "data")
            dataRootDir.mkdirs()

            val marker = File(guestRoot, ".staged_v2")
            if (!marker.exists()) {
                statusText = "Harmonios Android\nExtracting iOS bundle & sysroot..."
                copyAssetTree(assets, "target/manifest.json", File(targetDir, "manifest.json"))
                val manifestPreview = JSONObject(File(targetDir, "manifest.json").readText())
                val bundleDirName = manifestPreview.getString("bundleDirectory")
                copyAssetTree(assets, "target/bundle", File(targetDir, bundleDirName))
                copyAssetTree(assets, "sysroot", sysrootDir)
                marker.writeText("ok")
            }

            val manifestFile = File(targetDir, "manifest.json")
            val manifest = JSONObject(manifestFile.readText())
            val bundleDir = manifest.getString("bundleDirectory")
            val execName = manifest.getString("executable")
            val execFile = File(File(targetDir, bundleDir), execName)
            execFile.setExecutable(true)

            statusText = "Harmonios Android\nLaunching ${manifest.optString("name", execName)}..."
            Log.i(TAG, "Starting guest exec=${execFile.absolutePath} sysroot=${sysrootDir.absolutePath}")
            val handle = NativeBridge.startGuest(
                execFile.absolutePath,
                sysrootDir.absolutePath,
                dataRootDir.absolutePath,
                holder.surface,
                width,
                height,
                density,
                1 // light mode
            )
            guestHandle = handle
            if (handle == 0L) {
                statusText = "Harmonios Android\nstartGuest failed (see logcat)"
                guestLaunching = false
                return
            }

            // Apply top/bottom safe area in iOS points.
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

            // Poll until first frame presents, then hide the debug banner.
            for (i in 0 until 60) {
                Thread.sleep(500)
                if (guestHandle == 0L) break
                val stateJson = NativeBridge.getGuestState(handle, false)
                Log.i(TAG, "guestState[$i]: $stateJson")
                val obj = runCatching { JSONObject(stateJson) }.getOrNull()
                val paints = obj?.optInt("scenePaints", 0) ?: 0
                val validFrames = obj?.optInt("validFrameCount", 0) ?: 0
                if (paints > 0 || validFrames > 0) {
                    showOverlay = false
                    break
                } else {
                    statusText = "Harmonios Android\nRunning (${i * 500}ms)..."
                }
            }
        } catch (t: Throwable) {
            Log.e(TAG, "launchBundledGuest failed", t)
            statusText = "Harmonios Android\nError: ${t.message}"
            guestLaunching = false
        }
    }

    private fun copyAssetTree(am: AssetManager, assetPath: String, outDir: File) {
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
        private const val TAG = "HarmoniosAndroid"
    }
}

@Composable
private fun HostScreen(
    statusText: String,
    showOverlay: Boolean,
    onSurfaceChanged: (SurfaceHolder, Int, Int) -> Unit,
    onSurfaceDestroyed: () -> Unit,
    onTouchEvent: (MotionEvent, Double) -> Unit
) {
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
                            onSurfaceChanged(holder, width, height)
                        }

                        override fun surfaceDestroyed(holder: SurfaceHolder) {
                            onSurfaceDestroyed()
                        }
                    })
                    setOnTouchListener { _, event ->
                        onTouchEvent(event, density)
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
