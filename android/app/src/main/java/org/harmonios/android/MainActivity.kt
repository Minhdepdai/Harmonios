package org.harmonios.android

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.outlined.Apps
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.AutoFixHigh
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.PhoneIphone
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.AssistChip
import androidx.compose.material3.AssistChipDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

class MainActivity : ComponentActivity() {
    companion object {
        private val guestSlotMap = mutableMapOf<String, Int>()
    }

    private var pendingAutoLaunchId by mutableStateOf<String?>(null)
    private var pendingAutoLaunchName by mutableStateOf<String?>(null)
    private var pendingLaunchSimulator by mutableStateOf(false)
    private var pendingInitialTab by mutableIntStateOf(0)
    private var pendingImportExternalIpa by mutableStateOf<String?>(null)
    private var pendingImportExternalIpsw by mutableStateOf<String?>(null)

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intent.getStringExtra("launch_app_id")?.let { pendingAutoLaunchId = it }
        intent.getStringExtra("launch_app_name")?.let { pendingAutoLaunchName = it }
        if (intent.getBooleanExtra("launch_simulator", false)) pendingLaunchSimulator = true
        if (intent.hasExtra("open_tab")) pendingInitialTab = intent.getIntExtra("open_tab", 0)
        intent.getStringExtra("import_external_ipa")?.let { pendingImportExternalIpa = it }
        intent.getStringExtra("import_external_ipsw")?.let { pendingImportExternalIpsw = it }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val forceWizard = intent?.getBooleanExtra("open_wizard", false) == true
        pendingAutoLaunchId = intent?.getStringExtra("launch_app_id")
        pendingAutoLaunchName = intent?.getStringExtra("launch_app_name")
        pendingLaunchSimulator = intent?.getBooleanExtra("launch_simulator", false) == true
        pendingInitialTab = intent?.getIntExtra("open_tab", 0) ?: 0
        pendingImportExternalIpa = intent?.getStringExtra("import_external_ipa")
        pendingImportExternalIpsw = intent?.getStringExtra("import_external_ipsw")
        enableEdgeToEdge()
        val prefs = getSharedPreferences("harmonios_prefs", Context.MODE_PRIVATE)
        HostConfigWriter.writeHostLocaleJson(File(filesDir, "guest/sysroot"))
        setContent {
            // 0 = Follow System, 1 = Light, 2 = Dark
            var themeMode by remember { mutableIntStateOf(prefs.getInt("theme_mode", 0)) }
            val isDark = when (themeMode) {
                1 -> false
                2 -> true
                else -> isSystemInDarkTheme()
            }
            val colorScheme = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                if (isDark) dynamicDarkColorScheme(this) else dynamicLightColorScheme(this)
            } else {
                if (isDark) darkColorScheme() else lightColorScheme()
            }

