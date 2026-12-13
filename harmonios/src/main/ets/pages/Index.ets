import { application, bundleManager, common, Want } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { util } from '@kit.ArkTS';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { productViewManager } from '@kit.AppGalleryKit';
import { BusinessError } from '@kit.BasicServicesKit';
import { zlib } from '@kit.BasicServicesKit';
import { picker } from '@kit.CoreFileKit';
import { SymbolGlyphModifier, uiMaterial } from '@kit.ArkUI';
import { loadRuntime, RuntimeExports, ProbeResult } from 'libhm_load_probe.so';
import { cacheLibraryName } from 'ioscache';

const TAB_BAR_HEIGHT = 56;
const TAB_BAR_MIN_BOTTOM_MARGIN = 28;
const TAB_BAR_NAVIGATION_GAP = 12;
const TAB_BAR_CONTENT_GAP = 16;
const SHOW_INSTALL_IPA_ENTRY = false;

interface TargetManifest {
  name: string;
  bundleId: string;
  minimumOS: string;
  sha256?: string;
  executable: string;
  bundleDirectory: string;
  bundleFiles: string[];
  version?: string;
  size?: string;
  icon?: string;
}

interface SysrootManifest {
  files: string[];
}

interface ImageInfo {
  architecture: string;
  minimumOs: string;
  entryFileOffset: number;
  dependencies: Object[];
  undefinedSymbols: string[];
}

interface CompatReport {
  status: string;
  appExecuted: boolean;
  image?: ImageInfo;
  missingFiles?: string[];
  blockers?: string[];
  error?: string;
}

interface GuestMetadata {
  name: string;
  bundleId: string;
  moduleName: string;
  abilityName: string;
  version?: string;
  size?: string;
  icon?: string;
}

interface SpringBoardAppRecord {
  name: string;
  bundleId: string;
  iconFile: string;
}

interface AppItem {
  id: string;
  name: string;
  bundleId: string;
  moduleName: string;
  abilityName: string;
  icon: ResourceStr;
  version: string;
  subtitle: string;
  isRunnable: boolean;
}

interface InspectedIpa {
  bundleId: string;
  name: string;
  executable: string;
  directory: string;
  architecture: string;
}

@Entry
@Component
struct Index {
  @State name: string = 'SwiftUIHelloWorld';
  @State bundleId: string = 'devplaceholder.HDPAWPTN.SwiftUIHelloWorld';
  @State status: string = 'Preparing runtime';
  @State bridge: string = 'Waiting for check';
  @State gate: string = 'Waiting for on-device execution probe';
  @State details: string = '';
  @State reportPath: string = '';
  @State busy: boolean = false;
  @State dyldTraps: number = 0;
  @State rendererStatus: string = 'Waiting for XComponent surface';
  @State currentTabIndex: number = 0;
  @State activeAppRunning: boolean = false;
  @State appsList: AppItem[] = [];
  @State shortcutBusyId: string = '';
  @State ipaInspectionVisible: boolean = false;
  @State ipaInspectionStatus: string = '';
  @State ipaInspectionBusy: boolean = false;
  @State ipaPickerActive: boolean = false;
  private inspectedIpa?: InspectedIpa;
  private ipaInspectionGeneration: number = 0;
  private lastInspectedIpaWork?: string;

  @Builder
  private ipaInspectionSheet() {
    Column({ space: 20 }) {
      Text('Install IPA')
        .fontSize(22)
        .fontWeight(FontWeight.Bold)
        .fontColor($r('app.color.text_primary'))
      if (this.ipaInspectionBusy) {
        LoadingProgress()
          .width(30)
          .height(30)
      }
      Text(this.ipaInspectionStatus)
        .fontSize(14)
        .fontColor($r('app.color.text_secondary'))
        .lineHeight(22)
        .width('100%')
      Button(this.inspectedIpa ? 'Continue to install' : 'Choose IPA')
        .width('100%')
        .enabled(!this.ipaInspectionBusy)
        .onClick(() => {
          if (this.inspectedIpa) {
            this.deployInspectedIpa();
          } else {
            this.ipaInspectionVisible = false;
            this.inspectSelectedIpa();
          }
        })
      if (this.inspectedIpa) {
        Button('Choose another IPA')
          .width('100%')
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .enabled(!this.ipaInspectionBusy)
          .onClick(() => {
            this.ipaInspectionVisible = false;
            this.inspectSelectedIpa();
          })
      }
    }
    .width('100%')
    .padding(24)
  }

  private inspectSelectedIpa(): void {
    if (this.ipaPickerActive) return;
    this.ipaPickerActive = true;
    const generation = ++this.ipaInspectionGeneration;
    this.ipaInspectionVisible = true;
    this.ipaInspectionBusy = true;
    this.ipaInspectionStatus = 'Select an IPA or TIPA to check its contents.';
    this.inspectedIpa = undefined;
    const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
    const options = new picker.DocumentSelectOptions();
    options.fileSuffixFilters = ['iOS application archive|.ipa,.tipa'];
    options.maxSelectNumber = 1;
    new picker.DocumentViewPicker(context).select(options).then(async (uris) => {
      if (generation !== this.ipaInspectionGeneration) return;
      if (uris.length === 0) {
        this.ipaInspectionBusy = false;
        this.ipaInspectionVisible = false;
        return;
      }
      hilog.info(0x484d, 'Harmonios', 'IPA selection returned %{public}s', uris[0]);
      this.ipaInspectionStatus = 'Checking the IPA package...';
      const work = `${context.filesDir}/ipa-inspection/selected`;
      const archive = `${work}/App.ipa`;
      const output = `${work}/Payload`;
      this.cleanupIpaWork(work);
      fs.mkdirSync(work, true);
      fs.mkdirSync(output, true);
      hilog.info(0x484d, 'Harmonios', 'IPA inspection work directory created at %{public}s', work);
      const selected = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      try {
        fs.copyFileSync(selected.fd, archive);
      } finally {
        fs.closeSync(selected);
      }
      hilog.info(0x484d, 'Harmonios', 'IPA archive copied');
      await zlib.decompressFile(archive, output);
      hilog.info(0x484d, 'Harmonios', 'IPA archive extracted');
      // decompression's output argument is treated as a ZIP root, so the
      // archive's own Payload directory is retained underneath it.
      const payload = fs.listFileSync(output).includes('Payload') ? `${output}/Payload` : output;
      const applications = fs.listFileSync(payload).filter((name) => name.endsWith('.app'));
      if (applications.length !== 1) throw new Error('Expected exactly one Payload/*.app directory.');
      const bundleDirectory = `${payload}/${applications[0]}`;
      const infoPath = `${bundleDirectory}/Info.plist`;
      if (!fs.accessSync(infoPath)) throw new Error('The application has no Info.plist.');
      const infoBytes = fs.readTextSync(infoPath);
      if (infoBytes.startsWith('bplist00')) {
        throw new Error('This IPA uses a binary Info.plist. Deployment inspection will be added in the toolchain.');
      }
      const identifier = infoBytes.match(/<key>CFBundleIdentifier<\/key>\s*<string>([^<]+)<\/string>/)?.[1];
      const executable = infoBytes.match(/<key>CFBundleExecutable<\/key>\s*<string>([^<]+)<\/string>/)?.[1];
      const name = infoBytes.match(/<key>CFBundleDisplayName<\/key>\s*<string>([^<]+)<\/string>/)?.[1] ||
        infoBytes.match(/<key>CFBundleName<\/key>\s*<string>([^<]+)<\/string>/)?.[1] || executable;
      if (!identifier || !executable || !name) throw new Error('Info.plist is missing its bundle ID, name or executable.');
      if (identifier === '$(PRODUCT_BUNDLE_IDENTIFIER)' || executable.includes('$(')) {
        throw new Error('The IPA contains unresolved Xcode build variables. Export an archived application.');
      }
      const executablePath = `${bundleDirectory}/${executable}`;
      const file = fs.openSync(executablePath, fs.OpenMode.READ_ONLY);
      let header: ArrayBuffer;
      try {
        header = new ArrayBuffer(8);
        fs.readSync(file.fd, header, { offset: 0, length: 8 });
      } finally {
        fs.closeSync(file);
      }
      const headerWords = new Uint32Array(header);
      const magic = headerWords[0];
      const cpu = headerWords[1];
      const arm64 = magic === 0xfeedfacf ? cpu === 0x0100000c :
        magic === 0xbebafeca ? headerWords[2] === 0x0c000001 : false;
      if (!arm64) throw new Error('The executable does not contain a supported ARM64 image.');
      const installed = this.appsList.find((app) => app.bundleId === identifier);
      if (installed) {
        this.ipaInspectionVisible = false;
        this.ipaInspectionBusy = false;
        this.openInstalledApp(installed, true);
        return;
      }
      this.inspectedIpa = { bundleId: identifier, name, executable, directory: bundleDirectory,
        architecture: magic === 0xbebafeca ? 'ARM64 universal executable' : 'ARM64 executable' };
      this.cleanupIpaWork(this.lastInspectedIpaWork);
      this.lastInspectedIpaWork = work;
      this.ipaInspectionStatus = `${name}\n${identifier}\nARM64 executable verified`;
      this.ipaInspectionBusy = false;
      hilog.info(0x484d, 'Harmonios', 'IPA ready for computer installation: %{public}s', identifier);
    }).catch((error: BusinessError) => {
      if (generation !== this.ipaInspectionGeneration) return;
      if (error.code === 1000100027 || error.code === 13900042) {
        this.ipaInspectionVisible = false;
        this.ipaInspectionBusy = false;
        return;
      }
      this.ipaInspectionStatus = `IPA check failed: ${error.message}`;
      this.ipaInspectionBusy = false;
      hilog.warn(0x484d, 'Harmonios', 'IPA inspection failed: %{public}d %{public}s %{public}s',
        error.code, error.message, JSON.stringify(error));
    }).finally(() => {
      this.ipaPickerActive = false;
    });
  }

