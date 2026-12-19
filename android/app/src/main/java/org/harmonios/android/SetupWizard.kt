package org.harmonios.android

import android.os.Build
import android.os.StatFs
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.PhoneAndroid
import androidx.compose.material.icons.rounded.RocketLaunch
import androidx.compose.material.icons.rounded.Storage
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

data class RuntimeReadiness(
    val turnipPresent: Boolean,
    val iosCachePresent: Boolean,
    val iosBootPresent: Boolean,
    val dataPackBytes: Long,
    val metallibPresent: Boolean,
    val fontsPresent: Boolean,
    val springBoardPresent: Boolean = false
) {
    val isReady: Boolean
        get() = iosCachePresent && iosBootPresent && dataPackBytes > 0L && metallibPresent && fontsPresent
}

@Composable
fun SetupWizardScreen(
    readiness: RuntimeReadiness,
    importStatusMessage: String?,
    ipswProgress: IpswImportProgress?,
    onDownloadIpsw: () -> Unit,
    onCopyIpswUrl: () -> Unit,
    onPickIpsw: () -> Unit,
    onPickIpa: () -> Unit,
    onFinish: () -> Unit
) {
    val context = LocalContext.current
    var step by remember { mutableIntStateOf(0) }
    val freeBytes = remember {
        runCatching {
            StatFs(context.filesDir.absolutePath).availableBytes
        }.getOrDefault(0L)
    }
    val hasEnoughSpace = freeBytes >= 6L * 1024 * 1024 * 1024

    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.surface
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 24.dp, vertical = 12.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "Step ${step + 1} of 3",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary
                )
                TextButton(onClick = onFinish) {
                    Text("Skip")
                }
            }

            LinearProgressIndicator(
                progress = { (step + 1) / 3f },
                strokeCap = StrokeCap.Round,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp)
            )

            Spacer(Modifier.height(24.dp))

            LazyColumn(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(16.dp),
                contentPadding = PaddingValues(bottom = 16.dp)
            ) {
                when (step) {
                    0 -> {
                        item {
                            WizardHero(
                                icon = Icons.Rounded.PhoneAndroid,
                                title = "Welcome to Harmonios",
                                subtitle = "Run native ARM64 iOS apps directly on Android — no PC required."
                            )
                        }
                        item {
                            Card(
                                shape = RoundedCornerShape(24.dp),
                                colors = CardDefaults.cardColors(
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                                )
                            ) {
                                Column(modifier = Modifier.padding(20.dp)) {
                                    Text(
                                        text = "Device preflight",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                    )
                                    Spacer(Modifier.height(12.dp))
                                    WizardCheckRow(
                                        title = "Device & OS",
                                        detail = "${Build.MANUFACTURER} ${Build.MODEL} · Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})",
                                        ok = Build.VERSION.SDK_INT >= 31
                                    )
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant
                                    )
                                    WizardCheckRow(
                                        title = "CPU Architecture",
                                        detail = Build.SUPPORTED_ABIS.joinToString(", "),
                                        ok = Build.SUPPORTED_ABIS.contains("arm64-v8a")
                                    )
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant
                                    )
                                    WizardCheckRow(
                                        title = "GPU Vulkan Driver",
                                        detail = if (readiness.turnipPresent) {
                                            "Mesa Turnip v26.0.0 R8 (Vulkan 1.4, bundled)"
                                        } else {
                                            "System Vulkan driver"
                                        },
                                        ok = true
                                    )
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant
                                    )
                                    WizardCheckRow(
                                        title = "Available Storage",
                                        detail = "${formatByteSize(freeBytes)} free (6 GiB recommended)",
                                        ok = hasEnoughSpace
                                    )
                                }
                            }
                        }
                    }

                    1 -> {
                        item {
                            WizardHero(
                                icon = Icons.Rounded.Storage,
                                title = "Import iOS Firmware (.ipsw)",
                                subtitle = "Download an official Apple iOS 27 IPSW, then import it here to automatically build ioscache, cache-data.pack, fonts, and Metal shaders on-device."
                            )
                        }
                        item {
                            Card(
                                shape = RoundedCornerShape(24.dp),
                                colors = CardDefaults.cardColors(
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                                )
                            ) {
                                Column(
                                    modifier = Modifier.padding(20.dp),
                                    verticalArrangement = Arrangement.spacedBy(12.dp)
                                ) {
                                    Text(
                                        text = IpswImporter.RECOMMENDED_IPSW_TITLE,
                                        style = MaterialTheme.typography.titleMedium,
                                        color = MaterialTheme.colorScheme.onSurface
                                    )
                                    Text(
                                        text = "${IpswImporter.RECOMMENDED_IPSW_FILENAME} (~7.8 GB)",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                                    ) {
                                        FilledTonalButton(
                                            onClick = onDownloadIpsw,
                                            enabled = ipswProgress == null,
                                            modifier = Modifier.weight(1f)
                                        ) {
                                            Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                                            Spacer(Modifier.width(6.dp))
                                            Text("Download")
                                        }
                                        OutlinedButton(
                                            onClick = onCopyIpswUrl,
                                            enabled = ipswProgress == null,
                                            modifier = Modifier.weight(1f)
                                        ) {
                                            Icon(Icons.Rounded.ContentCopy, contentDescription = null, modifier = Modifier.size(18.dp))
                                            Spacer(Modifier.width(6.dp))
                                            Text("Copy link")
                                        }
                                    }
                                    Button(
                                        onClick = onPickIpsw,
                                        enabled = ipswProgress == null,
                                        modifier = Modifier.fillMaxWidth()
                                    ) {
                                        Icon(Icons.Rounded.FolderOpen, contentDescription = null, modifier = Modifier.size(18.dp))
                                        Spacer(Modifier.width(8.dp))
                                        Text(if (ipswProgress != null) "Importing IPSW..." else "Import .ipsw from storage")
                                    }
                                    if (ipswProgress != null) {
                                        Spacer(Modifier.height(4.dp))
                                        LinearProgressIndicator(
                                            progress = { (ipswProgress.percent / 100f).coerceIn(0f, 1f) },
                                            strokeCap = StrokeCap.Round,
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .height(6.dp)
                                        )
                                        Text(
                                            text = "${ipswProgress.percent}% · ${ipswProgress.message}",
                                            style = MaterialTheme.typography.bodySmall,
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
                                )
                            ) {
                                Column(modifier = Modifier.padding(20.dp)) {
                                    WizardCheckRow(
                                        title = "iOS Shared Cache",
                                        detail = if (readiness.iosCachePresent) "Ready" else "Generated automatically from .ipsw",
                                        ok = readiness.iosCachePresent
                                    )
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant
                                    )
                                    WizardCheckRow(
                                        title = "Cache Data Pack",
                                        detail = if (readiness.dataPackBytes > 0) formatByteSize(readiness.dataPackBytes) else "Generated automatically from .ipsw",
                                        ok = readiness.dataPackBytes > 0
                                    )
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant
                                    )
                                    WizardCheckRow(
                                        title = "QuartzCore default.metallib",
                                        detail = if (readiness.metallibPresent) "Ready" else "Extracted from .ipsw",
                                        ok = readiness.metallibPresent
                                    )
                                    HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 12.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant
                                    )
                                    WizardCheckRow(
                                        title = "iOS Fonts & SF Symbols",
                                        detail = if (readiness.fontsPresent) "Ready" else "Extracted from .ipsw",
                                        ok = readiness.fontsPresent
                                    )
                                }
                            }
                        }
                        if (importStatusMessage != null && ipswProgress == null) {
                            item {
                                Text(
                                    text = importStatusMessage,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.primary
                                )
                            }
                        }
                    }

                    else -> {
                        item {
                            WizardHero(
                                icon = Icons.Rounded.RocketLaunch,
                                title = if (readiness.isReady) "All set" else "Ready to explore",
                                subtitle = if (readiness.isReady) {
                                    "Your phone is ready to convert and launch .ipa packages on-device with Turnip Vulkan 1.4."
                                } else {
                                    "Some iOS system cache files are still missing. You can import them anytime in Runtime."
                                }
                            )
                        }
                        item {
                            Card(
                                shape = RoundedCornerShape(24.dp),
                                colors = CardDefaults.cardColors(
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                                )
                            ) {
                                Column(
                                    modifier = Modifier.padding(20.dp),
                                    verticalArrangement = Arrangement.spacedBy(12.dp)
                                ) {
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Icon(
                                            Icons.Rounded.Memory,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(22.dp)
                                        )
                                        Spacer(Modifier.width(12.dp))
                                        Text(
                                            text = "On-device IPA installation",
                                            style = MaterialTheme.typography.titleMedium,
                                            color = MaterialTheme.colorScheme.onSurface
                                        )
                                    }
                                    Text(
                                        text = "Pick any unencrypted ARM64 .ipa or .tipa file. Harmonios converts it on-device in under a second and launches it in an isolated process.",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                    )
                                    FilledTonalButton(
                                        onClick = onPickIpa,
                                        modifier = Modifier.fillMaxWidth()
                                    ) {
                                        Icon(Icons.Rounded.FolderOpen, contentDescription = null, modifier = Modifier.size(18.dp))
                                        Spacer(Modifier.width(8.dp))
                                        Text("Import an .ipa package")
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 8.dp, bottom = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (step > 0) {
                    FilledTonalButton(onClick = { step -= 1 }) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Back")
                    }
                } else {
                    Spacer(Modifier.width(8.dp))
                }

                Button(
                    onClick = { if (step < 2) step += 1 else onFinish() },
                    contentPadding = PaddingValues(horizontal = 24.dp, vertical = 12.dp)
                ) {
                    Text(if (step < 2) "Continue" else "Get started")
                    Spacer(Modifier.width(6.dp))
                    Icon(
                        if (step < 2) Icons.AutoMirrored.Rounded.ArrowForward else Icons.Rounded.RocketLaunch,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp)
                    )
                }
            }
        }
    }
}

@Composable
private fun WizardHero(icon: ImageVector, title: String, subtitle: String) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(
            modifier = Modifier
                .size(56.dp)
                .clip(RoundedCornerShape(18.dp))
                .background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onPrimaryContainer,
                modifier = Modifier.size(28.dp)
            )
        }
        Text(
            text = title,
            style = MaterialTheme.typography.headlineMedium,
            color = MaterialTheme.colorScheme.onSurface
        )
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant
        )
    }
}

@Composable
private fun WizardCheckRow(title: String, detail: String, ok: Boolean) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(
            imageVector = if (ok) Icons.Rounded.CheckCircle else Icons.Rounded.ErrorOutline,
            contentDescription = null,
            tint = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
            modifier = Modifier.size(22.dp)
        )
        Spacer(Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                text = detail,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

internal fun formatByteSize(bytes: Long): String {
    val kb = 1024.0
    val mb = kb * 1024.0
    val gb = mb * 1024.0
    return when {
        bytes >= gb -> String.format("%.2f GiB", bytes / gb)
        bytes >= mb -> String.format("%.1f MiB", bytes / mb)
        bytes >= kb -> String.format("%.1f KiB", bytes / kb)
        else -> "$bytes B"
    }
}