            MaterialTheme(colorScheme = colorScheme) {
                HarmoniosLauncherApp(
                    initialShowWizard = forceWizard,
                    autoLaunchAppId = pendingAutoLaunchId,
                    onConsumeAutoLaunch = { pendingAutoLaunchId = null },
                    autoLaunchAppName = pendingAutoLaunchName,
                    onConsumeAutoLaunchName = { pendingAutoLaunchName = null },
                    autoLaunchSimulator = pendingLaunchSimulator,
                    onConsumeAutoLaunchSimulator = { pendingLaunchSimulator = false },
                    requestedTab = pendingInitialTab,
                    importExternalIpaName = pendingImportExternalIpa,
                    onConsumeImportExternalIpa = { pendingImportExternalIpa = null },
                    importExternalIpswName = pendingImportExternalIpsw,
                    onConsumeImportExternalIpsw = { pendingImportExternalIpsw = null },
                    themeMode = themeMode,
                    isDarkResolved = isDark,
                    onThemeModeChange = {
                        themeMode = it
                        prefs.edit().putInt("theme_mode", it).apply()
                    },
                    onLaunchGuest = { app, useTurnip, liquidGlass, dark ->
                        val slotClasses = arrayOf(
                            GuestSlot0Activity::class.java,
                            GuestSlot1Activity::class.java,
                            GuestSlot2Activity::class.java,
                            GuestSlot3Activity::class.java
                        )
                        val slotIdx = guestSlotMap.getOrPut(app.id) {
                            (guestSlotMap.size) % slotClasses.size
                        }
                        val iconFile = File(File(app.executablePath).parentFile?.parentFile, "icon.png")
                        val intent = Intent(this, slotClasses[slotIdx]).apply {
                            action = Intent.ACTION_VIEW
                            data = Uri.parse("harmonios://guest/${app.id}")
                            addFlags(Intent.FLAG_ACTIVITY_NEW_DOCUMENT)
                            putExtra(GuestRunnerActivity.EXTRA_APP_NAME, app.name)
                            putExtra(GuestRunnerActivity.EXTRA_EXEC_PATH, app.executablePath)
                            putExtra(GuestRunnerActivity.EXTRA_SYSROOT_PATH, app.sysrootPath)
                            putExtra(GuestRunnerActivity.EXTRA_DATA_ROOT, app.dataRootPath)
                            putExtra(GuestRunnerActivity.EXTRA_TARGET_ELF_PATH, app.targetElfPath)
                            if (iconFile.exists()) {
                                putExtra(GuestRunnerActivity.EXTRA_ICON_PATH, iconFile.absolutePath)
                            }
                            putExtra(GuestRunnerActivity.EXTRA_USE_TURNIP, useTurnip)
                            putExtra(GuestRunnerActivity.EXTRA_LIQUID_GLASS, liquidGlass)
                            putExtra(GuestRunnerActivity.EXTRA_INTERFACE_STYLE, if (dark) 2 else 1)
                        }
                        startActivity(intent)
                    }
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HarmoniosLauncherApp(
    initialShowWizard: Boolean,
    autoLaunchAppId: String?,
    onConsumeAutoLaunch: () -> Unit,
    autoLaunchAppName: String?,
    onConsumeAutoLaunchName: () -> Unit,
    autoLaunchSimulator: Boolean,
    onConsumeAutoLaunchSimulator: () -> Unit,
    requestedTab: Int,
    importExternalIpaName: String?,
    onConsumeImportExternalIpa: () -> Unit,
    importExternalIpswName: String?,
    onConsumeImportExternalIpsw: () -> Unit,
    themeMode: Int,
    isDarkResolved: Boolean,
    onThemeModeChange: (Int) -> Unit,
    onLaunchGuest: (GuestAppEntry, Boolean, Boolean, Boolean) -> Unit
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbarHostState = remember { SnackbarHostState() }
    val prefs = remember { context.getSharedPreferences("harmonios_prefs", Context.MODE_PRIVATE) }

    var selectedTab by remember { mutableIntStateOf(requestedTab.coerceIn(0, 1)) }
    LaunchedEffect(requestedTab) {
        selectedTab = requestedTab.coerceIn(0, 1)
    }
    var apps by remember { mutableStateOf<List<GuestAppEntry>>(emptyList()) }
    var useTurnip by remember { mutableStateOf(prefs.getBoolean("use_turnip", true)) }
    var liquidGlass by remember { mutableStateOf(prefs.getBoolean("liquid_glass", false)) }
    var featureFlags by remember { mutableStateOf(HostConfigWriter.loadFeatureFlags(context)) }
    var wizardStatus by remember { mutableStateOf<String?>(null) }
    var ipswProgress by remember { mutableStateOf<IpswImportProgress?>(null) }
    var refreshTick by remember { mutableIntStateOf(0) }

    val readiness = remember(refreshTick) {
        val dataPack = File(context.filesDir, "guest/sysroot/cache-data.pack")
        val iosCacheSplit = File(context.applicationInfo.nativeLibraryDir, "libhm_ioscache.so").exists()
        val iosCacheLocal = File(context.filesDir, "guest/sysroot/libhm_ioscache.so").exists()
        val iosBootSplit = File(context.applicationInfo.nativeLibraryDir, "libhm_iosboot.so").exists()
        val iosBootLocal = File(context.filesDir, "guest/sysroot/libhm_iosboot.so").exists()
        RuntimeReadiness(
            turnipPresent = File(context.applicationInfo.nativeLibraryDir, "libvulkan_turnip.so").exists(),
            iosCachePresent = iosCacheSplit || iosCacheLocal,
            iosBootPresent = iosBootSplit || iosBootLocal,
            dataPackBytes = if (dataPack.exists()) dataPack.length() else 0L,
            metallibPresent = File(
                context.filesDir,
                "guest/sysroot/System/Library/Frameworks/QuartzCore.framework/default.metallib"
            ).exists(),
            fontsPresent = File(context.filesDir, "guest/sysroot/System/Library/Fonts").exists(),
            springBoardPresent = File(
                context.filesDir,
                "guest/sysroot/System/Library/CoreServices/SpringBoard.app/SpringBoard"
            ).exists()
        )
    }

    var showWizard by remember {
        mutableStateOf(
            initialShowWizard || (autoLaunchAppId == null && !prefs.getBoolean("wizard_completed", false))
        )
    }
    suspend fun reloadApps() {
        val list = withContext(Dispatchers.IO) {
            val bundled = listOfNotNull(AppCatalog.ensureBundledGuestStaged(context))
            val installed = IpaInstaller.listInstalledApps(context)
            bundled + installed
        }
        apps = list
    }

    LaunchedEffect(refreshTick) {
        reloadApps()
    }

    LaunchedEffect(importExternalIpswName) {
        val name = importExternalIpswName ?: return@LaunchedEffect
        scope.launch {
            onConsumeImportExternalIpsw()
            val extDir = context.getExternalFilesDir(null) ?: return@launch
            val file = File(extDir, name)
            if (!file.exists()) {
                android.util.Log.e("HarmoniosLauncher", "import_external_ipsw not found: ${file.absolutePath}")
                return@launch
            }
            showWizard = true
            ipswProgress = IpswImportProgress(1, "Preparing IPSW import...")
            val res = IpswImporter.importFromUri(context, Uri.fromFile(file)) { prog ->
                ipswProgress = prog
                android.util.Log.i("HarmoniosIpsw", "PROGRESS ${prog.percent}% ${prog.message}")
            }
            ipswProgress = null
            res.onSuccess { msg ->
                refreshTick += 1
                wizardStatus = msg
                android.util.Log.i("HarmoniosIpsw", "SUCCESS: $msg")
            }.onFailure { err ->
                val msg = err.message ?: "IPSW import failed"
                wizardStatus = msg
                android.util.Log.e("HarmoniosIpsw", "FAILED: $msg", err)
            }
        }
    }

    LaunchedEffect(importExternalIpaName) {
        val name = importExternalIpaName ?: return@LaunchedEffect
        scope.launch {
            onConsumeImportExternalIpa()
            val extDir = context.getExternalFilesDir(null) ?: return@launch
            val file = File(extDir, name)
            if (!file.exists()) {
                android.util.Log.e("HarmoniosLauncher", "import_external_ipa not found: ${file.absolutePath}")
                return@launch
            }
            val res = withContext(Dispatchers.IO) {
                runCatching { IpaInstaller.importFromUri(context, Uri.fromFile(file), name) }
            }
            res.onSuccess { entry ->
                android.util.Log.i("HarmoniosLauncher", "Imported ${entry.name} id=${entry.id} status=${entry.statusNote}")
                reloadApps()
                onLaunchGuest(entry, useTurnip, liquidGlass, isDarkResolved)
            }.onFailure { err ->
                android.util.Log.e("HarmoniosLauncher", "Failed to import $name: ${err.message}", err)
            }
        }
    }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            val extDir = context.getExternalFilesDir(null) ?: return@withContext
            val overlay = File(extDir, "sysroot_overlay")
            val dstRoot = File(context.filesDir, "guest/sysroot")
            var copied = 0
            if (overlay.isDirectory) {
                overlay.walkTopDown().filter { it.isFile }.forEach { src ->
                    val rel = src.relativeTo(overlay).path
                    val dst = File(dstRoot, rel)
                    if (!dst.exists() || dst.length() != src.length()) {
                        dst.parentFile?.mkdirs()
                        src.copyTo(dst, overwrite = true)
                        copied++
                    }
                }
            }
            val sfsOk = File(dstRoot, "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphs.bundle/Assets.car").exists()
            val emojiOk = File(dstRoot, "System/Library/PrivateFrameworks/CoreEmoji.framework/Info.plist").exists()
            val metalOk = File(dstRoot, "System/Library/Frameworks/QuartzCore.framework/default.metallib").exists()
            android.util.Log.i("HarmoniosLauncher", "sysroot_overlay sync: dir=${overlay.isDirectory} copied=$copied sfs=$sfsOk emoji=$emojiOk metal=$metalOk")
            refreshTick += 1
        }
    }

    LaunchedEffect(autoLaunchAppId, apps) {
        if (autoLaunchAppId != null && apps.isNotEmpty()) {
            apps.firstOrNull { it.id == autoLaunchAppId }?.let { target ->
                onConsumeAutoLaunch()
                onLaunchGuest(target, useTurnip, liquidGlass, isDarkResolved)
            }
        }
    }

    LaunchedEffect(autoLaunchAppName, apps) {
        if (autoLaunchAppName != null && apps.isNotEmpty()) {
            apps.firstOrNull { it.name.equals(autoLaunchAppName, ignoreCase = true) }?.let { target ->
                onConsumeAutoLaunchName()
                onLaunchGuest(target, useTurnip, liquidGlass, isDarkResolved)
            }
        }
    }

    LaunchedEffect(autoLaunchSimulator) {
        if (autoLaunchSimulator) {
            onConsumeAutoLaunchSimulator()
            context.startActivity(
                SimulatorActivity.createIntent(
                    context = context,
                    useTurnip = useTurnip,
                    liquidGlass = liquidGlass
                )
            )
        }
    }

    val ipaPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri != null) {
            val fileName = resolveDisplayName(context, uri) ?: "app.ipa"
            scope.launch {
                snackbarHostState.showSnackbar("Converting $fileName on-device...")
                val res = withContext(Dispatchers.IO) {
                    runCatching { IpaInstaller.importFromUri(context, uri, fileName) }
                }
                res.onSuccess { entry ->
                    reloadApps()
                    val msg = "Installed ${entry.name} (${entry.statusNote})"
                    wizardStatus = msg
                    snackbarHostState.showSnackbar(msg)
                }.onFailure { err ->
                    val msg = "Import failed: ${err.message}"
                    wizardStatus = msg
                    snackbarHostState.showSnackbar(msg)
                }
            }
        }
    }

    val ipswPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri != null) {
            scope.launch {
                ipswProgress = IpswImportProgress(1, "Preparing IPSW import...")
                val res = IpswImporter.importFromUri(context, uri) { prog ->
                    ipswProgress = prog
                }
                ipswProgress = null
                res.onSuccess { msg ->
                    refreshTick += 1
                    wizardStatus = msg
                    snackbarHostState.showSnackbar(msg)
                }.onFailure { err ->
                    val msg = err.message ?: "IPSW import failed"
                    wizardStatus = msg
                    snackbarHostState.showSnackbar(msg)
                }
            }
        }
    }

    if (showWizard) {
        SetupWizardScreen(
            readiness = readiness,
            importStatusMessage = wizardStatus,
            ipswProgress = ipswProgress,
            onDownloadIpsw = {
                val browserIntent = Intent(Intent.ACTION_VIEW, Uri.parse(IpswImporter.RECOMMENDED_IPSW_URL))
                runCatching { context.startActivity(browserIntent) }
                    .onFailure { wizardStatus = "No browser app found to open download link" }
            },
            onCopyIpswUrl = {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cm?.setPrimaryClip(ClipData.newPlainText("iOS IPSW URL", IpswImporter.RECOMMENDED_IPSW_URL))
                wizardStatus = "Copied IPSW download URL to clipboard"
            },
            onPickIpsw = { ipswPicker.launch(arrayOf("*/*")) },
            onPickIpa = { ipaPicker.launch(arrayOf("*/*")) },
            onFinish = {
                prefs.edit().putBoolean("wizard_completed", true).apply()
                showWizard = false
            }
        )
        return
    }

    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        containerColor = MaterialTheme.colorScheme.surface,
        snackbarHost = { SnackbarHost(snackbarHostState) },
        topBar = {
            LargeTopAppBar(
                title = {
                    Text(
                        text = if (selectedTab == 0) "Harmonios" else "Runtime",
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                },
                colors = TopAppBarDefaults.largeTopAppBarColors(
                    containerColor = MaterialTheme.colorScheme.surface,
                    scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer
                ),
                scrollBehavior = scrollBehavior
            )
        },
        floatingActionButton = {
            if (selectedTab == 0) {
                ExtendedFloatingActionButton(
                    onClick = { ipaPicker.launch(arrayOf("*/*")) },
                    icon = { Icon(Icons.Rounded.Add, contentDescription = null) },
                    text = { Text("Import IPA") }
                )
            }
        },
        bottomBar = {
            NavigationBar {
                NavigationBarItem(
                    selected = selectedTab == 0,
                    onClick = { selectedTab = 0 },
                    icon = {
                        Icon(
                            if (selectedTab == 0) Icons.Filled.Apps else Icons.Outlined.Apps,
                            contentDescription = "Apps"
                        )
                    },
                    label = { Text("Apps") }
                )
                NavigationBarItem(
                    selected = selectedTab == 1,
                    onClick = { selectedTab = 1 },
                    icon = {
                        Icon(
                            if (selectedTab == 1) Icons.Filled.Tune else Icons.Outlined.Tune,
                            contentDescription = "Runtime"
                        )
                    },
                    label = { Text("Runtime") }
                )
            }
        }
    ) { innerPadding ->
        if (selectedTab == 0) {
            AppsHomeTab(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding),
                apps = apps,
                iosCacheReady = readiness.iosCachePresent,
                devicePreset = DevicePresets.find(featureFlags.deviceModel),
                onLaunchSimulator = {
                    context.startActivity(
                        SimulatorActivity.createIntent(
                            context = context,
                            useTurnip = useTurnip,
                            liquidGlass = liquidGlass
                        )
                    )
                },
                onLaunch = { app -> onLaunchGuest(app, useTurnip, liquidGlass, isDarkResolved) },
                onDelete = { app ->
                    scope.launch {
                        withContext(Dispatchers.IO) { IpaInstaller.deleteInstalledApp(context, app.id) }
                        reloadApps()
                    }
                }
            )
        } else {
            RuntimeSettingsTab(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding),
                readiness = readiness,
                useTurnip = useTurnip,
                onUseTurnipChange = {
                    useTurnip = it
                    prefs.edit().putBoolean("use_turnip", it).apply()
                },
                liquidGlass = liquidGlass,
                onLiquidGlassChange = {
                    liquidGlass = it
                    prefs.edit().putBoolean("liquid_glass", it).apply()
                },
                featureFlags = featureFlags,
                onFeatureFlagsChange = { updated ->
                    featureFlags = updated
                    HostConfigWriter.saveFeatureFlags(context, updated)
                },
                themeMode = themeMode,
                onThemeModeChange = onThemeModeChange,
                onOpenWizard = { showWizard = true }
            )
        }
    }
}