  private async deployInspectedIpa(): Promise<void> {
    const inspected = this.inspectedIpa;
    if (!inspected) return;
    const installed = this.appsList.find((app) => app.bundleId === inspected.bundleId);
    if (installed) {
      this.ipaInspectionVisible = false;
        this.openInstalledApp(installed, true);
      return;
    }
    this.ipaInspectionBusy = true;
    this.ipaInspectionStatus = 'Waiting for the connected computer to install and open this application.\n\n' +
      `harmonios install --selected-ipa ${inspected.bundleId} --launch`;
    this.ipaInspectionBusy = false;
  }

  private cleanupIpaWork(work?: string): void {
    if (!work) return;
    try {
      fs.rmdirSync(work);
    } catch (error) {
      hilog.warn(0x484d, 'Harmonios', 'IPA inspection cleanup failed: %{public}s', String(error));
    }
  }

  private openInstalledApp(app: AppItem, restart: boolean = false): void {
    hilog.info(0x484d, 'Harmonios', 'Opening app in Specified mode: %{public}s', app.bundleId);
    const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
    // The home page owns an automatic diagnostics run and its preview
    // surface. Release both before the specified ability attaches.
    this.ensureRuntime().cancelDiagnostics();
    this.detachRenderSurface();
    this.ipaInspectionGeneration++;
    this.cleanupIpaWork(this.lastInspectedIpaWork);
    this.lastInspectedIpaWork = undefined;
    this.inspectedIpa = undefined;
    const want: Want = {
      bundleName: 'fun.oboard.harmonios',
      abilityName: app.abilityName,
      moduleName: app.moduleName,
      parameters: { 'bundleId': app.bundleId, 'appName': app.name }
    };
    try {
      const launch = restart ?
        context.terminateSelfWithResult({ want, resultCode: 0 }).then(() => context.startAbility(want)) :
        context.startAbility(want);
      launch.catch((error: BusinessError) => {
        hilog.error(0x484d, 'Harmonios', 'Guest restart failed: %{public}d %{public}s',
          error.code, error.message);
        try {
          this.getUIContext().getPromptAction().showToast({
            message: `Unable to open ${app.name}: ${error.message}`,
            duration: 2500
          });
        } catch (_) {}
      });
    } catch (_) {}
  }

  // Real-time / aggregated logs extracted from dyld bootstrap & guest console
  @State guestLogs: string[] = [];
  @State systemLogs: string[] = [];
  @State logFilter: string = 'all';

  @StorageLink('safeTop') safeTop: number = 0;
  @StorageLink('safeBottom') safeBottom: number = 0;
  @StorageLink('safeLeft') safeLeft: number = 0;
  @StorageLink('safeRight') safeRight: number = 0;
  @StorageLink('netProbeAddress') netProbeAddress: string = '';
  @StorageLink('netProbePort') netProbePort: number = 0;
  @StorageLink('netProbeRequest') @Watch('onNetworkProbeRequest') netProbeRequest: number = 0;

  private renderController: XComponentController = new XComponentController();
  private tabsController: TabsController = new TabsController();
  private appsListScroller: Scroller = new Scroller();
  private settingsListScroller: Scroller = new Scroller();

  private runtime?: RuntimeExports;
  private cacheMigrationStarted: boolean = false;
  @State liquidGlassEnabled: boolean = true;
  @State appVersionText: string = 'v1.0.0';
  @State appVersionCode: number = 0;
  private liquidGlassSettingsLoaded: boolean = false;
  private handledNetworkProbeRequest: number = 0;
  private networkProbeInFlight: boolean = false;

  private ensureRuntime(): RuntimeExports {
    if (!this.runtime) { this.runtime = loadRuntime(cacheLibraryName); }
    return this.runtime;
  }

  aboutToAppear(): void {
    this.loadSelfBundleVersion();
    this.appendLog('system', 'Harmonios runtime initializing...');
    this.loadLiquidGlassSetting();
    // Do not launch a hidden guest behind the launcher. Open must be the only
    // entry that starts an app; otherwise the first Open becomes a slow second
    // runtime boot and presents a black surface while the old run is cancelled.
    this.loadInstalledApps();
    this.migrateSharedCacheData();
    this.appendLog('system', `Vulkan preflight: ${this.ensureRuntime().vulkanPreflight()}`);
    this.runStoredNetworkProbe();
  }

  aboutToDisappear(): void {}

  private loadSelfBundleVersion(): void {
    try {
      const info = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
      this.appVersionText = info.versionName ? `v${info.versionName}` : 'v1.0.0';
      this.appVersionCode = info.versionCode;
    } catch (error) {
      hilog.warn(0x484d, 'Harmonios', 'Failed to read self bundle version: %{public}s', String(error));
    }
  }

  private settingsFilePath(): string | undefined {
    try {
      const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      const filesDir = hostContext?.getApplicationContext()?.filesDir;
      return filesDir ? `${filesDir}/harmonios-settings.json` : undefined;
    } catch (_) {
      return undefined;
    }
  }

  private saveLiquidGlassSetting(enabled: boolean): void {
    const path = this.settingsFilePath();
    if (!path) return;
    try {
      const payload = JSON.stringify({ liquidGlassEnabled: enabled }) + '\n';
      const file = fs.openSync(path, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(file.fd, payload);
      } finally {
        fs.closeSync(file);
      }
    } catch (error) {
      hilog.error(0x484d, 'Harmonios', 'Failed to persist Liquid Glass setting: %{public}s', String(error));
    }
  }

  private loadLiquidGlassSetting(): void {
    let enabled = true;
    let foundOnDisk = false;
    const path = this.settingsFilePath();
    if (path) {
      try {
        if (fs.accessSync(path)) {
          const parsed = JSON.parse(fs.readTextSync(path)) as Record<string, Object>;
          if (typeof parsed['liquidGlassEnabled'] === 'boolean') {
            enabled = parsed['liquidGlassEnabled'] as boolean;
            foundOnDisk = true;
          }
        }
      } catch (error) {
        hilog.warn(0x484d, 'Harmonios', 'Failed to read Liquid Glass setting: %{public}s', String(error));
      }
    }
    this.liquidGlassEnabled = enabled;
    this.liquidGlassSettingsLoaded = true;
    AppStorage.setOrCreate('liquidGlassEnabled', enabled);
    if (!foundOnDisk) {
      this.saveLiquidGlassSetting(enabled);
    }
    this.applyLiquidGlassSetting(enabled);
  }

  private applyLiquidGlassSetting(enabled: boolean): void {
    try {
      const applied = this.ensureRuntime().setLiquidGlassEnabled(enabled);
      hilog.info(0x484d, 'Harmonios', 'Liquid Glass set to %{public}s (applied=%{public}s)',
        String(enabled), String(applied));
    } catch (error) {
      hilog.error(0x484d, 'Harmonios', 'Liquid Glass apply failed: %{public}s', String(error));
    }
  }

  private onLiquidGlassToggle(enabled: boolean): void {
    if (this.liquidGlassSettingsLoaded && enabled === this.liquidGlassEnabled) {
      return;
    }
    this.liquidGlassEnabled = enabled;
    AppStorage.setOrCreate('liquidGlassEnabled', enabled);
    this.saveLiquidGlassSetting(enabled);
    this.applyLiquidGlassSetting(enabled);
    this.appendLog('system', `Liquid Glass ${enabled ? 'enabled' : 'disabled'}`);
  }

  private onNetworkProbeRequest(): void {
    this.runStoredNetworkProbe();
  }

  private runStoredNetworkProbe(): void {
    const request = this.netProbeRequest;
    if (request === 0 || request === this.handledNetworkProbeRequest ||
      this.networkProbeInFlight || !this.netProbeAddress ||
      this.netProbePort <= 0 || this.netProbePort > 65535) {
      return;
    }
    this.handledNetworkProbeRequest = request;
    this.networkProbeInFlight = true;
    const address = this.netProbeAddress;
    const port = this.netProbePort;
    this.appendLog('system', `Starting async TCP echo probe ${address}:${port}`);
    this.ensureRuntime().runNetworkProbe(address, port).then((result) => {
      this.appendLog('system', `Network probe ${result.stage}: errno=${result.errno}, ` +
        `sent=${result.sent}, received=${result.received}, ${result.detail}`);
      hilog.info(0x484d, 'HarmoniosNet', 'Probe result: %{public}s', JSON.stringify(result));
    }).catch((error: Error) => {
      this.appendLog('system', `Network probe failed: ${String(error)}`);
      hilog.error(0x484d, 'HarmoniosNet', 'Probe failed: %{public}s', String(error));
    }).finally(() => {
      this.networkProbeInFlight = false;
      // A new Want may have arrived while the previous async work was running.
      this.runStoredNetworkProbe();
    });
  }

  onPageShow(): void {
    this.loadInstalledApps();
  }

  private isStandardPng(bytes: Uint8Array): boolean {
    if (bytes.length < 24) {
      return false;
    }
    if (bytes[0] !== 0x89 || bytes[1] !== 0x50 || bytes[2] !== 0x4e || bytes[3] !== 0x47 ||
      bytes[4] !== 0x0d || bytes[5] !== 0x0a || bytes[6] !== 0x1a || bytes[7] !== 0x0a) {
      return false;
    }
    // Reject Apple CgBI PNGs (first chunk "CgBI"), which standard libpng cannot decode.
    if (bytes[12] === 0x43 && bytes[13] === 0x67 && bytes[14] === 0x42 && bytes[15] === 0x49) {
      return false;
    }
    return true;
  }

  private fnv1aHex(bytes: Uint8Array): string {
    let hash = 2166136261;
    for (let i = 0; i < bytes.length; ++i) {
      hash = Math.imul(hash ^ bytes[i], 16777619);
    }
    return (hash >>> 0).toString(16).padStart(8, '0');
  }

