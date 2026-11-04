import { common, Want } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { util } from '@kit.ArkTS';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { uiMaterial } from '@kit.ArkUI';
import { loadRuntime, RuntimeExports } from 'libhm_load_probe.so';
import { cacheLibraryName } from 'ioscache';

class GuestSurfaceController extends XComponentController {
  private resized: () => void;

  constructor(resized: () => void) {
    super();
    this.resized = resized;
  }

  onSurfaceChanged(_surfaceId: string, _rect: SurfaceRect): void {
    this.resized();
  }
}

interface TargetManifest {
  name: string;
  bundleId: string;
  minimumOS: string;
  sha256: string;
  executable: string;
  bundleDirectory: string;
  bundleFiles: string[];
}

interface SysrootManifest {
  files: string[];
}

interface CompatReport {
  appExecuted?: boolean;
}

interface FrameRecord {
  source: string;
  nonBlackPixels: number;
  nonTransparentPixels: number;
}

interface FrameDiagnostics {
  totalFrames?: number;
  recentFrames?: FrameRecord[];
}

@Entry
@Component
struct AppRunner {
  @StorageLink('currentAppWant') @Watch('targetAppChanged') currentWant: Want = {};
  @State appName: string = 'Harmonios';
  @State bundleId: string = 'devplaceholder.HDPAWPTN.SwiftUIHelloWorld';
  @State rendererStatus: string = 'Connecting';
  @State isRunning: boolean = true;
  @State frameVisible: boolean = false;

  @StorageLink('safeTop') @Watch('safeAreaChanged') safeTop: number = 0;
  @StorageLink('safeBottom') @Watch('safeAreaChanged') safeBottom: number = 0;
  @StorageLink('safeLeft') @Watch('safeAreaChanged') safeLeft: number = 0;
  @StorageLink('safeRight') @Watch('safeAreaChanged') safeRight: number = 0;

  private renderController: GuestSurfaceController = new GuestSurfaceController(() => this.attachRenderSurface());
  private surfaceReady: boolean = false;
  private surfaceId: string = '';
  private surfaceWidth: number = 0;
  private surfaceHeight: number = 0;
  private runtime?: RuntimeExports;
  private safeAreaChanged(): void {
    this.runtime?.setGuestSafeArea(this.safeTop, this.safeLeft, this.safeBottom, this.safeRight);
  }
  private launchStarted: boolean = false;
  private restartGeneration: number = 0;
  private framePolling: boolean = false;

  private targetAppChanged(): void {
    const parameters = this.currentWant?.parameters;
    const nextName = parameters?.appName ? String(parameters.appName) : this.appName;
    const nextBundle = parameters?.bundleId ? String(parameters.bundleId) : this.bundleId;
    this.appName = nextName;
    this.bundleId = nextBundle;
    const generation = ++this.restartGeneration;
    hilog.info(0x484d, 'AppRunner', 'Target launch requested for %{public}s (%{public}s); restarting guest',
      this.appName, this.bundleId);
    if (!this.launchStarted) return;
    this.launchStarted = false;
    this.rendererStatus = 'Restarting';
    this.ensureRuntime().cancelDiagnostics();
    setTimeout(() => {
      if (generation !== this.restartGeneration || this.launchStarted) return;
      this.launchStarted = true;
      this.runApp();
    }, 100);
  }

  private ensureRuntime(): RuntimeExports {
    if (!this.runtime) {
      this.runtime = loadRuntime(cacheLibraryName);
    }
    return this.runtime;
  }

  aboutToAppear(): void {
    if (this.currentWant?.parameters?.appName) {
      this.appName = String(this.currentWant.parameters.appName);
    }
    if (this.currentWant?.parameters?.bundleId) {
      this.bundleId = String(this.currentWant.parameters.bundleId);
    }
    hilog.info(0x484d, 'AppRunner', 'Launching %{public}s (%{public}s)', this.appName, this.bundleId);
    hilog.info(0x484d, 'AppRunner', 'Vulkan preflight: %{public}s', this.ensureRuntime().vulkanPreflight());
    hilog.info(0x484d, 'AppRunner', 'Metal render probe: %{public}s', this.ensureRuntime().metalRenderProbe());
  }

