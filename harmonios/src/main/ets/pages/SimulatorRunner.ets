import { common, Want } from '@kit.AbilityKit';
import { webview } from '@kit.ArkWeb';
import { fileIo as fs } from '@kit.CoreFileKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { display, window } from '@kit.ArkUI';
import { vibrator } from '@kit.SensorServiceKit';
import { loadRuntime, RuntimeExports } from 'libhm_load_probe.so';
import { cacheLibraryName } from 'ioscache';
import { HostLocationFix, simulatorHardwareBridge } from '../model/SimulatorHardwareBridge';

const DOMAIN = 0x484d;
const TAG = 'HarmoniosSimulator';

interface ActiveVmRuntimeConfig {
  iosRoot: string;
  iconsDir: string;
  cacheLibPath: string;
  systmModule: string;
}

interface WatchDisplayConfig {
  width: number;
  height: number;
  ppi: number;
  hz: number;
}

interface SimulatorLiveProcess {
  pid: number;
  ppid: number;
  executable: string;
}

interface SimulatorExitInfo {
  pid: number;
  executable: string;
  status: string;
  signal: number;
  syscall: number;
}

interface SimulatorBrightnessPayload {
  brightness: number;
  seq: number;
  landscape?: boolean;
}

interface SimWebViewSnapshot {
  id: number;
  x: number;
  y: number;
  w: number;
  h: number;
  visible: boolean;
  handlers?: string[];
  schemes?: string[];
  userScripts?: string[];
}

interface SimWebViewCommand {
  id: number;
  evalId: number;
  op: string;
  arg1: string;
  arg2: string;
}

interface SimWebViewPollPayload {
  views?: SimWebViewSnapshot[];
  commands?: SimWebViewCommand[];
}

class SimWebViewBridgeProxy {
  private readonly postFn: (name: string, bodyJson: string) => void;

  constructor(postFn: (name: string, bodyJson: string) => void) {
    this.postFn = postFn;
  }

  post(name: string, bodyJson: string): void {
    this.postFn(name, bodyJson);
  }
}

@Observed
class SimWebViewOverlay {
  id: number = 0;
  x: number = 0;
  y: number = 0;
  w: number = 1;
  h: number = 1;
  visible: boolean = false;
  attached: boolean = false;
  hasLoaded: boolean = false;
  handlers: string[] = [];
  userScripts: string[] = [];
  pendingCommands: SimWebViewCommand[] = [];
  controller: webview.WebviewController = new webview.WebviewController();

  constructor(id: number) {
    this.id = id;
  }
}

function buildSimWebKitShim(handlers: string[]): string {
  const namesJson = JSON.stringify(handlers);
  return `(function(){if(!window.webkit)window.webkit={};if(!window.webkit.messageHandlers)window.webkit.messageHandlers={};` +
    `var names=${namesJson};for(var i=0;i<names.length;i++){(function(n){` +
    `window.webkit.messageHandlers[n]={postMessage:function(b){try{var j=(b===undefined)?'null':JSON.stringify(b);` +
    `if(window.__hmBridge&&window.__hmBridge.post){window.__hmBridge.post(n,j);}}catch(e){}}};})(names[i]);}})();`;
}

function injectSimShimIntoHtml(html: string, handlers: string[], userScripts: string[] = []): string {
  let scripts = `<script>${buildSimWebKitShim(handlers)}</script>`;
  for (const s of userScripts) {
    if (s && s.length > 0) {
      scripts += `<script>${s}</script>`;
    }
  }
  const headIdx = html.search(/<head(\s[^>]*)?>/i);
  if (headIdx >= 0) {
    const closeIdx = html.indexOf('>', headIdx);
    if (closeIdx >= 0) {
      return html.slice(0, closeIdx + 1) + scripts + html.slice(closeIdx + 1);
    }
  }
  return scripts + html;
}

@Component
struct SimWebViewItem {
  @ObjectLink item: SimWebViewOverlay;
  onPostEvent: (type: string, webViewId: number, evalId: number, arg1: string, arg2: string, arg3: string, flags: number) => void =
    () => {};
  onExecuteCommand: (item: SimWebViewOverlay, cmd: SimWebViewCommand) => void = () => {};

  private proxy: SimWebViewBridgeProxy = new SimWebViewBridgeProxy((name: string, bodyJson: string) => {
    this.onPostEvent('scriptMessage', this.item.id, 0, name, bodyJson, '', 0);
  });

  private injectShim(): void {
    if (!this.item.attached) return;
    try {
      this.item.controller.runJavaScript(buildSimWebKitShim(this.item.handlers)).catch(() => {});
      for (const s of this.item.userScripts) {
        if (s && s.length > 0) {
          this.item.controller.runJavaScript(s).catch(() => {});
        }
      }
    } catch (_) {}
  }

  private navFlags(): number {
    let flags = 0;
    try {
      if (this.item.controller.accessBackward()) flags |= 2;
      if (this.item.controller.accessForward()) flags |= 4;
    } catch (_) {}
    return flags;
  }

  build() {
    Web({ src: 'about:blank', controller: this.item.controller })
      .javaScriptAccess(true)
      .domStorageAccess(true)
      .fileAccess(true)
      .mixedMode(MixedMode.All)
      .cacheMode(CacheMode.Default)
      .backgroundColor('#FFFFFF')
      .position({ x: this.item.x, y: this.item.y })
      .width(Math.max(1, this.item.w))
      .height(Math.max(1, this.item.h))
      .visibility(this.item.visible ? Visibility.Visible : Visibility.None)
      .hitTestBehavior(this.item.visible ? HitTestMode.Default : HitTestMode.None)
      .onControllerAttached(() => {
        this.item.attached = true;
        try {
          this.item.controller.registerJavaScriptProxy(this.proxy, '__hmBridge', ['post']);
        } catch (_) {}
        const queued = this.item.pendingCommands.splice(0, this.item.pendingCommands.length);
        for (const cmd of queued) {
          this.onExecuteCommand(this.item, cmd);
        }
      })
      .onPageBegin((ev) => {
        const url = ev?.url ?? '';
        this.item.hasLoaded = true;
        this.injectShim();
        this.onPostEvent('navStart', this.item.id, 0, url, '', '', 1 | this.navFlags());
      })
      .onPageEnd((ev) => {
        const url = ev?.url ?? '';
        let title = '';
        try { title = this.item.controller.getTitle() ?? ''; } catch (_) {}
        this.injectShim();
        this.onPostEvent('navFinish', this.item.id, 0, url, title, '', this.navFlags());
      })
      .onTitleReceive((ev) => {
        const title = ev?.title ?? '';
        let url = '';
        try { url = this.item.controller.getUrl() ?? ''; } catch (_) {}
        this.onPostEvent('title', this.item.id, 0, url, title, '', this.navFlags());
      })
      .onErrorReceive((ev) => {
        const url = ev?.request?.getRequestUrl() ?? '';
        const info = ev?.error?.getErrorInfo() ?? 'load failed';
        this.onPostEvent('navFail', this.item.id, 0, url, '', info, this.navFlags());
      })
  }
}

interface SimulatorHwRuntimeExports extends RuntimeExports {
  setIosSimulatorMicPermission?: (granted: boolean) => boolean;
  setIosSimulatorCameraPermission?: (granted: boolean) => boolean;
  setIosSimulatorBluetoothState?: (cbState: number, poweredOn: boolean) => boolean;
  setIosSimulatorWifiReport?: (
    powered: boolean,
    associated: boolean,
    rssi: number,
    frequency: number,
    linkSpeed: number,
    security: number,
    ssid: string,
    bssid: string
  ) => boolean;
  setIosSimulatorWifiScanLines?: (lines: string) => boolean;
  getIosSimulatorWifiScanRequestSeq?: () => number;
  addIosSimulatorBtLeAdv?: (
    addr: string,
    addrType: number,
    connectable: boolean,
    rssi: number,
    data: ArrayBuffer
  ) => boolean;
  addIosSimulatorBtClassicDevice?: (
    addr: string,
    cod: number,
    rssi: number,
    name: string
  ) => boolean;
  getIosSimulatorBtScanWantState?: () => number;
  setIosSimulatorLocation?: (
    lat: number, lon: number, alt: number, accuracy: number, speed: number, course: number,
    timestampMs: number, city: string, state: string, country: string, countryCode: string,
    subLocality: string, street: string, postalCode: string
  ) => boolean;
  getIosSimulatorBrightness?: () => SimulatorBrightnessPayload;
  getIosSimulatorStatus?: () => string;
}

interface SimulatorStatusPayload {
  running?: boolean;
  booting?: boolean;
  unpackingRoot?: boolean;
  unpackBytesDone?: number;
  unpackBytesTotal?: number;
  unpackEntries?: number;
  presentedFrames?: number;
  springBoardReady?: boolean;
  springBoardBootFlags?: number;
  frontSurfaceId?: number;
  frameWidth?: number;
  frameHeight?: number;
  totalSpawns?: number;
  totalExecHandoffs?: number;
  registeredTargets?: number;
  liveProcessCount?: number;
  bootError?: string;
  liveProcesses?: SimulatorLiveProcess[];
  recentExits?: SimulatorExitInfo[];
  displayBrightness?: number;
  displayBrightnessSeq?: number;
  rssMb?: number;
  memAvailMb?: number;
  swapUsedMb?: number;
}

class SimulatorXComponentController extends XComponentController {
  private readonly onChanged: (surfaceId: string, rect: SurfaceRect) => void;