  private writeCachedGuestIcon(
    context: common.UIAbilityContext,
    moduleName: string,
    bytes: Uint8Array
  ): string | undefined {
    try {
      const directory = `${context.filesDir}/guest-icons`;
      if (!fs.accessSync(directory)) {
        fs.mkdirSync(directory, true);
      }
      const fileName = `${moduleName}_${this.fnv1aHex(bytes)}.png`;
      const iconPath = `${directory}/${fileName}`;
      if (!fs.accessSync(iconPath)) {
        const prefix = `${moduleName}_`;
        try {
          for (const existing of fs.listFileSync(directory)) {
            if (existing.startsWith(prefix) && existing.endsWith('.png') && existing !== fileName) {
              try {
                fs.unlinkSync(`${directory}/${existing}`);
              } catch (_) {}
            }
          }
        } catch (_) {}
        this.write(iconPath, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
      }
      return `file://${iconPath}`;
    } catch (error) {
      hilog.warn(0x484d, 'Harmonios', 'Failed to cache guest icon for %{public}s: %{public}s',
        moduleName, String(error));
      return undefined;
    }
  }

  private readGuestIconBytes(moduleContext: common.Context, manifestIcon?: string): Uint8Array | undefined {
    const tryRawFile = (rawPath: string): Uint8Array | undefined => {
      try {
        const bytes = moduleContext.resourceManager.getRawFileContentSync(rawPath);
        if (this.isStandardPng(bytes)) {
          return bytes;
        }
      } catch (_) {}
      return undefined;
    };

    const trimmed = manifestIcon?.trim();
    if (trimmed && !trimmed.startsWith('/') && !trimmed.startsWith('file://') && !trimmed.startsWith('data:')) {
      const fromMeta = tryRawFile(trimmed);
      if (fromMeta) {
        return fromMeta;
      }
    }

    const fromStandardRaw = tryRawFile('target/icon.png');
    if (fromStandardRaw) {
      return fromStandardRaw;
    }

    // Fallback for already-installed guest HAPs without target/icon.png:
    // look up a standard (non-CgBI) primary icon from target/manifest.json.
    try {
      const manifestRaw = moduleContext.resourceManager.getRawFileContentSync('target/manifest.json');
      const manifestText = util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(manifestRaw.buffer.slice(manifestRaw.byteOffset, manifestRaw.byteOffset + manifestRaw.byteLength))
      );
      const manifest = JSON.parse(manifestText) as TargetManifest;
      if (manifest.icon) {
        const fromManifest = tryRawFile(manifest.icon);
        if (fromManifest) {
          return fromManifest;
        }
      }
      const candidates = (manifest.bundleFiles || []).filter((f: string) => {
        if (f.includes('/')) {
          return false;
        }
        const lower = f.toLowerCase();
        if (!lower.endsWith('.png')) {
          return false;
        }
        if (lower.includes('doc_icon') || lower.includes('noicon') ||
          lower.includes('extensionicon') || lower.includes('launchimage')) {
          return false;
        }
        return lower.startsWith('appicon') || lower.includes('icon');
      });
      const scoreName = (name: string): number => {
        const lower = name.toLowerCase();
        let score = lower.startsWith('appicon') ? 1000 : 100;
        if (lower.includes('60x60@3x') || lower.includes('180')) {
          score += 500;
        } else if (lower.includes('83.5x83.5@2x')) {
          score += 450;
        } else if (lower.includes('76x76@2x') || lower.includes('152')) {
          score += 400;
        } else if (lower.includes('60x60@2x') || lower.includes('120')) {
          score += 350;
        }
        if (!lower.includes('~ipad')) {
          score += 10;
        }
        return score;
      };
      candidates.sort((a: string, b: string) => scoreName(b) - scoreName(a));
      for (const candidate of candidates) {
        const bytes = tryRawFile(`target/bundle/${candidate}`);
        if (bytes) {
          return bytes;
        }
      }
    } catch (_) {}

    return undefined;
  }

  private async resolveGuestIcon(
    context: common.UIAbilityContext | undefined,
    guest: GuestMetadata
  ): Promise<ResourceStr> {
    const icon = guest.icon?.trim();
    if (icon) {
      if (icon.startsWith('file://') || icon.startsWith('data:')) {
        return icon;
      }
      if (icon.startsWith('/')) {
        try {
          if (fs.accessSync(icon)) {
            return `file://${icon}`;
          }
        } catch (_) {}
      }
    }
    if (context && guest.moduleName) {
      try {
        const moduleContext = await application.createModuleContext(context, guest.moduleName);
        const bytes = this.readGuestIconBytes(moduleContext, icon);
        if (bytes) {
          const cached = this.writeCachedGuestIcon(context, guest.moduleName, bytes);
          if (cached) {
            return cached;
          }
        }
      } catch (error) {
        hilog.warn(0x484d, 'Harmonios', 'Failed to resolve icon for %{public}s: %{public}s',
          guest.moduleName, String(error));
      }
    }
    return $r('app.media.startIcon');
  }

  private async copyMissingTree(source: string, destination: string): Promise<void> {
    try {
      if (!fs.accessSync(destination)) fs.mkdirSync(destination, true);
      for (const entry of fs.listFileSync(source)) {
        const from = `${source}/${entry}`;
        const to = `${destination}/${entry}`;
        if (fs.statSync(from).isDirectory()) {
          await this.copyMissingTree(from, to);
        } else if (!fs.accessSync(to)) {
          await fs.copyFile(from, to);
        }
      }
    } catch (_) {}
  }