  private async watchFrames(): Promise<void> {
    if (this.framePolling) return;
    this.framePolling = true;
    const runtime = this.ensureRuntime();
    let lastFrameCount = 0;
    try {
      for (let attempt = 0; attempt < 480; ++attempt) {
        await new Promise<void>((resolve) => setTimeout(() => resolve(), 50));
        try {
          const diagnostics = JSON.parse(runtime.getFrameDiagnostics()) as FrameDiagnostics;
          const currentCount = diagnostics.totalFrames ?? diagnostics.recentFrames?.length ?? 0;
          if (currentCount > lastFrameCount) {
            lastFrameCount = currentCount;
            const validFrame = diagnostics.recentFrames?.some((frame) =>
              frame.nonBlackPixels > 0 && frame.nonTransparentPixels > 0 &&
              (frame.source === 'apple-transaction' || frame.source === 'guest-layer-snapshot')) ?? false;
            if (validFrame) {
              this.frameVisible = true;
              this.rendererStatus = `Guest frame ${currentCount}`;
              hilog.info(0x484d, 'AppRunner', 'First valid guest frame visible for %{public}s (frame %{public}d)', this.bundleId, currentCount);
            }
          }
        } catch (_) {}
      }
    } finally {
      this.framePolling = false;
    }
  }