@Composable
private fun AppsHomeTab(
    modifier: Modifier,
    apps: List<GuestAppEntry>,
    iosCacheReady: Boolean,
    devicePreset: DevicePreset,
    onLaunchSimulator: () -> Unit,
    onLaunch: (GuestAppEntry) -> Unit,
    onDelete: (GuestAppEntry) -> Unit
) {
    LazyColumn(
        modifier = modifier,
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 96.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        if (iosCacheReady) {
            item {
                Card(
                    shape = RoundedCornerShape(24.dp),
                    colors = CardDefaults.cardColors(
                        containerColor = MaterialTheme.colorScheme.primaryContainer
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { onLaunchSimulator() }
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Box(
                            modifier = Modifier
                                .size(52.dp)
                                .clip(RoundedCornerShape(14.dp))
                                .background(MaterialTheme.colorScheme.primary),
                            contentAlignment = Alignment.Center
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.PhoneIphone,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onPrimary,
                                modifier = Modifier.size(28.dp)
                            )
                        }
                        Spacer(Modifier.width(16.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "iOS Simulator",
                                style = MaterialTheme.typography.titleMedium,
                                color = MaterialTheme.colorScheme.onPrimaryContainer
                            )
                            Text(
                                text = devicePreset.name,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.85f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        Spacer(Modifier.width(8.dp))
                        androidx.compose.material3.Button(
                            onClick = onLaunchSimulator,
                            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp)
                        ) {
                            Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(4.dp))
                            Text("Boot")
                        }
                    }
                }
            }
        }

        item {
            Text(
                text = "Installed apps",
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, start = 4.dp)
            )
        }

        items(apps, key = { it.id }) { app ->
            Card(
                shape = RoundedCornerShape(24.dp),
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { onLaunch(app) }
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    if (app.icon != null) {
                        Box(
                            modifier = Modifier
                                .size(52.dp)
                                .clip(RoundedCornerShape(14.dp))
                                .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                            contentAlignment = Alignment.Center
                        ) {
                            Image(
                                bitmap = app.icon.asImageBitmap(),
                                contentDescription = app.name,
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    } else {
                        Box(
                            modifier = Modifier
                                .size(52.dp)
                                .clip(RoundedCornerShape(14.dp))
                                .background(MaterialTheme.colorScheme.primaryContainer),
                            contentAlignment = Alignment.Center
                        ) {
                            Text(
                                text = app.name.take(1).uppercase(),
                                style = MaterialTheme.typography.titleLarge,
                                color = MaterialTheme.colorScheme.onPrimaryContainer
                            )
                        }
                    }

                    Spacer(Modifier.width(16.dp))

                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = app.name,
                            style = MaterialTheme.typography.titleMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        Text(
                            text = "${app.bundleId} · v${app.version}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }

                    if (!app.isBundled) {
                        IconButton(onClick = { onDelete(app) }) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteOutline,
                                contentDescription = "Delete",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                        }
                    }

                    FilledTonalButton(
                        onClick = { onLaunch(app) },
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp)
                    ) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Open")
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RuntimeSettingsTab(
    modifier: Modifier,
    readiness: RuntimeReadiness,
    useTurnip: Boolean,
    onUseTurnipChange: (Boolean) -> Unit,
    liquidGlass: Boolean,
    onLiquidGlassChange: (Boolean) -> Unit,
    featureFlags: SimFeatureFlags,
    onFeatureFlagsChange: (SimFeatureFlags) -> Unit,
    themeMode: Int,
    onThemeModeChange: (Int) -> Unit,
    onOpenWizard: () -> Unit
) {
    val context = LocalContext.current
    var showDevicePicker by remember { mutableStateOf(false) }
    var deviceFilter by remember { mutableStateOf<DeviceCategory?>(null) }
    val selectedPreset = remember(featureFlags.deviceModel) {
        DevicePresets.find(featureFlags.deviceModel)
    }
    val dm = context.resources.displayMetrics
    val hostW = dm.widthPixels.coerceAtLeast(1)
    val hostH = dm.heightPixels.coerceAtLeast(1)

    if (showDevicePicker) {
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        val ranked = remember(hostW, hostH, deviceFilter) {
            DevicePresets.rankForHost(hostW, hostH, deviceFilter)
        }
        ModalBottomSheet(
            onDismissRequest = { showDevicePicker = false },
            sheetState = sheetState
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 24.dp)
            ) {
                Text(
                    text = "Simulated Device Model",
                    style = MaterialTheme.typography.titleLarge,
                    color = MaterialTheme.colorScheme.onSurface
                )
                Text(
                    text = "Host display: $hostW × $hostH (${DevicePresets.formatAspectRatio(hostW, hostH)})",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
                Spacer(Modifier.height(12.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = deviceFilter == null,
                        onClick = { deviceFilter = null },
                        label = { Text("All") }
                    )
                    FilterChip(
                        selected = deviceFilter == DeviceCategory.IPHONE,
                        onClick = { deviceFilter = DeviceCategory.IPHONE },
                        label = { Text("iPhone") }
                    )
                    FilterChip(
                        selected = deviceFilter == DeviceCategory.IPAD,
                        onClick = { deviceFilter = DeviceCategory.IPAD },
                        label = { Text("iPad") }
                    )
                }
                Spacer(Modifier.height(8.dp))
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(380.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    items(ranked, key = { it.preset.model }) { item ->
                        val isSelected = item.preset.model == featureFlags.deviceModel
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(14.dp))
                                .background(
                                    if (isSelected) MaterialTheme.colorScheme.primaryContainer
                                    else MaterialTheme.colorScheme.surfaceContainerLow
                                )
                                .clickable {
                                    onFeatureFlagsChange(featureFlags.copy(deviceModel = item.preset.model))
                                    showDevicePicker = false
                                }
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        text = item.preset.name,
                                        style = MaterialTheme.typography.bodyLarge,
                                        color = MaterialTheme.colorScheme.onSurface
                                    )
                                    if (item.recommended) {
                                        Spacer(Modifier.width(6.dp))
                                        Text(
                                            text = "Recommended",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.primary
                                        )
                                    }
                                }
                                Text(
                                    text = "${item.preset.width}×${item.preset.height} · ${item.aspectLabel} · ${item.preset.model}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            if (isSelected) {
                                Icon(
                                    imageVector = Icons.Rounded.CheckCircle,
                                    contentDescription = "Selected",
                                    tint = MaterialTheme.colorScheme.primary,
                                    modifier = Modifier.size(20.dp)
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    LazyColumn(
        modifier = modifier,
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        item {
            Card(
                shape = RoundedCornerShape(24.dp),
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                ),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(modifier = Modifier.padding(20.dp)) {
                    Text(
                        text = "Performance & System Features",
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary
                    )
                    Spacer(Modifier.height(12.dp))
                    ToggleRow(
                        title = "Dynamic Wallpapers",
                        subtitle = "Enable PosterBoard / dynamic wallpapers (uses more RAM)",
                        checked = featureFlags.wallpaperEnabled,
                        enabled = true,
                        onCheckedChange = {
                            onFeatureFlagsChange(featureFlags.copy(wallpaperEnabled = it))
                        }
                    )
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    ToggleRow(
                        title = "Home Screen Widgets",
                        subtitle = "Enable chronod / WidgetRenderer extensions",
                        checked = featureFlags.widgetsEnabled,
                        enabled = true,
                        onCheckedChange = {
                            onFeatureFlagsChange(featureFlags.copy(widgetsEnabled = it))
                        }
                    )
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { showDevicePicker = true }
                            .padding(vertical = 4.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                            Text(
                                text = "Simulated Device Model",
                                style = MaterialTheme.typography.bodyLarge,
                                color = MaterialTheme.colorScheme.onSurface
                            )
                            Text(
                                text = "${selectedPreset.width}×${selectedPreset.height} · ${DevicePresets.formatAspectRatio(selectedPreset.width, selectedPreset.height)} · ${selectedPreset.model}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        Text(
                            text = selectedPreset.name,
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.primary
                        )
                    }
                }
            }
        }
        item {
            Card(
                shape = RoundedCornerShape(24.dp),
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                ),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(modifier = Modifier.padding(20.dp)) {
                    Text(
                        text = "Environment",
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary
                    )
                    Spacer(Modifier.height(12.dp))
                    StatusRow("iOS Shared Cache", if (readiness.iosCachePresent) "Installed" else "Missing", readiness.iosCachePresent)
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    StatusRow("iOS Boot Loader", if (readiness.iosBootPresent) "Installed" else "Missing", readiness.iosBootPresent)
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    StatusRow("Cache Data Pack", if (readiness.dataPackBytes > 0) formatByteSize(readiness.dataPackBytes) else "Missing", readiness.dataPackBytes > 0)
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    StatusRow("QuartzCore default.metallib", if (readiness.metallibPresent) "Ready" else "Missing", readiness.metallibPresent)
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    StatusRow("iOS System Fonts", if (readiness.fontsPresent) "Ready" else "Missing", readiness.fontsPresent)
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    StatusRow("Mesa Turnip Driver", if (readiness.turnipPresent) "v26.0.0 R8" else "Not bundled", readiness.turnipPresent)
                }
            }
        }

        item {
            Card(
                shape = RoundedCornerShape(24.dp),
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                ),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(modifier = Modifier.padding(20.dp)) {
                    Text(
                        text = "Graphics & Appearance",
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary
                    )
                    Spacer(Modifier.height(12.dp))
                    ToggleRow(
                        title = "Mesa Turnip Vulkan 1.4",
                        subtitle = "Use bundled Adreno driver via libadrenotools",
                        checked = useTurnip,
                        enabled = readiness.turnipPresent,
                        onCheckedChange = onUseTurnipChange
                    )
                    HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    ToggleRow(
                        title = "Liquid Glass",
                        subtitle = "Enable iOS 26 glass backdrop effects",
                        checked = liquidGlass,
                        enabled = true,
                        onCheckedChange = onLiquidGlassChange
                    )
                    HorizontalDivider(modifier = Modifier.padding(vertical = 12.dp), color = MaterialTheme.colorScheme.outlineVariant)
                    Text(
                        text = "Theme",
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface
                    )
                    Spacer(Modifier.height(8.dp))
                    val labels = listOf("System", "Light", "Dark")
                    SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                        labels.forEachIndexed { idx, label ->
                            SegmentedButton(
                                selected = themeMode == idx,
                                onClick = { onThemeModeChange(idx) },
                                shape = SegmentedButtonDefaults.itemShape(idx, labels.size)
                            ) {
                                Text(label)
                            }
                        }
                    }
                }
            }
        }

        item {
            val context = LocalContext.current
            Card(
                shape = RoundedCornerShape(24.dp),
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                ),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(modifier = Modifier.padding(20.dp)) {
                    Text(
                        text = "About",
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary
                    )
                    Spacer(Modifier.height(12.dp))
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                runCatching {
                                    context.startActivity(
                                        Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/oboard"))
                                    )
                                }
                            }
                            .padding(vertical = 4.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = "GitHub",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurface
                        )
                        Text(
                            text = "@oboard",
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.primary
                        )
                    }
                }
            }
        }

        item {
            FilledTonalButton(
                onClick = onOpenWizard,
                modifier = Modifier.fillMaxWidth()
            ) {
                Icon(Icons.Rounded.AutoFixHigh, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text("Run Setup Wizard")
            }
        }
    }
}

@Composable
private fun StatusRow(label: String, value: String, ok: Boolean) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurface
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(
                imageVector = if (ok) Icons.Rounded.CheckCircle else Icons.Rounded.ErrorOutline,
                contentDescription = null,
                tint = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
                modifier = Modifier.size(18.dp)
            )
            Spacer(Modifier.width(6.dp))
            Text(
                text = value,
                style = MaterialTheme.typography.labelLarge,
                color = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error
            )
        }
    }
}

@Composable
private fun ToggleRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange, enabled = enabled)
    }
}

private fun resolveDisplayName(context: Context, uri: Uri): String? {
    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) {
            val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (idx >= 0) return cursor.getString(idx)
        }
    }
    return uri.lastPathSegment?.substringAfterLast('/')
}