  constructor(onChanged: (surfaceId: string, rect: SurfaceRect) => void) {
    super();
    this.onChanged = onChanged;
  }

  onSurfaceChanged(surfaceId: string, rect: SurfaceRect): void {
    this.onChanged(surfaceId, rect);
  }
}

@Entry({ useSharedStorage: true })
@Component
struct SimulatorRunner {
  @LocalStorageProp('simulatorActive') @Watch('onSimulatorActiveChange') simulatorActive: boolean = true;
  @LocalStorageProp('simulatorWant') simulatorWant: Want | undefined = undefined;
  @LocalStorageProp('simulatorWantSeq') @Watch('onSimulatorWantChange') simulatorWantSeq: number = 0;

  @State firstFramePresented: boolean = false;
  @State bootPhaseText: string = '正在加载系统内核…';
  @State bootDetailText: string = '';
  @State bootErrorText: string = '';
  @State elapsedText: string = '0 ms';
  @State hudText: string = '';
  @State showPerfHud: boolean = true;
  @State webViews: SimWebViewOverlay[] = [];
  @State isWatchMode: boolean = false;
  @State watchModelLabel: string = 'Apple Watch Series 9';
  @State watchBandVisible: boolean = true;
  @State watchBandColorIdx: number = 0;
  @State watchCrownOffset: number = 0;
  @State watchCrownPressed: boolean = false;
  @State watchSideBtnPressed: boolean = false;
  @State watchYaw: number = 0;
  @State watchPitch: number = 0;

  private readonly watchBandColors: string[] = [
    '#20242E', // Midnight
    '#19191B', // Black
    '#21355A', // Navy
    '#2E3B30', // Forest
    '#4A2632', // Plum
    '#E4DDCD', // Starlight
    '#E2632B', // Orange
  ];
  private watchCrownLastY: number = 0;
  private watchCrownDetentBucket: number = 0;
  private watchCrownVelocity: number = 0;
  private watchCrownCoastTimer: number = -1;
  private watchCrownHoldTimer: number = -1;
  private watchCrownTurning: boolean = false;
  private watchCrownHeld: boolean = false;
  private watchCrownDownY: number = 0;
  private watchCrownLastMoveMs: number = 0;
  private watchPoseLastX: number = 0;
  private watchPoseLastY: number = 0;
  private watchBgLastTapMs: number = 0;

  private runtime: RuntimeExports | undefined = undefined;
  private surfaceId: string = '';
  private surfaceWidthPx: number = 1284;
  private surfaceHeightPx: number = 2778;
  private surfaceWidthVp: number = 428;
  private surfaceHeightVp: number = 926;
  private pixelRatio: number = 3.0;
  private displayPpi: number = 458;
  private bootStartedMs: number = 0;
  private statusTimer: number = -1;
  private hwSyncTimer: number = -1;
  private lastWifiScanRequestSeq: number = 0;
  private lastBtScanWantBits: number = 0;
  private lastLandscape: boolean = false;
  private webViewPollTimer: number = -1;
  private simulatorStarted: boolean = false;
  private watchModel: string = '';
  private pendingOpenBundleId: string = '';
  private iosRootDir: string = '';
  private isFirstBoot: boolean = true;
  private bootCompleted: boolean = false;
  private bootWaitStartedMs: number = 0;
  private nextBootPromptAtMs: number = 0;
  private bootSlowDialogOpen: boolean = false;
  private bootSlowDismissed: boolean = false;
  private lastBootPollMs: number = 0;
  private lastBootStage: string = 'launchd';
  private bootPromptCount: number = 0;
  private bootLogPath: string = '';
  private bootLogLines: number = 0;
  private loggedExitKeys: Set<string> = new Set<string>();
  private lastLoggedStage: string = '';
  private lastBootErrorLogged: string = '';
  private deadLaunchdSinceMs: number = 0;
  private deadLaunchdReported: boolean = false;
  private hudPrevFrameCount: number = -1;
  private hudPrevSampleMs: number = 0;

  private scaledRenderWidthPx(widthPx: number): number {
    return this.isWatchMode ? Math.max(1, Math.round(widthPx)) : Math.max(320, Math.round(widthPx * 0.62));
  }

  private scaledRenderHeightPx(heightPx: number): number {
    return this.isWatchMode ? Math.max(1, Math.round(heightPx)) : Math.max(480, Math.round(heightPx * 0.62));
  }

  private scaledRenderPixelRatio(pixelRatio: number): number {
    return this.isWatchMode ? pixelRatio : Math.max(1.25, pixelRatio * 0.62);
  }

  private scaledRenderPpi(ppi: number): number {
    return this.isWatchMode ? Math.max(1, Math.round(ppi)) : Math.max(140, Math.round(ppi * 0.62));
  }

  private readonly xController: SimulatorXComponentController =
    new SimulatorXComponentController((sid: string, rect: SurfaceRect) => {
      this.handleSurfaceChanged(sid, rect);
    });

  aboutToAppear(): void {
    this.bootStartedMs = Date.now();
    this.readHostDisplayMetrics();
    this.detectWatchModeFromActiveVm();
    this.capturePendingOpenAppFromWant();
    this.startBootStatusPoller();
  }

  private detectWatchModeFromActiveVm(): void {
    try {
      const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      const filesDir = ctx?.getApplicationContext()?.filesDir ?? '/data/storage/el2/base/files';
      const activeVmPath = `${filesDir}/active_vm.json`;
      if (fs.accessSync(activeVmPath)) {
        const parsed = JSON.parse(fs.readTextSync(activeVmPath)) as Record<string, Object>;
        if (String(parsed['osType'] ?? '').trim().toLowerCase() === 'watch') {
          this.isWatchMode = true;
        }
      }
      const vmCfg = this.resolveActiveVmConfig(filesDir);
      this.detectWatchModeFromRoot(vmCfg.iosRoot);
    } catch (_) {}
  }

  private resolveWatchDisplayConfig(): WatchDisplayConfig {
    if (this.watchModel === 'Watch7,5') {
      return { width: 410, height: 502, ppi: 338, hz: 60 };
    }
    if (this.watchModel === 'Watch7,2' || this.watchModel === 'Watch7,4') {
      return { width: 396, height: 484, ppi: 326, hz: 60 };
    }
    if (this.watchModel === 'Watch7,1' || this.watchModel === 'Watch7,3') {
      return { width: 352, height: 430, ppi: 326, hz: 60 };
    }
    return { width: 396, height: 484, ppi: 326, hz: 60 };
  }

  private capturePendingOpenAppFromWant(): void {
    const params = this.simulatorWant?.parameters;
    if (!params) {
      return;
    }
    const raw = params['targetBundleId'] ?? params['bundleId'];
    const bid = raw !== undefined ? String(raw).trim() : '';
    if (bid.length > 0) {
      this.pendingOpenBundleId = bid;
      this.flushPendingOpenApp();
    }
  }

  private onSimulatorWantChange(): void {
    this.capturePendingOpenAppFromWant();
  }