  private async runApp(): Promise<void> {
    this.frameVisible = false;
    this.rendererStatus = 'Starting guest';
    this.watchFrames();
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const directory = `${context.filesDir}/probes`;
      let manifest: TargetManifest | undefined = undefined;
      let packagedTarget = false;

      const packagedManifestBytes = await context.resourceManager.getRawFileContent('target/manifest.json');
      const packagedManifest = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(packagedManifestBytes.buffer.slice(packagedManifestBytes.byteOffset,
          packagedManifestBytes.byteOffset + packagedManifestBytes.byteLength))
      )) as TargetManifest;

      // An explicit CLI selection wins over remembered guest-only installs.
      const explicitlySelected = this.currentWant?.parameters?.bundleId ? String(this.currentWant.parameters.bundleId) : '';
      if (explicitlySelected === packagedManifest.bundleId) {
        manifest = packagedManifest;
        packagedTarget = true;
      }
      const appsDir = `${context.filesDir}/apps`;
      if (!manifest && !explicitlySelected && fs.accessSync(appsDir)) {
        // Highest priority: the guest-only install marker names exactly one
        // pushed bundle; it wins even among many filesDir/apps entries.
        const markerPath = `${appsDir}/.guest-only-current`;
        if (fs.accessSync(markerPath)) {
          try {
            const marked = fs.readTextSync(markerPath).trim();
            const markedManifestPath = `${appsDir}/${marked}/manifest.json`;
            if (marked && fs.accessSync(markedManifestPath)) {
              manifest = JSON.parse(fs.readTextSync(markedManifestPath)) as TargetManifest;
              if (!manifest.bundleDirectory) {
                manifest.bundleDirectory = marked;
              }
            } else {
              fs.unlinkSync(markerPath);
            }
          } catch (_) {}
        }
      }
      if (!manifest && fs.accessSync(appsDir)) {
        const entries = fs.listFileSync(appsDir);
        let pushedCount = 0;
        let pushedGuest: TargetManifest | undefined = undefined;
        for (const entry of entries) {
          const manifestPath = `${appsDir}/${entry}/manifest.json`;
          if (fs.accessSync(manifestPath)) {
            try {
              const content = fs.readTextSync(manifestPath);
              const extra = JSON.parse(content) as TargetManifest;
              if (!extra.bundleDirectory) {
                extra.bundleDirectory = entry;
              }
              if (extra.bundleId === this.bundleId || entry === `${this.appName}.app` || extra.name === this.appName) {
                manifest = extra;
                break;
              }
              // The packaged target also lands in filesDir on first launch;
              // only bundles that differ from it count as pushed guests.
              if (extra.sha256 !== packagedManifest.sha256) {
                pushedCount += 1;
                pushedGuest = extra;
              }
            } catch (_) {}
          }
        }
        // Bare `aa start` launches carry no Want parameters, so the id match
        // above fails; a single pushed guest (guest-only install) then
        // unambiguously identifies what to run. Zero or many fall through to
        // the packaged target.
        if (!manifest && !explicitlySelected && pushedCount === 1) {
          manifest = pushedGuest;
        }
      }

      // A guest pushed into filesDir/apps (fast guest-only install, see
      // `harmonios install --guest-only`) always wins; only fresh installs
      // with no pushed guest fall back to the packaged target.
      if (!manifest && explicitlySelected && explicitlySelected !== packagedManifest.bundleId) {
        throw new Error(`Selected guest is not installed: ${explicitlySelected}`);
      }
      if (!manifest) {
        manifest = packagedManifest;
        packagedTarget = true;
      }
      const appDirectory = `${context.filesDir}/apps/${manifest.bundleDirectory}`;
      if (packagedTarget) {
        for (const relative of manifest.bundleFiles) {
          if (relative.startsWith('/') || relative.split('/').includes('..')) {
            throw new Error('Target bundle manifest contains an invalid path');
          }
          const path = `${appDirectory}/${relative}`;
          const parent = path.substring(0, path.lastIndexOf('/'));
          if (!fs.accessSync(parent)) {
            fs.mkdirSync(parent, true);
          }
          const bytes = await context.resourceManager.getRawFileContent(`target/bundle/${relative}`);
          const file = fs.openSync(path, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
          } finally {
            fs.closeSync(file);
          }
        }
        const manifestPath = `${appDirectory}/manifest.json`;
        const manifestFile = fs.openSync(manifestPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
        try {
          fs.writeSync(manifestFile.fd, JSON.stringify(manifest));
        } finally {
          fs.closeSync(manifestFile);
        }
      }
      const sysrootDirectory = `${context.filesDir}/sysroot`;
      let packagedSysroot = true;
      let sysrootBytes: Uint8Array | undefined;
      try {
        sysrootBytes = await context.resourceManager.getRawFileContent('sysroot/manifest.json');
      } catch (_) {
        packagedSysroot = false;
      }
      if (packagedSysroot && sysrootBytes) {
        const sysrootManifest = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
          new Uint8Array(sysrootBytes.buffer.slice(sysrootBytes.byteOffset,
            sysrootBytes.byteOffset + sysrootBytes.byteLength))
        )) as SysrootManifest;
        if (!fs.accessSync(sysrootDirectory)) {
          fs.mkdirSync(sysrootDirectory, true);
        }
        for (const relative of sysrootManifest.files) {
          if (relative.startsWith('/') || relative.split('/').includes('..')) {
            throw new Error('Runtime library manifest contains an invalid path');
          }
          const path = `${sysrootDirectory}/${relative}`;
          const parent = path.substring(0, path.lastIndexOf('/'));
          if (!fs.accessSync(parent)) {
            fs.mkdirSync(parent, true);
          }
          const bytes = await context.resourceManager.getRawFileContent(`sysroot/${relative}`);
          const file = fs.openSync(path, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
          } finally {
            fs.closeSync(file);
          }
        }
      } else if (!fs.accessSync(sysrootDirectory)) {
        throw new Error('No packaged or previously staged sysroot is available');
      } else {
        hilog.info(0x484d, 'AppRunner', 'Reusing previously staged sysroot at %{public}s', sysrootDirectory);
      }
      const metalLibraryPath = `${sysrootDirectory}/System/Library/Frameworks/QuartzCore.framework/default.metallib`;
      hilog.info(0x484d, 'AppRunner', 'sysroot=%{public}s default.metallib exists=%{public}d', sysrootDirectory, fs.accessSync(metalLibraryPath) ? 1 : 0);
      hilog.info(0x484d, 'AppRunner', 'Starting iOS Userspace execution for %{public}s (%{public}s)', manifest.name, manifest.bundleId);
      const result = await this.ensureRuntime().runDiagnostics(directory, `${appDirectory}/${manifest.executable}`, sysrootDirectory);
      const preflight = JSON.parse(result.compatReport) as CompatReport;
      preflight.appExecuted = result.runtimeVerification.appExecuted;
      const reportPath = `${context.filesDir}/compat-report.json`;
      const saved = `{"timestamp":${Date.now()},` +
        `"target":${JSON.stringify(manifest)},"targetImage":${JSON.stringify(result.targetImage)},` +
        `"darwinProbe":${JSON.stringify(result.darwinProbe)},"pacProbe":${JSON.stringify(result.pacProbe)},` +
        `"bootStackProbe":${JSON.stringify(result.bootStackProbe)},` +
        `"rebaseProbe":${JSON.stringify(result.rebaseProbe)},` +
        `"dyldBootstrap":${JSON.stringify(result.dyldBootstrap)},` +
        `"runtimeVerification":${JSON.stringify(result.runtimeVerification)},` +
        `"preflight":${JSON.stringify(preflight)},` +
        `"caRendererProbe":${result.caRendererProbe || "{}"},` +
        `"frameDiagnostics":${result.frameDiagnostics || "{}"}}`;
      try {
        const file = fs.openSync(reportPath, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
        fs.writeSync(file.fd, saved);
        fs.closeSync(file);
      } catch (_) {}
      for (let offset = 0; offset < saved.length; offset += 700) {
        hilog.info(0x484d, 'HarmoniosReport', '%{public}d %{public}s', offset, saved.substring(offset, offset + 700));
      }
    } catch (e) {
      hilog.error(0x484d, 'AppRunner', 'runApp error: %{public}s', JSON.stringify(e));
    }
  }

  private attachRenderSurface(): void {
    if (!this.surfaceReady) return;
    try {
      const surfaceId = this.renderController.getXComponentSurfaceId();
      const rect = this.renderController.getXComponentSurfaceRect();
      const width = Math.round(rect.surfaceWidth);
      const height = Math.round(rect.surfaceHeight);
      if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return;
      if (surfaceId === this.surfaceId && width === this.surfaceWidth && height === this.surfaceHeight) return;
      const result = this.ensureRuntime().attachRenderSurface(surfaceId, width, height, this.getUIContext().vp2px(1));
      this.rendererStatus = result.success ? 'Preparing guest' : `Failed: ${result.status}`;
      hilog.info(0x484d, 'AppRunner', 'attachRenderSurface: %{public}s (%{public}d x %{public}d)', result.status, width, height);
      if (result.success) {
        this.surfaceId = surfaceId;
        this.surfaceWidth = width;
        this.surfaceHeight = height;
      }
      if (result.success && !this.launchStarted) {
        this.launchStarted = true;
        this.ensureRuntime().setGuestSafeArea(this.safeTop, this.safeLeft, this.safeBottom, this.safeRight);
        this.runApp();
      }
    } catch (e) {
      this.rendererStatus = `Error: ${String(e)}`;
      hilog.error(0x484d, 'AppRunner', 'attach error: %{public}s', String(e));
    }
  }

  private detachRenderSurface(): void {
    this.surfaceReady = false;
    this.surfaceId = '';
    this.surfaceWidth = 0;
    this.surfaceHeight = 0;
    try {
      this.ensureRuntime().detachRenderSurface();
    } catch (_) {}
  }

  build() {
    Stack({ alignContent: Alignment.Center }) {
      XComponent({
        type: XComponentType.SURFACE,
        controller: this.renderController
      })
        .width('100%')
        .height('100%')
        .onLoad(() => {
          this.surfaceReady = true;
          this.attachRenderSurface();
        })
        .onDestroy(() => this.detachRenderSurface())
        .onTouch((event: TouchEvent) => {
          if (event) {
            const touch = (event.touches && event.touches.length > 0) ? event.touches[0] :
              (event.changedTouches && event.changedTouches.length > 0) ? event.changedTouches[0] : null;
            if (touch) {
              const handled = this.ensureRuntime().dispatchTouchEvent(event.type, touch.x, touch.y);
              hilog.info(0x484d, 'AppRunner', 'onTouch: type=%{public}d x=%{public}s y=%{public}s handled=%{public}d',
                event.type, `${touch.x}`, `${touch.y}`, handled ? 1 : 0);
            }
          }
        })
      if (!this.frameVisible) {
        Column({ space: 14 }) {
          LoadingProgress()
            .width(38)
            .height(38)
            .color($r('sys.color.ohos_id_color_emphasize'))
          Text(`正在启动 ${this.appName}`)
            .fontSize(19)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('sys.color.ohos_id_color_text_primary'))
          Text(this.rendererStatus)
            .fontSize(13)
            .fontColor($r('sys.color.ohos_id_color_text_secondary'))
        }
        .width('100%')
        .height('100%')
        .justifyContent(FlexAlign.Center)
        .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
      }
    }
    .width('100%')
    .height('100%')
    .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
  }
}