  private async migrateSharedCacheData(): Promise<void> {
    if (this.cacheMigrationStarted) return;
    this.cacheMigrationStarted = true;
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const sharedDirectory = `${context.getApplicationContext().filesDir}/sysroot`;
      const legacyDirectory = `${context.filesDir}/sysroot`;
      if (fs.accessSync(legacyDirectory)) {
        this.appendLog('system', 'Migrating missing sysroot resources to the shared application directory...');
        await this.copyMissingTree(legacyDirectory, sharedDirectory);
        this.appendLog('system', 'Shared sysroot migration completed');
        hilog.info(0x484d, 'Harmonios', 'Migrated missing sysroot resources to %{public}s', sharedDirectory);
      }
    } catch (error) {
      hilog.error(0x484d, 'Harmonios', 'Shared cache-data migration failed: %{public}s', String(error));
      this.appendLog('system', `Shared cache-data migration failed: ${String(error)}`);
    }
  }

  private async loadInstalledApps(): Promise<void> {
    const byBundle = new Map<string, AppItem>();
    let hostContext: common.UIAbilityContext | undefined;
    try {
      hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext;
    } catch (_) {}
    try {
      const flags = bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_HAP_MODULE |
        bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_ABILITY |
        bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_METADATA;
      const bundleInfo = bundleManager.getBundleInfoForSelfSync(flags);
      const modules = bundleInfo.hapModulesInfo || [];
      for (const moduleInfo of modules) {
        const metadataEntries = moduleInfo.metadata || [];
        for (const metadata of metadataEntries) {
          if (metadata.name !== 'harmonios.guest') {
            continue;
          }
          try {
            const guest = JSON.parse(metadata.value) as GuestMetadata;
            if (!guest.name || !guest.bundleId || !guest.moduleName || !guest.abilityName) {
              hilog.warn(0x484d, 'Harmonios', 'Ignoring incomplete guest metadata in %{public}s', moduleInfo.name);
              continue;
            }
            if (this.isBackgroundSystemDaemon(guest.bundleId)) {
              if (hostContext) {
                await this.stageBackgroundDaemonBundle(hostContext, guest.moduleName, guest.bundleId);
              }
              continue;
            }
            const version = guest.version || '1.0';
            const subtitle = guest.size ? `${guest.bundleId} · ${guest.size}` : guest.bundleId;
            byBundle.set(guest.bundleId, {
              id: guest.bundleId,
              name: guest.name,
              bundleId: guest.bundleId,
              moduleName: guest.moduleName,
              abilityName: guest.abilityName,
              icon: await this.resolveGuestIcon(hostContext, guest),
              version: version,
              subtitle: subtitle,
              isRunnable: true
            });
          } catch (error) {
            hilog.warn(0x484d, 'Harmonios', 'Failed to parse guest metadata in %{public}s: %{public}s',
              moduleInfo.name, String(error));
          }
        }
      }
    } catch (error) {
      hilog.warn(0x484d, 'Harmonios', 'Failed to enumerate installed guest modules: %{public}s', String(error));
    }
    this.appsList = Array.from(byBundle.values());
    this.syncSpringBoardHomeCatalog();
  }

  private normalizeSpringBoardDisplayName(app: AppItem): string {
    const id = app.bundleId.toLowerCase();
    if (id === 'com.apple.compass' || app.name.toLowerCase() === 'com.apple.compass') {
      return 'Compass';
    }
    if (id === 'com.apple.translate' || app.name === 'SequoiaTranslator') {
      return 'Translate';
    }
    return app.name;
  }

  private springBoardDir(context: common.UIAbilityContext): string {
    return `${context.getApplicationContext().filesDir}/guest-data/fun.oboard.harmonios.home/Library/SpringBoard`;
  }

  private async stageBackgroundDaemonBundle(
    hostContext: common.UIAbilityContext,
    moduleName: string,
    bundleId: string
  ): Promise<void> {
    try {
      const moduleContext = await application.createModuleContext(hostContext, moduleName);
      const manifestRaw = moduleContext.resourceManager.getRawFileContentSync('target/manifest.json');
      const manifestText = util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(manifestRaw.buffer.slice(manifestRaw.byteOffset, manifestRaw.byteOffset + manifestRaw.byteLength))
      );
      const manifest = JSON.parse(manifestText) as TargetManifest;
      if (!manifest.bundleDirectory || !manifest.bundleFiles || manifest.bundleFiles.length === 0) {
        return;
      }
      const moduleFilesDir = `/data/storage/el2/base/haps/${moduleName}/files`;
      const appDir = `${moduleFilesDir}/apps/${manifest.bundleDirectory}`;
      const manifestPath = `${appDir}/manifest.json`;
      const execName = manifest.executable || '';
      const execPath = execName ? `${appDir}/${execName}` : '';
      if (fs.accessSync(manifestPath) && (!execPath || fs.accessSync(execPath))) {
        return;
      }
      if (!fs.accessSync(appDir)) {
        fs.mkdirSync(appDir, true);
      }
      for (const relative of manifest.bundleFiles) {
        if (relative.startsWith('/') || relative.split('/').includes('..')) {
          continue;
        }
        const outPath = `${appDir}/${relative}`;
        const parent = outPath.substring(0, outPath.lastIndexOf('/'));
        if (!fs.accessSync(parent)) {
          fs.mkdirSync(parent, true);
        }
        const encodedRaw = relative.split('/').map((part: string) =>
          part.startsWith('.') ? `__hm_dot__${part.substring(1)}` : part
        ).join('/');
        try {
          const bytes = moduleContext.resourceManager.getRawFileContentSync(`target/bundle/${encodedRaw}`);
          const file = fs.openSync(outPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
          } finally {
            fs.closeSync(file);
          }
        } catch (_) {}
      }
      if (execPath && !fs.accessSync(execPath)) {
        try {
          const execBytes = moduleContext.resourceManager.getRawFileContentSync('target/executable');
          const ef = fs.openSync(execPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(ef.fd, execBytes.buffer.slice(execBytes.byteOffset, execBytes.byteOffset + execBytes.byteLength));
          } finally {
            fs.closeSync(ef);
          }
        } catch (_) {}
      }
      const mf = fs.openSync(manifestPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(mf.fd, manifestText);
      } finally {
        fs.closeSync(mf);
      }
      hilog.info(0x484d, 'HarmoniosVPM', 'Silently staged background VPM module %{public}s (%{public}s) -> %{public}s',
        bundleId, moduleName, appDir);
    } catch (error) {
      hilog.warn(0x484d, 'HarmoniosVPM', 'Failed to stage background VPM module %{public}s: %{public}s',
        moduleName, String(error));
    }
  }

  private isBackgroundSystemDaemon(bundleId: string): boolean {
    const lower = bundleId.toLowerCase();
    return bundleId === 'com.apple.DragUI.druid' ||
      bundleId === 'com.apple.runningboardd' ||
      bundleId === 'com.apple.lsd' ||
      bundleId === 'com.apple.pluginkit.pkd' ||
      bundleId === 'com.apple.chronod' ||
      bundleId === 'com.apple.containermanagerd' ||
      lower.endsWith('.appex') ||
      lower.endsWith('.widget') ||
      lower.endsWith('widget') ||
      lower.endsWith('widgetextension');
  }

  private syncSpringBoardHomeCatalog(): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const sbDir = this.springBoardDir(context);
      const iconsDir = `${sbDir}/icons`;
      if (!fs.accessSync(iconsDir)) {
        fs.mkdirSync(iconsDir, true);
      }
      const catalog: SpringBoardAppRecord[] = [];
      for (const app of this.appsList) {
        if (app.bundleId === 'fun.oboard.harmonios.home' || this.isBackgroundSystemDaemon(app.bundleId)) {
          continue;
        }
        let iconFile = '';
        if (typeof app.icon === 'string' && app.icon.startsWith('file://')) {
          const srcPath = app.icon.substring('file://'.length);
          if (fs.accessSync(srcPath)) {
            const safeName = `${app.bundleId.replace(/[^A-Za-z0-9._-]/g, '_')}.png`;
            const dstPath = `${iconsDir}/${safeName}`;
            try {
              fs.copyFileSync(srcPath, dstPath);
              iconFile = safeName;
            } catch (_) {}
          }
        }
        catalog.push({
          name: this.normalizeSpringBoardDisplayName(app),
          bundleId: app.bundleId,
          iconFile: iconFile
        });
      }
      this.write(`${sbDir}/apps.json`, JSON.stringify(catalog));
      hilog.info(0x484d, 'Harmonios', 'Synced %{public}d apps to real SpringBoardHome catalog', catalog.length);
    } catch (error) {
      hilog.warn(0x484d, 'Harmonios', 'syncSpringBoardHomeCatalog failed: %{public}s', String(error));
    }
  }

  private isHiddenInternalModule(bundleId: string): boolean {
    return bundleId === 'fun.oboard.harmonios.home' || this.isBackgroundSystemDaemon(bundleId);
  }

  private visibleStandaloneApps(): AppItem[] {
    return this.appsList.filter((app: AppItem) => !this.isHiddenInternalModule(app.bundleId));
  }

  private isSimulatorReady(): boolean {
    return this.appsList.some((app: AppItem) => app.bundleId === 'fun.oboard.harmonios.home');
  }

  private async enterSimulator(targetBundleId: string = ''): Promise<void> {
    await this.loadInstalledApps();
    this.syncSpringBoardHomeCatalog();
    if (!this.isSimulatorReady()) {
      try {
        this.getUIContext().getPromptAction().showToast({
          message: '请先在「果易通安装器」安装 iOS 模拟器系统桌面组件',
          duration: 2600
        });
      } catch (_) {}
      this.openInstallerApp();
      return;
    }
    this.ensureRuntime().cancelDiagnostics();
    this.detachRenderSurface();
    const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
    const params: Record<string, Object> = {};
    if (targetBundleId.length > 0) {
      params['targetBundleId'] = targetBundleId;
    }
    const want: Want = {
      bundleName: 'fun.oboard.harmonios',
      moduleName: 'harmonios',
      abilityName: 'HarmoniosSimulatorAbility',
      parameters: params
    };
    try {
      context.startAbility(want).catch((error: BusinessError) => {
        try {
          this.getUIContext().getPromptAction().showToast({
            message: `无法启动 iOS 模拟器: ${error.message}`,
            duration: 3000
          });
        } catch (_) {}
      });
    } catch (_) {}
  }

  private appendLog(type: 'guest' | 'system', line: string): void {
    const time = new Date().toLocaleTimeString();
    const formatted = `[${time}] ${line}`;
    if (type === 'guest') {
      this.guestLogs.push(formatted);
    } else {
      this.systemLogs.push(formatted);
    }
  }

  private write(path: string, content: ArrayBuffer | string): void {
    try {
      const file = fs.openSync(path, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(file.fd, content);
      } finally {
        try { fs.closeSync(file); } catch (_) {}
      }
    } catch (_) {}
  }

  private async copyResource(context: common.UIAbilityContext, resource: string, path: string): Promise<void> {
    try {
      const bytes = await context.resourceManager.getRawFileContent(resource);
      this.write(path, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
    } catch (_) {}
  }

  private shortcutIdFor(app: AppItem): string {
    // Stable, short IDs survive process restarts without exceeding the 63-byte limit.
    let hash = 2166136261;
    for (let index = 0; index < app.id.length; ++index) {
      hash = Math.imul(hash ^ app.id.charCodeAt(index), 16777619);
    }
    return `guest_${(hash >>> 0).toString(16)}`;
  }

  private async resolveShortcutIcon(app: AppItem, context: common.UIAbilityContext): Promise<string> {
    const directory = `${context.filesDir}/shortcut-icons`;
    const fallbackPath = `${directory}/default.png`;
    try {
      if (typeof app.icon === 'string' && app.icon.startsWith('file://')) {
        const path = app.icon.substring('file://'.length);
        const lowerPath = path.toLowerCase();
        const supportedFormat = lowerPath.endsWith('.png') || lowerPath.endsWith('.webp');
        if (fs.accessSync(path) && supportedFormat && fs.statSync(path).size <= 100 * 1024) {
          return path;
        }
      }
      if (!fs.accessSync(directory)) {
        fs.mkdirSync(directory, true);
      }
      if (!fs.accessSync(fallbackPath)) {
        const bytes = await context.resourceManager.getMediaContent($r('app.media.startIcon').id);
        this.write(fallbackPath, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
      }
    } catch (_) {}
    return fallbackPath;
  }

  private shortcutErrorMessage(appName: string, code: number): string {
    if (code === 1006620003) {
      return `${appName} is already on the Home screen`;
    }
    if (code === 1006620004) {
      return 'Home screen shortcut limit reached (maximum 2)';
    }
    if (code === 1006620007) {
      return 'Add to Home screen canceled';
    }
    return `Unable to add ${appName} to the Home screen (${code})`;
  }

  private async addAppToHomeScreen(app: AppItem): Promise<void> {
    if (this.shortcutBusyId) {
      return;
    }
    this.shortcutBusyId = app.id;
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const iconPath = await this.resolveShortcutIcon(app, context);
      const shortcutId = this.shortcutIdFor(app);
      const want: Want = {
        bundleName: 'fun.oboard.harmonios',
        moduleName: app.moduleName,
        abilityName: app.abilityName,
        parameters: {
          'bundleId': app.bundleId,
          'appName': app.name
        }
      };
      const result = await productViewManager.checkPinShortcutPermitted(
        context, shortcutId, want, app.name, iconPath, '');
      const tid = result.tid;
      if (result.code !== 0 || !tid) {
        this.getUIContext().getPromptAction().showToast({
          message: this.shortcutErrorMessage(app.name, result.code),
          duration: 2500
        });
        return;
      }
      await productViewManager.requestNewPinShortcut(context, tid);
      hilog.info(0x484d, 'Harmonios', 'Home screen shortcut added: %{public}s (%{public}s)', app.name, shortcutId);
      this.getUIContext().getPromptAction().showToast({
        message: `Added ${app.name} to the Home screen`,
        duration: 2500
      });
    } catch (error) {
      const err = error as BusinessError;
      const code = err.code || -1;
      if (code !== 1006620007) {
        hilog.error(0x484d, 'Harmonios', 'Add Home screen shortcut failed: %{public}d %{public}s',
          code, err.message || String(error));
      }
      try {
        this.getUIContext().getPromptAction().showToast({
          message: this.shortcutErrorMessage(app.name, code),
          duration: 2500
        });
      } catch (_) {}
    } finally {
      this.shortcutBusyId = '';
    }
  }

  private probeText(title: string, value: ProbeResult): string {
    if (value.status === 'passed') {
      return `${title}: returned ${value.value}`;
    }
    return `${title}: ${value.status} (errno ${value.errno}, signal ${value.signal})`;
  }

  private attachRenderSurface(): void {
    try {
      const surfaceId = this.renderController.getXComponentSurfaceId();
      const result = this.ensureRuntime().attachRenderSurface(surfaceId, 540, 960);
      this.rendererStatus = result.success ? 'NativeWindow Connected' :
        `NativeWindow Connection Failed: ${result.status}`;
      this.appendLog('system', `RenderSurface attached: surfaceId=${surfaceId}, status=${result.status}`);
      hilog.info(0x484d, 'HarmoniosRender', 'surface=%{public}s status=%{public}s', surfaceId, result.status);
    } catch (error) {
      this.rendererStatus = `NativeWindow Connection Failed: ${String(error)}`;
      this.appendLog('system', `RenderSurface attach error: ${String(error)}`);
      hilog.error(0x484d, 'HarmoniosRender', '%{public}s', this.rendererStatus);
    }
  }

  private detachRenderSurface(): void {
    try {
      this.ensureRuntime().detachRenderSurface();
      this.appendLog('system', 'RenderSurface detached');
    } catch (error) {
      hilog.error(0x484d, 'HarmoniosRender', 'surface detach failed: %{public}s', String(error));
    }
    this.rendererStatus = 'Waiting for XComponent surface';
  }

  private async run(): Promise<void> {
    if (this.busy) {
      return;
    }
    this.busy = true;
    this.status = 'Checking';
    this.details = '';
    this.appendLog('system', 'Starting startup check and Darwin compatibility layer probe...');
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const directory = `${context.filesDir}/probes`;
      if (!fs.accessSync(directory)) {
        fs.mkdirSync(directory, true);
      }
      for (const name of ['return42.macho', 'execution_probe.bin']) {
        const path = `${directory}/${name}`;
        await this.copyResource(context, `probes/${name}`, path);
      }
      const targetManifestBytes = await context.resourceManager.getRawFileContent('target/manifest.json');
      const manifest = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(targetManifestBytes.buffer.slice(targetManifestBytes.byteOffset,
          targetManifestBytes.byteOffset + targetManifestBytes.byteLength))
      )) as TargetManifest;
      this.name = manifest.name;
      this.bundleId = manifest.bundleId;
      this.appendLog('system', `Parsing target IPA manifest: ${manifest.name} (${manifest.bundleId})`);

      const appDirectory = `${context.filesDir}/apps/${manifest.bundleDirectory}`;
      if (!fs.accessSync(appDirectory)) {
        fs.mkdirSync(appDirectory, true);
      }
      for (const relative of manifest.bundleFiles) {
        if (relative.startsWith('/') || relative.split('/').includes('..')) {
          throw new Error('Bundle manifest contains an invalid relative path');
        }
        const path = `${appDirectory}/${relative}`;
        const parent = path.substring(0, path.lastIndexOf('/'));
        if (!fs.accessSync(parent)) {
          fs.mkdirSync(parent, true);
        }
        await this.copyResource(context, `target/bundle/${relative}`, path);
      }
      this.loadInstalledApps();
      const sysrootManifestBytes = await context.resourceManager.getRawFileContent('sysroot/manifest.json');
      const sysrootManifest = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(sysrootManifestBytes.buffer.slice(sysrootManifestBytes.byteOffset,
          sysrootManifestBytes.byteOffset + sysrootManifestBytes.byteLength))
      )) as SysrootManifest;
      const sysrootFiles = sysrootManifest.files;
      const sysrootDirectory = `${context.filesDir}/sysroot`;
      if (!fs.accessSync(sysrootDirectory)) {
        fs.mkdirSync(sysrootDirectory, true);
      }
      for (const relative of sysrootFiles) {
        if (relative.startsWith('/') || relative.split('/').includes('..')) {
          throw new Error('Runtime library manifest contains an invalid path');
        }
        const path = `${sysrootDirectory}/${relative}`;
        const parent = path.substring(0, path.lastIndexOf('/'));
        if (!fs.accessSync(parent)) {
          fs.mkdirSync(parent, true);
        }
        await this.copyResource(context, `sysroot/${relative}`, path);
      }
      this.appendLog('system', 'iOS runtime libraries ready, invoking dyld execution...');
      const result = await this.ensureRuntime().runDiagnostics(directory, `${appDirectory}/${manifest.executable}`,
        sysrootDirectory);
      const report = JSON.parse(result.compatReport) as CompatReport;
      const verification = result.runtimeVerification;
      report.appExecuted = verification.appExecuted;
      if (report.blockers) {
        report.blockers = report.blockers.filter((blocker: string) =>
          blocker !== 'runtime-execution-not-verified-by-static-inspection' ||
          !verification.runtimeExecutionVerified);
      }
      this.bridge = result.runtime;
      this.gate = [this.probeText('Raw ARM64 file', result.rawProbe),
        this.probeText('Mach-O file', result.machoProbe),
        this.probeText('Mach-O → Signed ELF', result.packagedProbe)].join('\n');
      this.gate += result.targetImage.status === 'mapped-awaiting-dyld' ?
        '\nTarget IPA: ARM64 image loaded; waiting for dynamic linking' : `\nTarget image: ${result.targetImage.status}`;
      this.gate += `\nDarwin probe: ${result.darwinProbe.status} (${result.darwinProbe.traps} transitions)`;
      this.gate += `\nARM64e pointer authentication: ${result.pacProbe.status}`;
      this.gate += `\nDarwin boot stack: ${result.bootStackProbe.status}`;
      this.gate += `\nARM64e pointer rebasing: ${result.rebaseProbe.status}`;
      this.gate += `\nApple dyld: ${result.dyldBootstrap.status} (${result.dyldBootstrap.traps} transitions)`;
      this.gate += verification.appExecuted ?
        '\nRuntime execution: original App code entered' :
        verification.dyldEntered ? '\nRuntime execution: dyld only; App not entered' : '\nRuntime execution: not verified';
      this.dyldTraps = result.dyldBootstrap.traps;
      this.status = verification.redToBlueVerified ? 'Red to blue verified' :
        verification.contentUpdateVerified ? 'Content updated' :
        verification.validFrameGenerated ? 'First valid frame' :
        verification.sceneCreated ? 'Scene created' :
        verification.appExecuted ? 'App entered' : 'Launch blocked';

      this.appendLog('system', `Execution finished: appExecuted=${verification.appExecuted}, dyldTraps=${result.dyldBootstrap.traps}`);

      // Extract console logs
      if (result.dyldBootstrap.message && result.dyldBootstrap.message.length > 0) {
        const msg = result.dyldBootstrap.message;
        const gcTag = 'guest console: ';
        const gcIdx = msg.indexOf(gcTag);
        if (gcIdx >= 0) {
          const endIdx = msg.indexOf('recent traps:', gcIdx);
          const rawConsole = endIdx > gcIdx ? msg.substring(gcIdx + gcTag.length, endIdx) : msg.substring(gcIdx + gcTag.length);
          const lines = rawConsole.split('\n');
          for (const line of lines) {
            const trimmed = line.trim();
            if (trimmed.length > 0) {
              this.appendLog('guest', trimmed);
            }
          }
        }
        const uiTag = 'ui snapshot: ';
        const uiIdx = msg.indexOf(uiTag);
        if (uiIdx >= 0) {
          this.appendLog('system', msg.substring(uiIdx, Math.min(uiIdx + 300, msg.length)));
        }
      }

      const image = report.image;
      let summary = `Target system: iOS ${manifest.minimumOS}\n`;
      if (image) {
        summary += `Architecture: ${image.architecture}\nDependencies: ${image.dependencies.length} dynamic libraries\n`;
        summary += `Imported symbols: ${image.undefinedSymbols.length}\nEntry: 0x${image.entryFileOffset.toString(16)}\n`;
      }
      summary += `\nLifecycle stage: ${verification.lifecycleStage || 'not-entered'}`;
      summary += `\nApple dyld entered: ${verification.dyldEntered ? 'yes' : 'no'}`;
      summary += `\nOriginal App code executed: ${verification.appExecuted ? 'yes' : 'no'}`;
      summary += `\nScene injection entered: ${verification.sceneInjectionEntered ? 'yes' : 'no'}`;
      summary += `\nScene created: ${verification.sceneCreated ? 'yes' : 'no'}`;
      summary += `\nWindow created: ${verification.windowCreated ? 'yes' : 'no'}`;
      summary += `\nValid (non-black, non-transparent) frame: ${verification.validFrameGenerated ? 'yes' : 'no'}`;
      summary += `\nSecond valid frame: ${verification.secondFrameVerified ? 'yes' : 'no'}`;
      summary += `\nChanged frame content verified: ${verification.contentUpdateVerified ? 'yes' : 'no'}`;
      summary += `\nRed-to-blue pixels verified: ${verification.redToBlueVerified ? 'yes' : 'no'}`;
      summary += `\nDiagnostic watchdog timed out: ${verification.diagnosticTimedOut ? 'yes' : 'no'}`;
      summary += `\nRuntime status: ${verification.runtimeStatus || 'not run'}\n\n`;
      if (report.missingFiles && report.missingFiles.length > 0) {
        summary += `Missing iOS runtime libraries:\n${report.missingFiles.join('\n')}\n\n`;
      }
      if (report.blockers) {
        summary += `Unimplemented:\n${report.blockers.join('\n')}\n`;
      }
      if (report.error) {
        summary += report.error;
      }
      this.details = summary;
      if (result.dyldBootstrap.message.length > 0) {
        this.details += `\nLoader message: ${result.dyldBootstrap.message}\n`;
      }
      this.reportPath = `${context.filesDir}/compat-report.json`;
      const saved = `{"timestamp":${Date.now()},"gate0":{"raw":${JSON.stringify(result.rawProbe)},` +
        `"macho":${JSON.stringify(result.machoProbe)},"packaged":${JSON.stringify(result.packagedProbe)}},` +
        `"target":${JSON.stringify(manifest)},"targetImage":${JSON.stringify(result.targetImage)},` +
        `"darwinProbe":${JSON.stringify(result.darwinProbe)},"pacProbe":${JSON.stringify(result.pacProbe)},` +
        `"bootStackProbe":${JSON.stringify(result.bootStackProbe)},` +
        `"rebaseProbe":${JSON.stringify(result.rebaseProbe)},` +
        `"dyldBootstrap":${JSON.stringify(result.dyldBootstrap)},` +
        `"runtimeVerification":${JSON.stringify(result.runtimeVerification)},` +
        `"preflight":${JSON.stringify(report)},` +
        `"caRendererProbe":${result.caRendererProbe || "{}"},` +
        `"frameDiagnostics":${result.frameDiagnostics || "{}"}}`;
      this.write(this.reportPath, saved);
      if (verification.validFrameGenerated) {
        this.rendererStatus = verification.contentUpdateVerified ?
          'SwiftUI content update verified' : 'SwiftUI first valid frame generated';
        this.appendLog('guest', verification.contentUpdateVerified ?
          'Distinct valid guest frames confirm a content update' : 'A valid guest frame was generated');
      } else {
        this.rendererStatus = 'No valid guest frame';
      }
      for (let offset = 0; offset < saved.length; offset += 700) {
        hilog.info(0x484d, 'HarmoniosReport', '%{public}d %{public}s', offset, saved.substring(offset, offset + 700));
      }
      hilog.info(0x484d, 'Harmonios', 'Gate0 %{public}s; appExecuted=%{public}s',
        this.gate, String(report.appExecuted));
    } catch (error) {
      this.status = 'Check failed';
      this.details = `Check failed: ${String(error)}`;
      this.appendLog('system', `Execution error: ${String(error)}`);
      hilog.error(0x484d, 'Harmonios', 'Execution failed: %{public}s', String(error));
    } finally {
      this.busy = false;
    }
  }

  // --- Top Navigation Header (ArkUI Standard Style) ---
  @Builder
  private topHeader(title: string, subtitle?: string) {
    Row() {
      Column({ space: 3 }) {
        Text(title)
          .fontSize(22)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
        if (subtitle) {
          Text(subtitle)
            .fontSize(12)
            .fontColor($r('app.color.text_secondary'))
        }
      }
      .alignItems(HorizontalAlign.Start)

      Blank()

      if (this.busy) {
        Row({ space: 6 }) {
          LoadingProgress()
            .width(16)
            .height(16)
            .color($r('sys.color.ohos_id_color_emphasize'))
          Text('Probing')
            .fontSize(12)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('sys.color.ohos_id_color_emphasize'))
        }
        .padding({ left: 10, right: 12, top: 5, bottom: 5 })
        .backgroundColor($r('sys.color.ohos_id_color_component_normal'))
        .borderRadius(14)
      }
    }
    .width('100%')
    .height(56)
    .padding({ left: 16, right: 16 })
  }

  private openInstallerApp(): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const want: Want = {
        bundleName: 'fun.oboard.harmonios.installer',
        abilityName: 'InstallerAbility'
      };
      context.startAbility(want).catch((err: BusinessError) => {
        hilog.warn(0x484d, 'Harmonios', 'openInstallerApp failed: %{public}s', err.message);
        this.getUIContext().getPromptAction().showToast({
          message: '请先安装「果易通安装器」',
          duration: 2200
        });
      });
    } catch (err) {
      hilog.warn(0x484d, 'Harmonios', 'openInstallerApp error: %{public}s', String(err));
    }
  }

  private requestUninstallViaInstaller(app: AppItem): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const want: Want = {
        bundleName: 'fun.oboard.harmonios.installer',
        abilityName: 'InstallerAbility',
        parameters: {
          'cliAction': 'uninstall',
          'uninstallModule': app.moduleName,
          'uninstallAppName': app.name
        }
      };
      context.startAbility(want).catch((err: BusinessError) => {
        hilog.warn(0x484d, 'Harmonios', 'requestUninstallViaInstaller failed: %{public}s', err.message);
        this.getUIContext().getPromptAction().showToast({
          message: '请先安装「果易通安装器」以卸载应用',
          duration: 2400
        });
      });
    } catch (err) {
      hilog.warn(0x484d, 'Harmonios', 'requestUninstallViaInstaller error: %{public}s', String(err));
    }
  }

  private confirmUninstallApp(app: AppItem): void {
    this.getUIContext().showAlertDialog({
      title: `卸载「${app.name}」`,
      message: `确定要卸载 ${app.name} (${app.bundleId}) 吗？`,
      autoCancel: true,
      alignment: DialogAlignment.Center,
      primaryButton: {
        value: '取消',
        action: () => {}
      },
      secondaryButton: {
        value: '卸载',
        fontColor: '#E53935',
        action: () => {
          this.requestUninstallViaInstaller(app);
        }
      }
    });
  }

  @Builder
  private appActionMenu(app: AppItem) {
    Menu() {
      MenuItem({
        symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.play_circle'))
          .fontSize(18)
          .fontColor([$r('app.color.text_primary')]),
        content: '独立模式打开'
      })
        .enabled(app.isRunnable)
        .onClick(() => {
          if (app.isRunnable) {
            this.openInstalledApp(app);
          }
        })

      MenuItem({
        symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.rectangle_portrait_rotate'))
          .fontSize(18)
          .fontColor([$r('app.color.text_primary')]),
        content: '在模拟器中打开'
      })
        .enabled(app.isRunnable && this.isSimulatorReady())
        .onClick(() => {
          if (app.isRunnable) {
            this.enterSimulator(app.bundleId);
          }
        })

      MenuItem({
        symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.house'))
          .fontSize(18)
          .fontColor([$r('app.color.text_primary')]),
        content: '添加到桌面'
      })
        .enabled(app.isRunnable && this.shortcutBusyId.length === 0)
        .onClick(() => {
          this.addAppToHomeScreen(app);
        })

      MenuItem({
        symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.trash'))
          .fontSize(18)
          .fontColor(['#E53935']),
        content: '卸载'
      })
        .contentFontColor('#E53935')
        .onClick(() => {
          this.confirmUninstallApp(app);
        })
    }
  }

  // --- Tab 0: Applications (Harmonios Launcher Catalog & Runner) ---
  @Builder
  private applicationsCatalogView() {
    Column() {
      Row() {
        Column({ space: 4 }) {
          Text($r('app.string.app_name'))
            .fontSize(26)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('app.color.text_primary'))
          Text(this.visibleStandaloneApps().length > 0
            ? `独立应用模式 · 已安装 ${this.visibleStandaloneApps().length} 个应用`
            : '支持完整模拟器与独立单应用双模式运行')
            .fontSize(13)
            .fontWeight(FontWeight.Normal)
            .fontColor($r('app.color.text_secondary'))
        }
        .alignItems(HorizontalAlign.Start)

        Blank()
      }
      .width('100%')
      .padding({ left: 20, right: 20, top: 14, bottom: 10 })

      // Dedicated Full-System Single-XComponent iOS Simulator Mode Card
      Row({ space: 14 }) {
        Column() {
          SymbolGlyph($r('sys.symbol.square_grid_2x2'))
            .fontSize(24)
            .fontColor(['#FFFFFF'])
        }
        .width(48)
        .height(48)
        .borderRadius(14)
        .justifyContent(FlexAlign.Center)
        .alignItems(HorizontalAlign.Center)
        .linearGradient({
          angle: 135,
          colors: [['#0A84FF', 0.0], ['#5E5CE6', 1.0]]
        })

        Column({ space: 3 }) {
          Text('进入 iOS 模拟器')
            .fontSize(16.5)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('app.color.text_primary'))
          Text(this.isSimulatorReady()
            ? '单画面完整渲染 iOS 桌面与应用切换'
            : '需先在安装器部署模拟器系统桌面组件')
            .fontSize(12)
            .fontColor($r('app.color.text_secondary'))
            .maxLines(1)
            .textOverflow({ overflow: TextOverflow.Ellipsis })
        }
        .alignItems(HorizontalAlign.Start)
        .layoutWeight(1)

        Button({ type: ButtonType.Capsule, stateEffect: true }) {
          Row({ space: 4 }) {
            Text(this.isSimulatorReady() ? '启动' : '去配置')
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor('#FFFFFF')
            SymbolGlyph($r('sys.symbol.chevron_right'))
              .fontSize(12)
              .fontColor(['#FFFFFF'])
          }
          .padding({ left: 13, right: 11, top: 7, bottom: 7 })
        }
        .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
        .onClick(() => this.enterSimulator())
      }
      .width('auto')
      .alignItems(VerticalAlign.Center)
      .padding({ left: 14, right: 14, top: 13, bottom: 13 })
      .margin({ left: 16, right: 16, bottom: 8 })
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(18)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      if (SHOW_INSTALL_IPA_ENTRY) {
        Button({ type: ButtonType.Normal, stateEffect: true }) {
          Row({ space: 8 }) {
            SymbolGlyph($r('sys.symbol.plus'))
              .fontSize(16)
              .fontColor([$r('sys.color.ohos_id_color_text_primary_contrary')])
            Text('安装应用')
              .fontSize(15)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('sys.color.ohos_id_color_text_primary_contrary'))
          }
        }
        .width('100%')
        .height(44)
        .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
        .borderRadius(14)
        .margin({ left: 16, right: 16, top: 8 })
        .onClick(() => this.inspectSelectedIpa())
      }

      if (this.visibleStandaloneApps().length === 0) {
        Column({ space: 14 }) {
          SymbolGlyph($r('sys.symbol.square_grid_2x2'))
            .fontSize(42)
            .fontColor([$r('app.color.text_tertiary')])
          Text('暂无已安装的应用')
            .fontSize(17)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_primary'))
          Text('前往「果易通安装器」选择 .ipa、.tipa、.deb 或 .app 安装包，安装后将显示在这里。')
            .fontSize(13)
            .lineHeight(20)
            .textAlign(TextAlign.Center)
            .fontColor($r('app.color.text_secondary'))
            .padding({ left: 12, right: 12 })
          Button('打开果易通安装器')
            .height(40)
            .borderRadius(20)
            .fontSize(14)
            .fontWeight(FontWeight.Medium)
            .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
            .padding({ left: 24, right: 24 })
            .margin({ top: 4 })
            .onClick(() => this.openInstallerApp())
        }
        .width('100%')
        .padding({ left: 24, right: 24, top: 40, bottom: 40 })
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(20)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
        .margin({ left: 16, right: 16, top: 12 })
      } else {
        List({ space: 12, scroller: this.appsListScroller }) {
          ForEach(this.visibleStandaloneApps(), (app: AppItem) => {
            ListItem() {
              Row({ space: 10 }) {
                Row({ space: 12 }) {
                  Image(app.icon)
                    .alt($r('app.media.startIcon'))
                    .width(52)
                    .height(52)
                    .borderRadius(13)
                    .objectFit(ImageFit.Cover)
                    .shadow({ radius: 6, color: '#14000000', offsetY: 2 })

                  Column({ space: 4 }) {
                    Row({ space: 6 }) {
                      Text(app.name)
                        .fontSize(16)
                        .fontWeight(FontWeight.Medium)
                        .fontColor($r('app.color.text_primary'))
                        .maxLines(1)
                        .textOverflow({ overflow: TextOverflow.Ellipsis })
                        .layoutWeight(1)

                      Text(app.version.startsWith('v') ? app.version : `v${app.version}`)
                        .fontSize(11)
                        .fontFamily('monospace')
                        .fontColor($r('app.color.text_secondary'))
                        .padding({ left: 6, right: 6, top: 2, bottom: 2 })
                        .backgroundColor($r('app.color.inset_background'))
                        .borderRadius(6)
                        .flexShrink(0)
                    }
                    .width('100%')
                    .alignItems(VerticalAlign.Center)

                    Text(app.subtitle)
                      .fontSize(12)
                      .lineHeight(16)
                      .fontColor($r('app.color.text_secondary'))
                      .maxLines(1)
                      .wordBreak(WordBreak.BREAK_ALL)
                      .textOverflow({ overflow: TextOverflow.Ellipsis })
                      .width('100%')
                  }
                  .alignItems(HorizontalAlign.Start)
                  .layoutWeight(1)
                }
                .layoutWeight(1)
                .alignItems(VerticalAlign.Center)
                .onClick(() => {
                  if (app.isRunnable) {
                    this.openInstalledApp(app);
                  }
                })

                Button({ type: ButtonType.Circle, stateEffect: true }) {
                  if (this.shortcutBusyId === app.id) {
                    LoadingProgress()
                      .width(16)
                      .height(16)
                      .color($r('sys.color.ohos_id_color_emphasize'))
                  } else {
                    SymbolGlyph($r('sys.symbol.dot_grid_1x2'))
                      .fontSize(18)
                      .fontColor([$r('app.color.text_secondary')])
                  }
                }
                .width(34)
                .height(34)
                .backgroundColor($r('app.color.inset_background'))
                .accessibilityText(`${app.name} 更多操作`)
                .bindMenu(this.appActionMenu(app))
              }
              .width('100%')
              .alignItems(VerticalAlign.Center)
              .padding({ left: 14, right: 12, top: 12, bottom: 12 })
              .backgroundColor($r('app.color.card_background'))
              .borderRadius(16)
              .border({ width: 0.5, color: $r('app.color.border_subtle') })
            }
          }, (app: AppItem) => app.id)
        }
        .width('100%')
        .layoutWeight(1)
        .padding({ left: 16, right: 16, top: 6 })
        .contentEndOffset(this.floatingTabBarContentInset())
        .scrollBar(BarState.Off)
      }
    }
    .width('100%')
    .height('100%')
    .padding({ top: this.safeTop, left: this.safeLeft, right: this.safeRight })
  }

  @Builder
  private runningAppView() {
    Column() {
      // Top Navigation with Back Button
      Row() {
        Button({ type: ButtonType.Normal, stateEffect: true }) {
          Row({ space: 4 }) {
            SymbolGlyph($r('sys.symbol.chevron_left'))
              .fontSize(18)
              .fontColor([$r('sys.color.ohos_id_color_emphasize')])
            Text($r('app.string.app_name'))
              .fontSize(16)
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
          }
        }
        .backgroundColor(Color.Transparent)
        .onClick(() => {
          this.activeAppRunning = false;
        })

        Blank()

        Text(this.name)
          .fontSize(17)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))

        Blank()

        Row({ space: 4 }) {
          SymbolGlyph($r('sys.symbol.checkmark_circle_fill'))
            .fontSize(14)
            .fontColor(['#34C759'])
          Text('Running')
            .fontSize(12)
            .fontColor('#34C759')
        }
        .padding({ left: 8, right: 10, top: 4, bottom: 4 })
        .backgroundColor('#1534C759')
        .borderRadius(12)
      }
      .width('100%')
      .height(56)
      .padding({ left: 16, right: 16 })

      // CoreAnimation XComponent Surface
      Stack({ alignContent: Alignment.Center }) {
        XComponent({
          type: XComponentType.SURFACE,
          controller: this.renderController
        })
          .width('100%')
          .aspectRatio(9 / 16)
          .backgroundColor('#0A0E11')
          .onLoad(() => this.attachRenderSurface())
          .onDestroy(() => this.detachRenderSurface())

        if (!this.rendererStatus.includes('Connected')) {
          Column({ space: 10 }) {
            LoadingProgress()
              .width(28)
              .height(28)
              .color($r('sys.color.ohos_id_color_emphasize'))
            Text('Waiting for CoreAnimation frame buffer mount...')
              .fontSize(12)
              .fontColor($r('app.color.text_secondary'))
          }
        }
      }
      .width('100%')
      .borderRadius(14)
      .clip(true)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })
      .layoutWeight(1)
      .margin({ left: 16, right: 16, bottom: 16 })
    }
    .width('100%')
    .height('100%')
    .padding({ top: this.safeTop, left: this.safeLeft, right: this.safeRight })
  }

  @Builder
  private appsTab() {
    if (this.activeAppRunning) {
      this.runningAppView();
    } else {
      this.applicationsCatalogView();
    }
  }

  // --- Tab 1: Logs (Dark Terminal Console) ---
  @Builder
  private consoleTab() {
    Column() {
      this.topHeader('Logs', 'Darwin Compatibility Layer & Guest Console')

      // Filter Segmented Controls
      Row({ space: 8 }) {
        Button({ type: ButtonType.Capsule }) {
          Row({ space: 4 }) {
            Text('All Logs')
              .fontSize(12)
              .fontWeight(this.logFilter === 'all' ? FontWeight.Medium : FontWeight.Normal)
              .fontColor(this.logFilter === 'all' ? $r('sys.color.ohos_id_color_text_primary_contrary') : $r('app.color.text_secondary'))
          }
          .padding({ left: 12, right: 12, top: 6, bottom: 6 })
        }
        .backgroundColor(this.logFilter === 'all' ? $r('sys.color.ohos_id_color_emphasize') : $r('app.color.inset_background'))
        .onClick(() => this.logFilter = 'all')

        Button({ type: ButtonType.Capsule }) {
          Row({ space: 4 }) {
            Text('Guest Console')
              .fontSize(12)
              .fontWeight(this.logFilter === 'guest' ? FontWeight.Medium : FontWeight.Normal)
              .fontColor(this.logFilter === 'guest' ? $r('sys.color.ohos_id_color_text_primary_contrary') : $r('app.color.text_secondary'))
          }
          .padding({ left: 12, right: 12, top: 6, bottom: 6 })
        }
        .backgroundColor(this.logFilter === 'guest' ? $r('sys.color.ohos_id_color_emphasize') : $r('app.color.inset_background'))
        .onClick(() => this.logFilter = 'guest')

        Button({ type: ButtonType.Capsule }) {
          Row({ space: 4 }) {
            Text('System Logs')
              .fontSize(12)
              .fontWeight(this.logFilter === 'system' ? FontWeight.Medium : FontWeight.Normal)
              .fontColor(this.logFilter === 'system' ? $r('sys.color.ohos_id_color_text_primary_contrary') : $r('app.color.text_secondary'))
          }
          .padding({ left: 12, right: 12, top: 6, bottom: 6 })
        }
        .backgroundColor(this.logFilter === 'system' ? $r('sys.color.ohos_id_color_emphasize') : $r('app.color.inset_background'))
        .onClick(() => this.logFilter = 'system')
      }
      .width('100%')
      .padding({ left: 16, right: 16, top: 4, bottom: 8 })

      // Terminal Console Window
      Column() {
        // Terminal Window Header Bar
        Row({ space: 6 }) {
          Circle({ width: 8, height: 8 }).fill('#FF5F56')
          Circle({ width: 8, height: 8 }).fill('#FFBD2E')
          Circle({ width: 8, height: 8 }).fill('#27C93F')
          Blank()
          Text('bash - Harmonios Guest TTY')
            .fontSize(10)
            .fontFamily('monospace')
            .fontColor('#73858D')
          Blank()
        }
        .width('100%')
        .padding({ left: 12, right: 12, top: 8, bottom: 8 })
        .backgroundColor('#151B1E')
        .border({ width: { bottom: 0.5 }, color: '#24333B' })

        Scroll() {
          Column({ space: 4 }) {
            if (this.logFilter === 'all' || this.logFilter === 'system') {
              ForEach(this.systemLogs, (log: string) => {
                Text(log)
                  .fontSize(11)
                  .fontFamily('monospace')
                  .fontColor('#74DCC7')
                  .width('100%')
                  .copyOption(CopyOptions.InApp)
              })
            }
            if (this.logFilter === 'all' || this.logFilter === 'guest') {
              ForEach(this.guestLogs, (log: string) => {
                Text(`[Guest] ${log}`)
                  .fontSize(11)
                  .fontFamily('monospace')
                  .fontColor('#F2C47C')
                  .width('100%')
                  .copyOption(CopyOptions.InApp)
              })
            }
            if (this.systemLogs.length === 0 && this.guestLogs.length === 0) {
              Text('No log output yet, tap the button below to execute')
                .fontSize(12)
                .fontColor('#60747D')
                .margin({ top: 32 })
            }
          }
          .padding(12)
          .alignItems(HorizontalAlign.Start)
        }
        .width('100%')
        .layoutWeight(1)
        .scrollBar(BarState.Auto)
      }
      .width('92%')
      .layoutWeight(1)
      .backgroundColor('#10191E')
      .borderRadius(14)
      .clip(true)
      .border({ width: 0.5, color: '#30434C' })
      .shadow({ radius: 10, color: '#20000000', offsetY: 4 })
      .margin({ bottom: 12 })

      // Terminal Bottom Action Buttons
      Row({ space: 12 }) {
        Button({ type: ButtonType.Normal }) {
          Row({ space: 6 }) {
            SymbolGlyph($r('sys.symbol.trash'))
              .fontSize(14)
              .fontColor([$r('app.color.text_secondary')])
            Text('Clear Logs')
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('app.color.text_primary'))
          }
          .padding({ top: 9, bottom: 9 })
          .justifyContent(FlexAlign.Center)
          .width('100%')
        }
        .layoutWeight(1)
        .borderRadius(12)
        .backgroundColor($r('app.color.inset_background'))
        .onClick(() => {
          this.systemLogs = [];
          this.guestLogs = [];
        })

        Button({ type: ButtonType.Normal }) {
          Row({ space: 6 }) {
            SymbolGlyph($r('sys.symbol.arrow_clockwise'))
              .fontSize(14)
              .fontColor([$r('sys.color.ohos_id_color_text_primary_contrary')])
            Text('Re-probe')
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('sys.color.ohos_id_color_text_primary_contrary'))
          }
          .padding({ top: 9, bottom: 9 })
          .justifyContent(FlexAlign.Center)
          .width('100%')
        }
        .layoutWeight(1)
        .borderRadius(12)
        .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
        .enabled(!this.busy)
        .onClick(() => this.run())
      }
      .width('100%')
      .padding({ left: 16, right: 16, bottom: this.floatingTabBarContentInset() })
    }
    .width('100%')
    .height('100%')
    .padding({ top: this.safeTop, left: this.safeLeft, right: this.safeRight })
  }

  // --- Tab 2: Settings (Clean Grouped List Style) ---
  @Builder
  private settingsTab() {
    Column() {
      Row() {
        Text('设置')
          .fontSize(26)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
        Blank()
      }
      .width('100%')
      .padding({ left: 20, right: 20, top: 14, bottom: 10 })

      List({ space: 18, scroller: this.settingsListScroller }) {
        // Group 0: Appearance & Rendering
        ListItem() {
          Column({ space: 8 }) {
            Text('显示与外观')
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('app.color.text_secondary'))
              .margin({ left: 4 })

            Row({ space: 12 }) {
              Column({ space: 4 }) {
                Text('液态玻璃 (Liquid Glass)')
                  .fontSize(15)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.text_primary'))
                Text('启用 iOS 液态玻璃材质效果，关闭则使用经典样式，下次打开应用时生效。')
                  .fontSize(12.5)
                  .lineHeight(18)
                  .fontColor($r('app.color.text_secondary'))
              }
              .alignItems(HorizontalAlign.Start)
              .layoutWeight(1)

              Toggle({ type: ToggleType.Switch, isOn: this.liquidGlassEnabled })
                .selectedColor('#34C759')
                .switchPointColor('#FFFFFF')
                .onChange((enabled: boolean) => {
                  this.onLiquidGlassToggle(enabled);
                })
            }
            .width('100%')
            .alignItems(VerticalAlign.Center)
            .padding(16)
            .backgroundColor($r('app.color.card_background'))
            .borderRadius(16)
            .border({ width: 0.5, color: $r('app.color.border_subtle') })
          }
          .alignItems(HorizontalAlign.Start)
          .width('100%')
        }

        // Group 1: Installer shortcut
        ListItem() {
          Column({ space: 8 }) {
            Text('应用管理')
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('app.color.text_secondary'))
              .margin({ left: 4 })

            Row() {
              Column({ space: 3 }) {
                Text('果易通安装器')
                  .fontSize(15)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.text_primary'))
                Text('导入固件、安装或卸载 iOS 应用')
                  .fontSize(12)
                  .fontColor($r('app.color.text_secondary'))
              }
              .alignItems(HorizontalAlign.Start)
              Blank()
              SymbolGlyph($r('sys.symbol.chevron_right'))
                .fontSize(14)
                .fontColor([$r('app.color.text_tertiary')])
            }
            .width('100%')
            .padding(16)
            .backgroundColor($r('app.color.card_background'))
            .borderRadius(16)
            .border({ width: 0.5, color: $r('app.color.border_subtle') })
            .onClick(() => this.openInstallerApp())
          }
          .alignItems(HorizontalAlign.Start)
          .width('100%')
        }

        // Group 2: About
        ListItem() {
          Column({ space: 8 }) {
            Text('关于')
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('app.color.text_secondary'))
              .margin({ left: 4 })

            Column() {
              Row() {
                Text('版本')
                  .fontSize(15)
                  .fontColor($r('app.color.text_primary'))
                Blank()
                Text(this.appVersionCode > 0 ? `${this.appVersionText} (${this.appVersionCode})` : this.appVersionText)
                  .fontSize(14)
                  .fontColor($r('app.color.text_secondary'))
              }
              .width('100%')
              .padding({ top: 14, bottom: 14 })

              Divider().color($r('app.color.border_subtle'))

              Row() {
                Text('versionCode')
                  .fontSize(15)
                  .fontColor($r('app.color.text_primary'))
                Blank()
                Text(this.appVersionCode > 0 ? `${this.appVersionCode}` : '-')
                  .fontSize(14)
                  .fontFamily('monospace')
                  .fontColor($r('app.color.text_secondary'))
              }
              .width('100%')
              .padding({ top: 14, bottom: 14 })

              Divider().color($r('app.color.border_subtle'))

              Row() {
                Text('GitHub')
                  .fontSize(15)
                  .fontColor($r('app.color.text_primary'))
                Blank()
                Row({ space: 4 }) {
                  Text('@oboard')
                    .fontSize(14)
                    .fontWeight(FontWeight.Medium)
                    .fontColor($r('sys.color.ohos_id_color_emphasize'))
                  SymbolGlyph($r('sys.symbol.chevron_right'))
                    .fontSize(12)
                    .fontColor([$r('app.color.text_tertiary')])
                }
              }
              .width('100%')
              .padding({ top: 14, bottom: 14 })
              .onClick(() => this.openExternalUrl('https://github.com/oboard'))
            }
            .width('100%')
            .padding({ left: 16, right: 16, top: 2, bottom: 2 })
            .backgroundColor($r('app.color.card_background'))
            .borderRadius(16)
            .border({ width: 0.5, color: $r('app.color.border_subtle') })
          }
          .alignItems(HorizontalAlign.Start)
          .width('100%')
        }
      }
      .width('100%')
      .layoutWeight(1)
      .padding({ left: 16, right: 16, top: 4 })
      .contentEndOffset(this.floatingTabBarContentInset())
      .scrollBar(BarState.Off)
    }
    .width('100%')
    .height('100%')
    .padding({ top: this.safeTop, left: this.safeLeft, right: this.safeRight })
  }

  private openExternalUrl(url: string): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const want: Want = {
        action: 'ohos.want.action.viewData',
        entities: ['entity.system.browsable'],
        uri: url
      };
      context.startAbility(want).catch((err: Error) => {
        hilog.error(0x484d, 'Harmonios', 'openExternalUrl failed: %{public}s', err.message);
      });
    } catch (err) {
      hilog.error(0x484d, 'Harmonios', 'openExternalUrl error: %{public}s', String(err));
    }
  }

  private floatingTabBarBottomMargin(): number {
    // API 26 uses 28vp by default. Keep that spacing, while also clearing
    // larger system navigation areas on devices without a gesture indicator.
    return Math.max(TAB_BAR_MIN_BOTTOM_MARGIN, this.safeBottom + TAB_BAR_NAVIGATION_GAP);
  }

  private floatingTabBarContentInset(): number {
    // barOverlap lets the list reach the physical bottom; this inset keeps its
    // final content above the floating bar after scrolling all the way down.
    return this.floatingTabBarBottomMargin() + TAB_BAR_HEIGHT + TAB_BAR_CONTENT_GAP;
  }

  private bottomTabBar(normalSymbol: Resource, selectedSymbol: Resource, title: string): BottomTabBarStyle {
    const normal = new SymbolGlyphModifier(normalSymbol);
    normal.fontColor([$r('sys.color.ohos_id_color_bottom_tab_icon_off')]);
    const selected = new SymbolGlyphModifier(selectedSymbol);
    selected.fontColor([$r('sys.color.ohos_id_color_activated')]);
    return new BottomTabBarStyle({ normal: normal, selected: selected }, title)
      .labelStyle({
        selectedColor: $r('sys.color.ohos_id_color_bottom_tab_text_on'),
        unselectedColor: $r('sys.color.ohos_id_color_bottom_tab_text_off')
      });
  }

  build() {
    Navigation() {
      Tabs({
        barPosition: BarPosition.End,
        index: this.currentTabIndex,
        controller: this.tabsController
      }) {
        TabContent() {
          this.appsTab()
        }
        .tabBar(this.bottomTabBar($r('sys.symbol.house'), $r('sys.symbol.house_fill'), '应用'))

        TabContent() {
          this.settingsTab()
        }
        .tabBar(this.bottomTabBar($r('sys.symbol.gearshape'), $r('sys.symbol.gearshape_fill'), '设置'))
      }
      .vertical(false)
      .barMode(BarMode.Fixed)
      .barHeight(TAB_BAR_HEIGHT)
      .barOverlap(true)
      .barFloatingStyle({
        barBottomMargin: this.floatingTabBarBottomMargin(),
        systemMaterial: new uiMaterial.ImmersiveMaterial({
          style: uiMaterial.ImmersiveStyle.ULTRA_THIN,
          applyShadow: true,
          interactive: true
        })
      })
      .scrollable(false)
      .width('100%')
      .height('100%')
      .onChange((index: number) => {
        this.currentTabIndex = index;
      })
      .onTabBarClick((index: number) => {
        if (index !== this.currentTabIndex) {
          return;
        }
        if (index === 0 && !this.activeAppRunning) {
          this.appsListScroller.scrollEdge(Edge.Top);
        } else if (index === 1) {
          this.settingsListScroller.scrollEdge(Edge.Top);
        }
      })
    }
    .titleMode(NavigationTitleMode.Mini)
    .hideTitleBar(true)
    .hideBackButton(true)
    .width('100%')
    .height('100%')
    .backgroundColor($r('app.color.page_background'))
    .bindSheet(this.ipaInspectionVisible, this.ipaInspectionSheet(), {
      height: SheetSize.MEDIUM,
      showClose: !this.ipaInspectionBusy,
      onWillDismiss: (action: DismissSheetAction) => {
        if (!this.ipaInspectionBusy) action.dismiss();
      }
    })
  }
}