  private flushPendingOpenApp(): void {
    if (this.pendingOpenBundleId.length === 0 || !this.bootCompleted || !this.runtime) {
      return;
    }
    const bid = this.pendingOpenBundleId;
    this.pendingOpenBundleId = '';
    try {
      this.runtime.openIosSimulatorApp?.(bid);
      hilog.info(DOMAIN, TAG, 'Opened target app inside SimulatorRunner bundleId=%{public}s', bid);
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'openIosSimulatorApp failed for %{public}s: %{public}s', bid, String(err));
    }
  }

  aboutToDisappear(): void {
    this.stopBootStatusPoller();
    this.stopHardwareSyncPoller();
    this.stopWebViewBridgePoller();
    this.stopWatchCrownCoasting();
    this.clearWatchCrownHoldTimer();
    simulatorHardwareBridge.stopBluetoothObserver();
    simulatorHardwareBridge.stopWifiObserver();
    simulatorHardwareBridge.stopLocationObserver();
    try {
      this.runtime?.detachRenderSurface();
    } catch (_) {}
  }

  onBackPress(): boolean {
    const rt = this.runtime;
    if (rt && rt.dispatchIosSimulatorButton && this.firstFramePresented) {
      // Deliver real Apple IOHID Home/Menu button press+release (0x0C / 0x40)
      // to backboardd -> SpringBoard instead of exiting Simulator Mode abruptly.
      rt.dispatchIosSimulatorButton(0x0C, 0x40, true);
      setTimeout(() => {
        this.runtime?.dispatchIosSimulatorButton?.(0x0C, 0x40, false);
      }, 45);
      return true;
    }
    return false;
  }

  private openAppInStandaloneWindow(pid: number, bundleId: string): void {
    if (pid <= 0) return;
    const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
    if (!ctx) return;
    ctx.startAbility({
      bundleName: ctx.abilityInfo.bundleName,
      abilityName: 'HarmoniosSpecifiedAbility',
      parameters: {
        simulatorProjectedPid: pid,
        bundleId: bundleId
      }
    }).catch((err: Error) => {
      hilog.error(DOMAIN, TAG, 'openAppInStandaloneWindow failed pid=%{public}d: %{public}s',
        pid, err?.message ?? String(err));
    });
  }

  private onSimulatorActiveChange(): void {
    if (this.simulatorActive && this.surfaceId.length > 0 && this.runtime) {
      this.runtime.setActiveProjectedWindow?.(0);
      this.runtime.attachRenderSurface(
        this.surfaceId,
        this.scaledRenderWidthPx(this.surfaceWidthPx),
        this.scaledRenderHeightPx(this.surfaceHeightPx),
        this.scaledRenderPixelRatio(this.pixelRatio)
      );
    }
  }

  private readHostDisplayMetrics(): void {
    try {
      const d = display.getDefaultDisplaySync();
      if (d.width > 0 && d.height > 0) {
        this.surfaceWidthPx = Math.round(d.width);
        this.surfaceHeightPx = Math.round(d.height);
      }
      if (d.densityPixels > 0) {
        this.pixelRatio = d.densityPixels;
      }
      if (d.densityDPI > 0) {
        this.displayPpi = Math.round(d.densityDPI);
      }
    } catch (_) {}
  }

  private resolveActiveVmConfig(filesDir: string): ActiveVmRuntimeConfig {
    let cacheModule = 'ioscache';
    let systmModule = 'iossystm';
    let iosRoot = '';
    try {
      const activeVmPath = `${filesDir}/active_vm.json`;
      if (fs.accessSync(activeVmPath)) {
        const raw = fs.readTextSync(activeVmPath);
        const parsed = JSON.parse(raw) as Record<string, Object>;
        const rootRel = String(parsed['rootDir'] ?? '').trim();
        const parsedCache = String(parsed['cacheModule'] ?? '').trim();
        const parsedSystm = String(parsed['systmModule'] ?? '').trim();
        if (parsedCache.length === 8) {
          cacheModule = parsedCache;
        }
        if (parsedSystm.length === 8) {
          systmModule = parsedSystm;
        }
        if (rootRel.length > 0 && rootRel !== 'ios-root') {
          iosRoot = rootRel.startsWith('/') ? rootRel : `${filesDir}/${rootRel}`;
        }
      }
    } catch (_) {}

    if (iosRoot.length === 0) {
      const candidates: string[] = [
        `${filesDir}/ios-root`,
        '/data/storage/el2/base/files/ios-root',
      ];
      for (const dir of candidates) {
        try {
          if (fs.accessSync(`${dir}/sbin/launchd`)) {
            iosRoot = dir;
            break;
          }
        } catch (_) {}
      }
      if (iosRoot.length === 0) {
        iosRoot = `${filesDir}/ios-root`;
      }
    }

    const iconsDir = cacheModule !== 'ioscache'
      ? `${filesDir}/guest-icons-${cacheModule}`
      : `${filesDir}/guest-icons`;
    const cacheLibPath = cacheModule.startsWith('hmc_') && cacheModule.length === 8
      ? `libhm_ioscache_${cacheModule.substring(4)}.so`
      : cacheLibraryName;
    return {
      iosRoot: iosRoot,
      iconsDir: iconsDir,
      cacheLibPath: cacheLibPath,
      systmModule: systmModule,
    };
  }

  private resolveIosRootDir(filesDir: string): string {
    return this.resolveActiveVmConfig(filesDir).iosRoot;
  }

  private detectWatchModeFromRoot(iosRoot: string): void {
    try {
      const featPath = `${iosRoot}/System/Library/Caches/harmonios/features.json`;
      if (fs.accessSync(featPath)) {
        const parsed = JSON.parse(fs.readTextSync(featPath)) as Record<string, Object>;
        const model = String(parsed['deviceModel'] ?? '');
        if (model.startsWith('Watch')) {
          this.isWatchMode = true;
          this.watchModel = model;
          this.watchModelLabel = this.formatWatchModelLabel(model);
          return;
        }
      }
    } catch (_) {}
    if (this.isWatchMode && this.watchModel.length > 0) {
      return;
    }
    try {
      const svPath = `${iosRoot}/System/Library/CoreServices/SystemVersion.plist`;
      if (fs.accessSync(svPath)) {
        const content = fs.readTextSync(svPath);
        if (content.indexOf('Watch OS') >= 0) {
          this.isWatchMode = true;
          if (this.watchModel.length === 0) {
            this.watchModel = 'Watch7,1';
            this.watchModelLabel = this.formatWatchModelLabel(this.watchModel);
          }
        }
      }
    } catch (_) {}
  }

  private formatWatchModelLabel(model: string): string {
    if (model === 'Watch7,5') {
      return 'Apple Watch Ultra 2';
    }
    if (model === 'Watch7,2' || model === 'Watch7,4') {
      return 'Apple Watch Series 9 · 45mm';
    }
    if (model === 'Watch7,1' || model === 'Watch7,3') {
      return 'Apple Watch Series 9 · 41mm';
    }
    return 'Apple Watch';
  }

  private triggerWatchHaptic(strong: boolean): void {
    try {
      vibrator.startVibration(
        {
          type: 'time',
          duration: strong ? 14 : 6,
        },
        {
          id: 0,
          usage: 'touch',
        }
      ).catch(() => {});
    } catch (_) {}
  }

  private stopWatchCrownCoasting(): void {
    if (this.watchCrownCoastTimer !== -1) {
      clearInterval(this.watchCrownCoastTimer);
      this.watchCrownCoastTimer = -1;
    }
    this.watchCrownVelocity = 0;
  }

  private clearWatchCrownHoldTimer(): void {
    if (this.watchCrownHoldTimer !== -1) {
      clearTimeout(this.watchCrownHoldTimer);
      this.watchCrownHoldTimer = -1;
    }
  }

  private setWatchCrownPressed(down: boolean): void {
    this.watchCrownPressed = down;
    if (down) {
      this.triggerWatchHaptic(true);
    }
    try {
      this.runtime?.dispatchIosSimulatorButton?.(0x0C, 0x40, down);
    } catch (_) {}
  }

  private turnWatchCrown(deltaVp: number): void {
    if (!Number.isFinite(deltaVp) || Math.abs(deltaVp) < 0.01) {
      return;
    }
    this.watchCrownOffset += deltaVp / 5.0;
    const detentBucket = Math.floor(this.watchCrownOffset / 2.2);
    if (detentBucket !== this.watchCrownDetentBucket) {
      this.watchCrownDetentBucket = detentBucket;
      this.triggerWatchHaptic(false);
    }
    // Mirror iDroid WatchCase: dragging finger down along the crown scrolls watchOS up.
    const scrollDelta = -deltaVp * 0.9;
    try {
      this.runtime?.dispatchIosSimulatorScroll?.(0, scrollDelta);
    } catch (_) {}
  }

  private startWatchCrownCoasting(initialVelocityVpPerSec: number): void {
    this.stopWatchCrownCoasting();
    if (Math.abs(initialVelocityVpPerSec) < 120) {
      return;
    }
    this.watchCrownVelocity = Math.max(-1800, Math.min(1800, initialVelocityVpPerSec));
    this.watchCrownCoastTimer = setInterval(() => {
      const stepVp = this.watchCrownVelocity * 0.016;
      this.turnWatchCrown(stepVp);
      this.watchCrownVelocity *= 0.92;
      if (Math.abs(this.watchCrownVelocity) < 35) {
        this.stopWatchCrownCoasting();
      }
    }, 16);
  }

  private handleWatchCrownTouch(event: TouchEvent): void {
    if (!event.touches || event.touches.length === 0) {
      return;
    }
    const y = event.touches[0].windowY;
    const now = Date.now();
    if (event.type === TouchType.Down) {
      this.stopWatchCrownCoasting();
      this.clearWatchCrownHoldTimer();
      this.watchCrownDownY = y;
      this.watchCrownLastY = y;
      this.watchCrownLastMoveMs = now;
      this.watchCrownVelocity = 0;
      this.watchCrownTurning = false;
      this.watchCrownHeld = false;
      this.watchCrownHoldTimer = setTimeout(() => {
        this.watchCrownHoldTimer = -1;
        if (!this.watchCrownTurning && !this.watchCrownHeld) {
          this.watchCrownHeld = true;
          this.setWatchCrownPressed(true);
        }
      }, 350);
    } else if (event.type === TouchType.Move) {
      const dy = y - this.watchCrownLastY;
      const dt = Math.max(1, now - this.watchCrownLastMoveMs);
      this.watchCrownLastY = y;
      this.watchCrownLastMoveMs = now;
      if (!this.watchCrownTurning && !this.watchCrownHeld && Math.abs(y - this.watchCrownDownY) > 6) {
        this.watchCrownTurning = true;
        this.clearWatchCrownHoldTimer();
      }
      if (this.watchCrownTurning) {
        this.watchCrownVelocity = (dy * 1000.0) / dt;
        this.turnWatchCrown(dy);
      }
    } else if (event.type === TouchType.Up || event.type === TouchType.Cancel) {
      this.clearWatchCrownHoldTimer();
      if (this.watchCrownHeld) {
        this.watchCrownHeld = false;
        this.setWatchCrownPressed(false);
      } else if (this.watchCrownTurning) {
        if (event.type === TouchType.Up) {
          this.startWatchCrownCoasting(this.watchCrownVelocity);
        }
      } else if (event.type === TouchType.Up) {
        this.setWatchCrownPressed(true);
        setTimeout(() => {
          this.setWatchCrownPressed(false);
        }, 90);
      }
      this.watchCrownTurning = false;
    }
  }

  private handleWatchSideButtonTouch(event: TouchEvent): void {
    if (event.type === TouchType.Down) {
      if (!this.watchSideBtnPressed) {
        this.watchSideBtnPressed = true;
        this.triggerWatchHaptic(true);
        try {
          this.runtime?.dispatchIosSimulatorButton?.(0x0C, 0x30, true);
        } catch (_) {}
      }
    } else if (event.type === TouchType.Up || event.type === TouchType.Cancel) {
      if (this.watchSideBtnPressed) {
        this.watchSideBtnPressed = false;
        try {
          this.runtime?.dispatchIosSimulatorButton?.(0x0C, 0x30, false);
        } catch (_) {}
      }
    }
  }

  private resetWatchPose(): void {
    animateTo({ duration: 300, curve: Curve.EaseOut }, () => {
      this.watchYaw = 0;
      this.watchPitch = 0;
    });
  }

  private ensureSimulatorBooted(): void {
    const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
    const filesDir = ctx?.getApplicationContext()?.filesDir ?? '/data/storage/el2/base/files';
    const vmCfg = this.resolveActiveVmConfig(filesDir);

    if (!this.runtime) {
      try {
        hilog.info(DOMAIN, TAG, 'Loading VM runtime cache=%{public}s systm=%{public}s root=%{public}s',
          vmCfg.cacheLibPath, vmCfg.systmModule, vmCfg.iosRoot);
        this.runtime = loadRuntime(vmCfg.cacheLibPath, vmCfg.systmModule);
      } catch (err) {
        this.bootErrorText = `加载运行时失败：${String(err)}`;
        hilog.error(DOMAIN, TAG, '%{public}s', this.bootErrorText);
        return;
      }
    }

    if (this.surfaceId.length > 0) {
      this.runtime.setActiveProjectedWindow?.(0);
      const renderWidthPx = this.scaledRenderWidthPx(this.surfaceWidthPx);
      const renderHeightPx = this.scaledRenderHeightPx(this.surfaceHeightPx);
      const renderPixelRatio = this.scaledRenderPixelRatio(this.pixelRatio);
      const attachRes = this.runtime.attachRenderSurface(
        this.surfaceId,
        renderWidthPx,
        renderHeightPx,
        renderPixelRatio
      );
      hilog.info(DOMAIN, TAG, 'Attached simulator XComponent surface=%{public}s %{public}dx%{public}d ok=%{public}s',
        this.surfaceId, renderWidthPx, renderHeightPx, String(attachRes.success));
    }

    if (this.simulatorStarted) {
      return;
    }

    const startFn = this.runtime.startIosSimulator;
    if (!startFn) {
      this.bootErrorText = '当前 hmruntime 未导出 startIosSimulator 接口';
      return;
    }

    const iosRoot = vmCfg.iosRoot;
    this.iosRootDir = iosRoot;
    this.isFirstBoot = !this.hasCompletedBootMarker(iosRoot);
    this.detectWatchModeFromRoot(iosRoot);
    this.initBootLog(filesDir, iosRoot);
    try {
      this.runtime.startIosAppBridgeServer?.(iosRoot, vmCfg.iconsDir);
    } catch (_) {}
    this.ensureCameraProviderInstalled(ctx, iosRoot);
    const watchDisplay = this.isWatchMode ? this.resolveWatchDisplayConfig() : undefined;
    const simWidthPx = watchDisplay ? watchDisplay.width : this.scaledRenderWidthPx(this.surfaceWidthPx);
    const simHeightPx = watchDisplay ? watchDisplay.height : this.scaledRenderHeightPx(this.surfaceHeightPx);
    const simPpi = watchDisplay ? watchDisplay.ppi : this.scaledRenderPpi(this.displayPpi);
    const simHz = watchDisplay ? watchDisplay.hz : 120;
    const res = startFn(
      iosRoot,
      filesDir,
      simWidthPx,
      simHeightPx,
      simPpi,
      simHz
    );
    if (!res.success) {
      this.bootErrorText = this.describeBootError(res.error, iosRoot);
      this.appendBootLog(`START_FAIL error=${res.error}`);
      hilog.error(DOMAIN, TAG, 'startIosSimulator failed: %{public}s', res.error);
      return;
    }
    this.simulatorStarted = true;
    this.bootErrorText = '';
    this.appendBootLog('START_OK');
    this.initHardwareBridges(ctx);
    this.flushPendingOpenApp();
  }

  private ensureCameraProviderInstalled(ctx: common.UIAbilityContext | undefined, iosRoot: string): void {
    if (!ctx || !iosRoot) {
      return;
    }
    try {
      const dir = `${iosRoot}/System/Library/MediaCapture`;
      const dst = `${dir}/ISP.mediacapture`;
      const bytes = ctx.resourceManager.getRawFileContentSync('ISP.mediacapture');
      if (!bytes || bytes.byteLength === 0) {
        return;
      }
      if (!fs.accessSync(dir)) {
        fs.mkdirSync(dir, true);
      }
      let needWrite = true;
      try {
        const st = fs.statSync(dst);
        if (st.size === bytes.byteLength) {
          needWrite = false;
        }
      } catch (_) {}
      if (needWrite) {
        const f = fs.openSync(dst, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
        try {
          fs.writeSync(f.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
        } finally {
          fs.closeSync(f);
        }
        hilog.info(DOMAIN, TAG, 'Installed ISP.mediacapture (%{public}d bytes) -> %{public}s', bytes.byteLength, dst);
      }
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'ensureCameraProviderInstalled failed: %{public}s', String(err));
    }
  }

  private initHardwareBridges(ctx: common.UIAbilityContext | undefined): void {
    this.startHardwareSyncPoller();
    // Motion/orientation sensors now run natively inside C++ (libohsensor.so /
    // vpm_hardware_bridge.cpp) directly calling Rust HID queues with zero ArkTS/N-API overhead.
    // HTTP/HTTPS traffic now runs directly in the Rust Tokio+reqwest+rustls stack
    // inside hmruntime (zero ArkTS/N-API polling, HTTP/2 multiplexing + DNS cache).
    this.startWebViewBridgePoller();
    if (!ctx) {
      return;
    }
    simulatorHardwareBridge.requestHardwarePermissions(ctx).then((state) => {
      this.syncHostHardwareState(state.microphoneGranted, state.cameraGranted, state.bluetoothCbState, state.bluetoothPoweredOn);
      simulatorHardwareBridge.startBluetoothObserver((cbState: number, poweredOn: boolean) => {
        this.syncHostHardwareState(state.microphoneGranted, state.cameraGranted, cbState, poweredOn);
      });
      simulatorHardwareBridge.setBluetoothScanCallbacks(
        (deviceId, addrType, connectable, rssi, data) => {
          const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
          try {
            rt?.addIosSimulatorBtLeAdv?.(deviceId, addrType, connectable, rssi, data);
          } catch (_) {}
        },
        (deviceId, cod, rssi, name) => {
          const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
          try {
            rt?.addIosSimulatorBtClassicDevice?.(deviceId, cod, rssi, name);
          } catch (_) {}
        }
      );
      simulatorHardwareBridge.startWifiObserver(
        (report) => {
          const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
          try {
            rt?.setIosSimulatorWifiReport?.(
              report.powered, report.associated, report.rssi, report.frequency,
              report.linkSpeed, report.security, report.ssid, report.bssid
            );
          } catch (_) {}
        },
        (lines: string) => {
          const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
          try {
            rt?.setIosSimulatorWifiScanLines?.(lines);
          } catch (_) {}
        }
      );
      simulatorHardwareBridge.startLocationObserver((fix: HostLocationFix) => {
        const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
        try {
          rt?.setIosSimulatorLocation?.(
            fix.latitude, fix.longitude, fix.altitude, fix.accuracy,
            fix.speed, fix.direction, fix.timestampMs,
            fix.city, fix.state, fix.country, fix.countryCode,
            fix.subLocality, fix.street, fix.postalCode
          );
        } catch (_) {}
      });
    }).catch(() => {});
  }

  private syncHostHardwareState(micGranted: boolean, cameraGranted: boolean, btCbState: number, btPoweredOn: boolean): void {
    const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
    if (!rt) {
      return;
    }
    try {
      rt.setIosSimulatorMicPermission?.(micGranted);
    } catch (_) {}
    try {
      rt.setIosSimulatorCameraPermission?.(cameraGranted);
    } catch (_) {}
    try {
      rt.setIosSimulatorBluetoothState?.(btCbState, btPoweredOn);
    } catch (_) {}
  }

  private startHardwareSyncPoller(): void {
    if (this.hwSyncTimer !== -1) {
      return;
    }
    this.hwSyncTimer = setInterval(() => {
      const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
      if (!rt) {
        return;
      }
      try {
        if (rt.getIosSimulatorBrightness) {
          // Lock-free NAPI getter: zero Sim().mutex contention, zero JSON
          // serialization/parsing on the ArkTS UI/touch main thread.
          const br = rt.getIosSimulatorBrightness();
          if (br && br.seq > 0) {
            simulatorHardwareBridge.applyGuestBrightness(br.brightness, br.seq);
          }
          const guestLandscape = Boolean(br && br.landscape);
          if (guestLandscape !== this.lastLandscape) {
            this.lastLandscape = guestLandscape;
            const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
            if (ctx) {
              const target = guestLandscape
                ? window.Orientation.LANDSCAPE
                : window.Orientation.PORTRAIT;
              window.getLastWindow(ctx).then((win) => {
                hilog.info(DOMAIN, TAG,
                  'setPreferredOrientation -> %{public}d (guestLandscape=%{public}s)',
                  target, String(guestLandscape));
                win.setPreferredOrientation(target).catch((err: Error) => {
                  hilog.warn(DOMAIN, TAG, 'setPreferredOrientation failed: %{public}s', String(err));
                });
              }).catch((err: Error) => {
                hilog.warn(DOMAIN, TAG, 'getLastWindow failed: %{public}s', String(err));
              });
            }
          }
          const wifiReqSeq = rt.getIosSimulatorWifiScanRequestSeq?.() ?? 0;
          if (wifiReqSeq > this.lastWifiScanRequestSeq) {
            this.lastWifiScanRequestSeq = wifiReqSeq;
            simulatorHardwareBridge.triggerWifiScanIfAllowed(true);
          }
          const btWant = rt.getIosSimulatorBtScanWantState?.() ?? 0;
          if (btWant !== this.lastBtScanWantBits) {
            this.lastBtScanWantBits = btWant;
            simulatorHardwareBridge.setBluetoothScanDemand(btWant);
          }
          return;
        }
        const statusFn = rt.getIosSimulatorStatus;
        if (!statusFn) {
          return;
        }
        const snap = JSON.parse(statusFn()) as SimulatorStatusPayload;
        if (typeof snap.displayBrightness === 'number' && typeof snap.displayBrightnessSeq === 'number' &&
          snap.displayBrightnessSeq > 0) {
          simulatorHardwareBridge.applyGuestBrightness(snap.displayBrightness, snap.displayBrightnessSeq);
        }
      } catch (_) {}
    }, 250);
  }

  private stopHardwareSyncPoller(): void {
    if (this.hwSyncTimer !== -1) {
      clearInterval(this.hwSyncTimer);
      this.hwSyncTimer = -1;
    }
  }

  private startWebViewBridgePoller(): void {
    if (this.webViewPollTimer !== -1) {
      return;
    }
    this.webViewPollTimer = setInterval(() => {
      if (!this.firstFramePresented) {
        return;
      }
      const rt = this.runtime;
      if (!rt || !rt.pollGuestSessionWebViews) {
        return;
      }
      let raw = '';
      try {
        raw = rt.pollGuestSessionWebViews(0);
      } catch (_) {
        return;
      }
      if (!raw || raw.length === 0) {
        if (this.webViews.length > 0) {
          this.webViews = [];
        }
        return;
      }
      let payload: SimWebViewPollPayload;
      try {
        payload = JSON.parse(raw) as SimWebViewPollPayload;
      } catch (_) {
        return;
      }
      const views = payload.views ?? [];
      const commands = payload.commands ?? [];
      const activeIds = new Set<number>();
      let listChanged = false;
      const nextList = this.webViews.slice();
      for (const snap of views) {
        activeIds.add(snap.id);
        let existing = nextList.find((v) => v.id === snap.id);
        if (!existing) {
          existing = new SimWebViewOverlay(snap.id);
          nextList.push(existing);
          listChanged = true;
        }
        if (Math.abs(existing.x - snap.x) > 0.25) existing.x = snap.x;
        if (Math.abs(existing.y - snap.y) > 0.25) existing.y = snap.y;
        if (Math.abs(existing.w - snap.w) > 0.25) existing.w = snap.w;
        if (Math.abs(existing.h - snap.h) > 0.25) existing.h = snap.h;
        if (existing.visible !== snap.visible) existing.visible = snap.visible;
        const nextHandlers = snap.handlers ?? [];
        if (JSON.stringify(existing.handlers) !== JSON.stringify(nextHandlers)) {
          existing.handlers = nextHandlers.slice();
        }
        const nextScripts = snap.userScripts ?? [];
        if (JSON.stringify(existing.userScripts) !== JSON.stringify(nextScripts)) {
          existing.userScripts = nextScripts.slice();
        }
      }
      const filtered = nextList.filter((v) => activeIds.has(v.id));
      if (filtered.length !== nextList.length) listChanged = true;
      if (listChanged) {
        this.webViews = filtered;
      }
      for (const view of filtered) {
        if (view.attached && view.pendingCommands.length > 0) {
          const queued = view.pendingCommands.splice(0, view.pendingCommands.length);
          for (const q of queued) {
            this.executeSimWebViewCommand(view, q);
          }
        }
      }
      for (const cmd of commands) {
        if (cmd.op === 'destroy') continue;
        const target = filtered.find((v) => v.id === cmd.id);
        if (target) {
          this.executeSimWebViewCommand(target, cmd);
        }
      }
    }, 80);
  }

  private stopWebViewBridgePoller(): void {
    if (this.webViewPollTimer !== -1) {
      clearInterval(this.webViewPollTimer);
      this.webViewPollTimer = -1;
    }
  }

  private executeSimWebViewCommand(view: SimWebViewOverlay, cmd: SimWebViewCommand): void {
    if (!view.attached) {
      view.pendingCommands.push(cmd);
      return;
    }
    const rt = this.runtime;
    try {
      if (cmd.op === 'loadUrl') {
        view.controller.loadUrl(cmd.arg1);
      } else if (cmd.op === 'loadHtml') {
        const html = injectSimShimIntoHtml(cmd.arg1, view.handlers, view.userScripts);
        view.controller.loadData(html, 'text/html', 'UTF-8', cmd.arg2 || 'about:blank');
      } else if (cmd.op === 'evalJs') {
        view.controller.runJavaScript(cmd.arg1).then((res: string) => {
          rt?.postGuestSessionWebViewEvent?.(0, 'evalResult', view.id, cmd.evalId, res ?? '', '', '', 0);
        }).catch((err: Object) => {
          rt?.postGuestSessionWebViewEvent?.(0, 'evalResult', view.id, cmd.evalId, '', '', String(err), 1);
        });
      } else if (cmd.op === 'goBack') {
        if (view.controller.accessBackward()) view.controller.backward();
      } else if (cmd.op === 'goForward') {
        if (view.controller.accessForward()) view.controller.forward();
      } else if (cmd.op === 'reload') {
        view.controller.refresh();
      } else if (cmd.op === 'stopLoading') {
        view.controller.stop();
      }
    } catch (_) {}
  }

  private describeBootError(code: string, iosRoot: string): string {
    if (code.indexOf('simulator-ios-root-not-found') >= 0 ||
        code.indexOf('missing-ios-system-targets-manifest') >= 0) {
      return `尚未准备完整系统根目录（${iosRoot}）。请先在安装器或命令行完成系统镜像准备。`;
    }
    return `iOS 模拟器启动失败：${code}`;
  }

  private handleSurfaceChanged(surfaceId: string, rect: SurfaceRect): void {
    if (surfaceId && surfaceId.length > 0) {
      this.surfaceId = surfaceId;
    }
    if (rect.surfaceWidth > 0 && rect.surfaceHeight > 0) {
      this.surfaceWidthPx = Math.round(rect.surfaceWidth);
      this.surfaceHeightPx = Math.round(rect.surfaceHeight);
      if (this.runtime && this.surfaceId.length > 0) {
        this.runtime.attachRenderSurface(
          this.surfaceId,
          this.scaledRenderWidthPx(this.surfaceWidthPx),
          this.scaledRenderHeightPx(this.surfaceHeightPx),
          this.scaledRenderPixelRatio(this.pixelRatio)
        );
      }
    }
  }

  private bootMarkerPath(iosRoot: string): string {
    return `${iosRoot}/System/Library/Caches/harmonios/.has_completed_boot`;
  }

  private hasCompletedBootMarker(iosRoot: string): boolean {
    if (!iosRoot) {
      return false;
    }
    try {
      return fs.accessSync(this.bootMarkerPath(iosRoot));
    } catch (_) {
      return false;
    }
  }

  private markBootCompleted(): void {
    if (!this.iosRootDir) {
      return;
    }
    try {
      const dir = `${this.iosRootDir}/System/Library/Caches/harmonios`;
      if (!fs.accessSync(dir)) {
        fs.mkdirSync(dir, true);
      }
      const f = fs.openSync(this.bootMarkerPath(this.iosRootDir),
        fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(f.fd, `${Date.now()}\n`);
      } finally {
        fs.closeSync(f);
      }
    } catch (_) {}
  }

  private initBootLog(filesDir: string, iosRoot: string): void {
    try {
      const dir = `${filesDir}/crash-logs`;
      if (!fs.accessSync(dir)) {
        fs.mkdirSync(dir, true);
      }
      const latest = `${dir}/boot-latest.log`;
      const prev = `${dir}/boot-prev.log`;
      try {
        if (fs.accessSync(latest)) {
          try {
            if (fs.accessSync(prev)) {
              fs.unlinkSync(prev);
            }
          } catch (_) {}
          fs.renameSync(latest, prev);
        }
      } catch (_) {}
      this.bootLogPath = latest;
      this.bootLogLines = 0;
      this.loggedExitKeys.clear();
      this.lastLoggedStage = '';
      this.lastBootErrorLogged = '';
      const f = fs.openSync(latest, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
      try {
        const header = `=== Harmonios Boot Log ===\n` +
          `timeMs=${Date.now()} firstBoot=${this.isFirstBoot ? 1 : 0} watchMode=${this.isWatchMode ? 1 : 0}\n` +
          `iosRoot=${iosRoot}\n` +
          `surface=${this.surfaceWidthPx}x${this.surfaceHeightPx} ppi=${this.displayPpi}\n`;
        fs.writeSync(f.fd, header);
      } finally {
        fs.closeSync(f);
      }
      this.bootLogLines = 4;
    } catch (_) {
      this.bootLogPath = '';
    }
  }

  private appendBootLog(line: string): void {
    if (!this.bootLogPath || this.bootLogLines >= 180) {
      return;
    }
    try {
      const elapsed = this.bootStartedMs > 0 ? Date.now() - this.bootStartedMs : 0;
      const f = fs.openSync(this.bootLogPath, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.APPEND);
      try {
        fs.writeSync(f.fd, `[+${elapsed}ms] ${line}\n`);
      } finally {
        fs.closeSync(f);
      }
      this.bootLogLines += 1;
    } catch (_) {}
  }

  private recordRecentExits(snap: SimulatorStatusPayload): void {
    const exits = snap.recentExits ?? [];
    for (const e of exits) {
      const key = `${e.pid}:${e.executable}:${e.status}:${e.signal}:${e.syscall}`;
      if (this.loggedExitKeys.has(key)) {
        continue;
      }
      this.loggedExitKeys.add(key);
      this.appendBootLog(
        `EXIT pid=${e.pid} exe=${e.executable} status=${e.status} signal=${e.signal} syscall=${e.syscall}`
      );
    }
  }

  private logBootTimeoutSnapshot(snap: SimulatorStatusPayload | undefined, elapsedMs: number): void {
    const liveNames = (snap?.liveProcesses ?? [])
      .map((p: SimulatorLiveProcess) => `${p.executable}(${p.pid})`)
      .slice(0, 24)
      .join(',');
    const exits = (snap?.recentExits ?? [])
      .map((e: SimulatorExitInfo) => `${e.executable}:${e.status}/${e.signal}/sys=${e.syscall}`)
      .slice(0, 12)
      .join(',');
    const sbFlagsHex = `0x${(snap?.springBoardBootFlags ?? 0).toString(16)}`;
    this.appendBootLog(
      `BOOT_TIMEOUT stage=${this.lastBootStage} firstBoot=${this.isFirstBoot ? 1 : 0} elapsedMs=${elapsedMs} prompt=${this.bootPromptCount} frames=${snap?.presentedFrames ?? 0} sbReady=${snap?.springBoardReady ? 1 : 0} sbFlags=${sbFlagsHex} spawns=${snap?.totalSpawns ?? 0} liveCount=${snap?.liveProcessCount ?? 0} live=[${liveNames}] exits=[${exits}]`
    );
    hilog.warn(DOMAIN, TAG,
      'BOOT_TIMEOUT stage=%{public}s firstBoot=%{public}d elapsedMs=%{public}d prompt=%{public}d frames=%{public}d sbReady=%{public}d sbFlags=%{public}s live=[%{public}s] exits=[%{public}s]',
      this.lastBootStage, this.isFirstBoot ? 1 : 0, elapsedMs, this.bootPromptCount,
      snap?.presentedFrames ?? 0, snap?.springBoardReady ? 1 : 0, sbFlagsHex,
      liveNames, exits);
  }

  private launchInstallerExportLogs(snap: SimulatorStatusPayload | undefined, elapsedMs: number): void {
    this.logBootTimeoutSnapshot(snap, elapsedMs);
    const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
    if (!ctx) {
      return;
    }
    ctx.startAbility({
      bundleName: 'fun.oboard.harmonios.installer',
      abilityName: 'InstallerAbility',
      parameters: {
        autoExportLogs: true,
        bootTimeoutStage: this.lastBootStage,
        bootTimeoutElapsedMs: elapsedMs,
        bootTimeoutFirstBoot: this.isFirstBoot,
        bootTimeoutFrames: snap?.presentedFrames ?? 0
      }
    }).catch((err: Error) => {
      hilog.error(DOMAIN, TAG, 'launchInstallerExportLogs failed: %{public}s', err?.message ?? String(err));
    });
  }

  private showBootTimeoutDialog(snap: SimulatorStatusPayload | undefined, elapsedMs: number): void {
    if (this.bootSlowDialogOpen || this.bootSlowDismissed || this.bootCompleted) {
      return;
    }
    this.bootSlowDialogOpen = true;
    this.bootPromptCount += 1;
    this.logBootTimeoutSnapshot(snap, elapsedMs);
    const elapsedSec = Math.max(1, Math.round(elapsedMs / 1000));
    const stageDesc = this.firstFramePresented
      ? `已显示启动画面，但 ${this.lastBootStage} 已等待 ${elapsedSec} 秒仍未进入系统`
      : `${this.lastBootStage} 启动已超过 ${elapsedSec} 秒`;
    const firstBootNote = this.isFirstBoot ? '首次启动通常需要更长时间。' : '';
    const message = `${stageDesc}。${firstBootNote}您可以继续等待，或导出日志反馈给开发者。`;
    try {
      this.getUIContext().showAlertDialog({
        title: '启动时间过长',
        message: message,
        autoCancel: false,
        alignment: DialogAlignment.Center,
        primaryButton: {
          value: '继续等待',
          fontColor: '#666666',
          action: () => {
            this.bootSlowDialogOpen = false;
            this.bootSlowDismissed = true;
            this.nextBootPromptAtMs = 0;
          }
        },
        secondaryButton: {
          value: '导出日志',
          fontColor: '#0A59F7',
          action: () => {
            this.bootSlowDialogOpen = false;
            this.bootSlowDismissed = true;
            this.nextBootPromptAtMs = 0;
            this.launchInstallerExportLogs(snap, elapsedMs);
          }
        },
        cancel: () => {
          this.bootSlowDialogOpen = false;
          this.bootSlowDismissed = true;
          this.nextBootPromptAtMs = 0;
        }
      });
    } catch (err) {
      this.bootSlowDialogOpen = false;
      hilog.error(DOMAIN, TAG, 'showBootTimeoutDialog failed: %{public}s', String(err));
    }
  }

  private updatePerfHud(snap: SimulatorStatusPayload, now: number): void {
    if (!this.showPerfHud) {
      return;
    }
    const frames = snap.presentedFrames ?? 0;
    let fps = 0;
    if (this.hudPrevSampleMs > 0 && now > this.hudPrevSampleMs && this.hudPrevFrameCount >= 0) {
      const elapsedSec = (now - this.hudPrevSampleMs) / 1000;
      const deltaFrames = frames - this.hudPrevFrameCount;
      if (elapsedSec > 0 && deltaFrames >= 0) {
        fps = deltaFrames / elapsedSec;
      }
    }
    this.hudPrevFrameCount = frames;
    this.hudPrevSampleMs = now;

    const rssMb = snap.rssMb ?? 0;
    const rssText = rssMb >= 1024 ? `${(rssMb / 1024).toFixed(1)}G` : `${Math.round(rssMb)}M`;
    const availGb = (snap.memAvailMb ?? 0) / 1024;
    const swapUsedGb = (snap.swapUsedMb ?? 0) / 1024;

    const procs = snap.liveProcessCount ?? snap.liveProcesses?.length ?? 0;
    this.hudText = `${fps.toFixed(1)} fps · RSS ${rssText} · Avail ${availGb.toFixed(1)}G · Swap ${swapUsedGb.toFixed(1)}G · ${procs}p`;
  }

  private startBootStatusPoller(): void {
    if (this.statusTimer !== -1) {
      return;
    }
    this.statusTimer = setInterval(() => {
      if (this.bootCompleted && !this.showPerfHud) {
        this.stopBootStatusPoller();
        return;
      }
      const now = Date.now();
      // Once the first frame is already visible, relax polling to 1 Hz to keep overhead near zero
      // while still watching for a stuck white Apple logo until SpringBoard reports ready.
      if (this.firstFramePresented && now - this.lastBootPollMs < 1000) {
        return;
      }
      this.lastBootPollMs = now;
      if (!this.firstFramePresented) {
        const elapsed = now - this.bootStartedMs;
        this.elapsedText = elapsed < 1000 ? `${elapsed} ms` : `${(elapsed / 1000).toFixed(2)} s`;
      }

      const statusFn = this.runtime?.getIosSimulatorStatus;
      if (!statusFn) {
        return;
      }
      try {
        const snap = JSON.parse(statusFn()) as SimulatorStatusPayload;
        const frames = snap.presentedFrames ?? 0;
        if (frames > 0 && !this.firstFramePresented) {
          this.firstFramePresented = true;
          this.appendBootLog(`FIRST_FRAME frames=${frames}`);
        }
        this.updatePerfHud(snap, now);
        this.recordRecentExits(snap);
        const hasSbReadyField = typeof snap.springBoardReady === 'boolean';
        const sbReady = hasSbReadyField ? Boolean(snap.springBoardReady) : (frames > 0);
        if (sbReady) {
          if (!this.bootCompleted) {
            this.bootCompleted = true;
            this.markBootCompleted();
            const readyFlagsHex = `0x${(snap.springBoardBootFlags ?? 0).toString(16)}`;
            this.appendBootLog(
              `BOOT_READY firstBoot=${this.isFirstBoot ? 1 : 0} elapsedMs=${now - this.bootStartedMs} frames=${frames} flags=${readyFlagsHex}`
            );
            hilog.info(DOMAIN, TAG, 'BOOT_READY firstBoot=%{public}d elapsedMs=%{public}d frames=%{public}d flags=%{public}s',
              this.isFirstBoot ? 1 : 0, now - this.bootStartedMs, frames, readyFlagsHex);
            this.flushPendingOpenApp();
          }
          if (!this.showPerfHud) {
            this.stopBootStatusPoller();
          }
          return;
        }
        if (snap.bootError && snap.bootError.length > 0) {
          this.bootErrorText = this.describeBootError(snap.bootError, this.iosRootDir);
          if (snap.bootError !== this.lastBootErrorLogged) {
            this.lastBootErrorLogged = snap.bootError;
            this.appendBootLog(`BOOT_ERROR code=${snap.bootError}`);
          }
          return;
        }
        if (snap.unpackingRoot) {
          this.bootWaitStartedMs = 0;
          this.nextBootPromptAtMs = 0;
          const total = snap.unpackBytesTotal ?? 0;
          const done = snap.unpackBytesDone ?? 0;
          const pct = total > 0 ? Math.min(100, Math.round((done * 100) / total)) : 0;
          this.bootPhaseText = `正在首次部署系统根目录（${pct}%）…`;
          const doneMb = Math.round(done / (1024 * 1024));
          const totalMb = Math.round(total / (1024 * 1024));
          this.bootDetailText = totalMb > 0
            ? `${doneMb} / ${totalMb} MB · ${snap.unpackEntries ?? 0} 个系统文件`
            : `已解压 ${snap.unpackEntries ?? 0} 个系统文件`;
          return;
        }
        const live = snap.liveProcesses ?? [];
        let hasBackboard = false;
        let hasSpringBoard = false;
        let hasLaunchd = false;
        for (const p of live) {
          if (p.executable.indexOf('launchd') >= 0) hasLaunchd = true;
          if (p.executable.indexOf('backboardd') >= 0) hasBackboard = true;
          if (p.executable.indexOf('SpringBoard') >= 0 || p.executable.indexOf('Carousel') >= 0) {
            hasSpringBoard = true;
          }
        }
        if (hasSpringBoard) {
          this.lastBootStage = this.isWatchMode ? 'Carousel' : 'SpringBoard';
          if (!this.firstFramePresented) {
            this.bootPhaseText = '正在启动系统界面…';
          }
        } else if (hasBackboard) {
          this.lastBootStage = 'backboardd';
          if (!this.firstFramePresented) {
            this.bootPhaseText = '正在初始化 backboardd 与 CARenderServer…';
          }
        } else if (hasLaunchd) {
          this.lastBootStage = 'launchd';
          if (!this.firstFramePresented) {
            this.bootPhaseText = 'launchd 正在拉起系统守护进程…';
          }
        }
        if (!this.firstFramePresented) {
          this.bootDetailText = `活跃虚拟进程 ${snap.liveProcessCount ?? 0} · 已拉起 ${snap.totalSpawns ?? 0}`;
        }
        if (this.lastBootStage !== this.lastLoggedStage) {
          this.lastLoggedStage = this.lastBootStage;
          this.appendBootLog(
            `STAGE=${this.lastBootStage} live=${snap.liveProcessCount ?? 0} spawns=${snap.totalSpawns ?? 0}`
          );
        }
        const totalSpawns = snap.totalSpawns ?? 0;
        const liveCount = snap.liveProcessCount ?? 0;
        if (this.simulatorStarted && !this.firstFramePresented && totalSpawns >= 1 && liveCount === 0) {
          if (this.deadLaunchdSinceMs === 0) {
            this.deadLaunchdSinceMs = now;
          } else if (!this.deadLaunchdReported && now - this.deadLaunchdSinceMs >= 2000) {
            this.deadLaunchdReported = true;
            const exits = snap.recentExits ?? [];
            const summary = exits.length > 0
              ? exits.slice(-2).map((e: SimulatorExitInfo) =>
                `${e.executable.split('/').pop() ?? e.executable}:${e.status}/${e.signal}`
              ).join(', ')
              : '未知原因';
            this.bootErrorText = `系统引导进程已退出（${summary}），无法继续启动。请导出日志反馈给开发者。`;
            this.appendBootLog(`LAUNCHD_EXITED spawns=${totalSpawns} liveCount=0 summary=${summary}`);
            this.showBootTimeoutDialog(snap, now - this.bootStartedMs);
          }
          return;
        }
        this.deadLaunchdSinceMs = 0;
        if (this.simulatorStarted && (hasBackboard || hasSpringBoard || hasLaunchd)) {
          if (this.bootWaitStartedMs === 0) {
            this.bootWaitStartedMs = now;
            const thresholdMs = this.isFirstBoot ? 180_000 : 60_000;
            this.nextBootPromptAtMs = now + thresholdMs;
          } else if (!this.bootSlowDialogOpen && !this.bootSlowDismissed && this.nextBootPromptAtMs > 0 && now >= this.nextBootPromptAtMs) {
            this.showBootTimeoutDialog(snap, now - this.bootWaitStartedMs);
          }
        }
      } catch (_) {}
    }, 100);
  }

  private stopBootStatusPoller(): void {
    if (this.statusTimer !== -1) {
      clearInterval(this.statusTimer);
      this.statusTimer = -1;
    }
  }

  @Builder
  private simulatorSurface() {
    XComponent({
      id: 'hm_sim_xc',
      type: XComponentType.SURFACE,
      libraryname: 'hm_load_probe',
      controller: this.xController,
    })
      .onLoad(() => {
        const sid = this.xController.getXComponentSurfaceId();
        if (sid && sid.length > 0) {
          this.surfaceId = sid;
        }
        const rect = this.xController.getXComponentSurfaceRect();
        if (rect.surfaceWidth > 0 && rect.surfaceHeight > 0) {
          this.surfaceWidthPx = Math.round(rect.surfaceWidth);
          this.surfaceHeightPx = Math.round(rect.surfaceHeight);
        }
        this.ensureSimulatorBooted();
      })
      .onAreaChange((_oldArea: Area, newArea: Area) => {
        const w = Number(newArea.width);
        const h = Number(newArea.height);
        if (w > 0 && h > 0) {
          this.surfaceWidthVp = w;
          this.surfaceHeightVp = h;
        }
      })
      .width('100%')
      .height('100%')
      .backgroundColor('#000000')
  }

  @Builder
  private watchBootOverlay() {
    if (!this.firstFramePresented) {
      Column({ space: 10 }) {
        if (this.bootErrorText.length === 0) {
          LoadingProgress()
            .width(30)
            .height(30)
            .color('#FFFFFF')
          Text(this.bootPhaseText)
            .fontSize(11.5)
            .fontColor('#B8B8C0')
            .textAlign(TextAlign.Center)
            .padding({ left: 16, right: 16 })
          Text(this.elapsedText)
            .fontSize(11)
            .fontColor('#6E6E77')
        } else {
          Text('系统模拟器')
            .fontSize(16)
            .fontWeight(FontWeight.Medium)
            .fontColor('#FFFFFF')
          Text(this.bootErrorText)
            .fontSize(11.5)
            .fontColor('#FF6B6B')
            .textAlign(TextAlign.Center)
            .padding({ left: 14, right: 14 })
        }
      }
      .hitTestBehavior(HitTestMode.None)
    }
  }

  @Builder
  private watchCaseView() {
    Stack({ alignContent: Alignment.Center }) {
      // Background gesture layer: drag to tilt watch in 3D, double-tap to straighten.
      Column()
        .width('100%')
        .height('100%')
        .backgroundColor('#090B10')
        .gesture(
          PanGesture({ direction: PanDirection.All, distance: 4 })
            .onActionStart((event: GestureEvent) => {
              this.watchPoseLastX = event.offsetX;
              this.watchPoseLastY = event.offsetY;
            })
            .onActionUpdate((event: GestureEvent) => {
              const dx = event.offsetX - this.watchPoseLastX;
              const dy = event.offsetY - this.watchPoseLastY;
              this.watchPoseLastX = event.offsetX;
              this.watchPoseLastY = event.offsetY;
              this.watchYaw = Math.max(-42, Math.min(42, this.watchYaw + dx * 0.35));
              this.watchPitch = Math.max(-38, Math.min(38, this.watchPitch - dy * 0.35));
            })
        )
        .onClick(() => {
          const now = Date.now();
          if (now - this.watchBgLastTapMs < 320 && (this.watchYaw !== 0 || this.watchPitch !== 0)) {
            this.resetWatchPose();
          }
          this.watchBgLastTapMs = now;
        })

      Column() {
        Blank()

        Column() {
          // Upper Curved Sport Band
          if (this.watchBandVisible) {
            Stack({ alignContent: Alignment.Center }) {
              Column()
                .width(196)
                .height(118)
                .borderRadius({ topLeft: 32, topRight: 32, bottomLeft: 6, bottomRight: 6 })
                .backgroundColor(this.watchBandColors[this.watchBandColorIdx])
                .linearGradient({
                  angle: 90,
                  colors: [
                    ['#40000000', 0.0],
                    ['#18FFFFFF', 0.28],
                    ['#00000000', 0.55],
                    ['#4D000000', 1.0]
                  ]
                })
                .border({ width: 1, color: '#2AFFFFFF' })
              // Top shade curve where band bends behind the wrist
              Column()
                .width(196)
                .height(48)
                .position({ x: 0, y: 0 })
                .borderRadius({ topLeft: 32, topRight: 32 })
                .linearGradient({
                  angle: 180,
                  colors: [
                    ['#88000000', 0.0],
                    ['#00000000', 1.0]
                  ]
                })
            }
            .width(196)
            .height(118)
            .margin({ bottom: -16 })
          }

          // Aluminum Case + Digital Crown + Side Button
          Row({ space: 0 }) {
            Stack({ alignContent: Alignment.Center }) {
              // Subtle 3D case depth shadow plate
              Column()
                .width(282)
                .height(337)
                .borderRadius(56)
                .backgroundColor('#16181E')
                .translate({ x: -this.watchYaw * 0.22, y: this.watchPitch * 0.22 })

              // Brushed Aluminum Watch Body Bezel
              Column() {
                Stack({ alignContent: Alignment.Center }) {
                  this.simulatorSurface()
                  this.watchBootOverlay()
                }
                .width(248)
                .height(303)
                .borderRadius(42)
                .clip(true)
                .backgroundColor('#000000')
              }
              .width(280)
              .height(335)
              .borderRadius(56)
              .linearGradient({
                angle: 135,
                colors: [
                  ['#4A4E58', 0.0],
                  ['#2A2D34', 0.48],
                  ['#191B20', 1.0]
                ]
              })
              .border({ width: 2, color: '#686E7D' })
              .justifyContent(FlexAlign.Center)
              .shadow({ radius: 36, color: '#B3000000', offsetX: 0, offsetY: 18 })
            }
            .zIndex(2)

            // Right hardware controls: Digital Crown + Side Button
            Column({ space: 20 }) {
              // Digital Crown (scrollable with momentum + haptic detents + press/hold Home)
              Column() {
                Column({ space: 3 }) {
                  ForEach([0, 1, 2, 3, 4, 5, 6], (idx: number) => {
                    Row()
                      .width(16)
                      .height(2)
                      .borderRadius(1)
                      .backgroundColor(((idx + Math.round(this.watchCrownOffset)) % 2 === 0) ? '#AEB4C2' : '#323640')
                  }, (idx: number) => `${idx}`)
                }
              }
              .width(this.watchCrownPressed ? 17 : 22)
              .height(62)
              .borderRadius({ topLeft: 2, bottomLeft: 2, topRight: 10, bottomRight: 10 })
              .linearGradient({
                angle: 180,
                colors: [
                  ['#1E2026', 0.0],
                  ['#6C7280', 0.32],
                  ['#8B91A0', 0.50],
                  ['#6C7280', 0.68],
                  ['#1E2026', 1.0]
                ]
              })
              .border({ width: 1, color: '#7D8496' })
              .justifyContent(FlexAlign.Center)
              .margin({ left: -2, top: 20 })
              .onTouch((event: TouchEvent) => this.handleWatchCrownTouch(event))

              // Side Button (press/release Power/Dock)
              Column()
                .width(this.watchSideBtnPressed ? 5 : 9)
                .height(68)
                .borderRadius({ topLeft: 2, bottomLeft: 2, topRight: 5, bottomRight: 5 })
                .linearGradient({
                  angle: 90,
                  colors: [
                    ['#2B2E36', 0.0],
                    [this.watchSideBtnPressed ? '#3A3E48' : '#636875', 1.0]
                  ]
                })
                .border({ width: 1, color: '#6E7485' })
                .margin({ left: -2 })
                .onTouch((event: TouchEvent) => this.handleWatchSideButtonTouch(event))
            }
            .height(335)
            .justifyContent(FlexAlign.Center)
            .alignItems(HorizontalAlign.Start)
          }
          .zIndex(2)

          // Lower Curved Sport Band with Pin-and-Tuck Holes
          if (this.watchBandVisible) {
            Stack({ alignContent: Alignment.Center }) {
              Column()
                .width(196)
                .height(118)
                .borderRadius({ topLeft: 6, topRight: 6, bottomLeft: 32, bottomRight: 32 })
                .backgroundColor(this.watchBandColors[this.watchBandColorIdx])
                .linearGradient({
                  angle: 90,
                  colors: [
                    ['#40000000', 0.0],
                    ['#18FFFFFF', 0.28],
                    ['#00000000', 0.55],
                    ['#4D000000', 1.0]
                  ]
                })
                .border({ width: 1, color: '#2AFFFFFF' })
              // Pin-and-tuck adjustment holes
              Column({ space: 9 }) {
                ForEach([0, 1, 2, 3, 4], (holeIdx: number) => {
                  Row()
                    .width(9)
                    .height(6)
                    .borderRadius(3)
                    .backgroundColor('#80000000')
                    .border({ width: 0.5, color: '#24FFFFFF' })
                }, (holeIdx: number) => `hole_${holeIdx}`)
              }
              .margin({ top: 14 })
              // Bottom shade curve
              Column()
                .width(196)
                .height(44)
                .position({ x: 0, y: 74 })
                .borderRadius({ bottomLeft: 32, bottomRight: 32 })
                .linearGradient({
                  angle: 0,
                  colors: [
                    ['#88000000', 0.0],
                    ['#00000000', 1.0]
                  ]
                })
            }
            .width(196)
            .height(118)
            .margin({ top: -16 })
          }
        }
        .alignItems(HorizontalAlign.Center)
        .rotate({ x: 0, y: 1, z: 0, angle: this.watchYaw, perspective: 800 })
        .rotate({ x: 1, y: 0, z: 0, angle: this.watchPitch, perspective: 800 })

        Blank()

        // Bottom Watch Controls Bar
        Row({ space: 10 }) {
          Text(this.watchModelLabel)
            .fontSize(12)
            .fontWeight(FontWeight.Medium)
            .fontColor('#C6CAD6')
          Button(this.watchBandVisible ? '隐藏表带' : '显示表带')
            .height(28)
            .fontSize(11.5)
            .fontColor('#FFFFFF')
            .backgroundColor('#252833')
            .borderRadius(9)
            .padding({ left: 10, right: 10 })
            .onClick(() => {
              this.watchBandVisible = !this.watchBandVisible;
              this.triggerWatchHaptic(false);
            })
          if (this.watchBandVisible) {
            Button() {
              Row({ space: 6 }) {
                Row()
                  .width(12)
                  .height(12)
                  .borderRadius(6)
                  .backgroundColor(this.watchBandColors[this.watchBandColorIdx])
                  .border({ width: 1, color: '#88FFFFFF' })
                Text('换色')
                  .fontSize(11.5)
                  .fontColor('#FFFFFF')
              }
            }
            .height(28)
            .backgroundColor('#252833')
            .border({ width: 1, color: '#33FFFFFF' })
            .borderRadius(9)
            .padding({ left: 10, right: 10 })
            .onClick(() => {
              this.watchBandColorIdx = (this.watchBandColorIdx + 1) % this.watchBandColors.length;
              this.triggerWatchHaptic(false);
            })
          }
          if (this.watchYaw !== 0 || this.watchPitch !== 0) {
            Button('回正')
              .height(28)
              .fontSize(11.5)
              .fontColor('#FFFFFF')
              .backgroundColor('#313646')
              .borderRadius(9)
              .padding({ left: 10, right: 10 })
              .onClick(() => this.resetWatchPose())
          }
        }
        .padding({ left: 14, right: 14, top: 8, bottom: 8 })
        .borderRadius(16)
        .backgroundColor('#161820')
        .border({ width: 1, color: '#26FFFFFF' })
        .margin({ bottom: 32 })
      }
      .width('100%')
      .height('100%')
      .alignItems(HorizontalAlign.Center)
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#090B10')
    .expandSafeArea([SafeAreaType.SYSTEM, SafeAreaType.CUTOUT],
      [SafeAreaEdge.TOP, SafeAreaEdge.BOTTOM, SafeAreaEdge.START, SafeAreaEdge.END])
  }

  build() {
    if (this.isWatchMode) {
      this.watchCaseView()
    } else {
      Stack({ alignContent: Alignment.Center }) {
        Stack({ alignContent: Alignment.Center }) {
          this.simulatorSurface()

          ForEach(this.webViews, (wv: SimWebViewOverlay) => {
            SimWebViewItem({
              item: wv,
              onPostEvent: (type: string, webViewId: number, evalId: number, arg1: string, arg2: string, arg3: string, flags: number) => {
                try {
                  this.runtime?.postGuestSessionWebViewEvent?.(0, type, webViewId, evalId, arg1, arg2, arg3, flags);
                } catch (_) {}
              },
              onExecuteCommand: (item: SimWebViewOverlay, cmd: SimWebViewCommand) => {
                this.executeSimWebViewCommand(item, cmd);
              }
            })
          }, (wv: SimWebViewOverlay) => `${wv.id}`)

          if (!this.firstFramePresented) {
            Column({ space: 14 }) {
              if (this.bootErrorText.length === 0) {
                LoadingProgress()
                  .width(40)
                  .height(40)
                  .color('#FFFFFF')
                Text(this.bootPhaseText)
                  .fontSize(14)
                  .fontColor('#B8B8C0')
                  .textAlign(TextAlign.Center)
                if (this.bootDetailText.length > 0) {
                  Text(this.bootDetailText)
                    .fontSize(12)
                    .fontColor('#787882')
                    .textAlign(TextAlign.Center)
                }
                Text(this.elapsedText)
                  .fontSize(12)
                  .fontColor('#6E6E77')
                  .margin({ top: 6 })
              } else {
                Text('系统模拟器')
                  .fontSize(20)
                  .fontWeight(FontWeight.Medium)
                  .fontColor('#FFFFFF')
                Text(this.bootErrorText)
                  .fontSize(14)
                  .fontColor('#FF6B6B')
                  .textAlign(TextAlign.Center)
                  .padding({ left: 28, right: 28 })
              }
            }
            .hitTestBehavior(HitTestMode.None)
          }

          if (this.showPerfHud && this.hudText.length > 0) {
            Text(this.hudText)
              .fontSize(10)
              .fontColor('#E6FFFFFF')
              .backgroundColor('#88000000')
              .borderRadius(8)
              .padding({ left: 6, right: 6, top: 2, bottom: 2 })
              .position({ x: 8, y: 8 })
              .hitTestBehavior(HitTestMode.None)
          }
        }
        .width('100%')
        .height('100%')
        .borderRadius(26)
        .clip(true)
      }
      .width('100%')
      .height('100%')
      .padding({ left: 28, right: 28, top: 32, bottom: 44 })
      .backgroundColor('#000000')
      .expandSafeArea([SafeAreaType.SYSTEM, SafeAreaType.CUTOUT],
        [SafeAreaEdge.TOP, SafeAreaEdge.BOTTOM, SafeAreaEdge.START, SafeAreaEdge.END])
    }
  }
}
