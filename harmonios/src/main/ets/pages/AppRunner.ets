import { application, common, Want } from '@kit.AbilityKit';
import { webview } from '@kit.ArkWeb';
import { fileIo as fs } from '@kit.CoreFileKit';
import { image } from '@kit.ImageKit';
import { util } from '@kit.ArkTS';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { display, window } from '@kit.ArkUI';
import { loadRuntime, loadRuntimeSession, RuntimeExports, GuestTargetDescriptor } from 'libhm_load_probe.so';
import { cacheLibraryName } from 'ioscache';
import {
  dispatchOutboundUrl,
  presentHarmonyDocumentPicker,
  presentHarmonyPhotoPicker,
  presentHarmonyShareSheet,
  readSystemPasteboardText,
  requestHarmonyPermission,
  ShareBridgeItem,
  writeSystemPasteboardText
} from 'hmruntime';

const IME_SENTINEL_PRIMARY: string = '\u200B';
const IME_SENTINEL_ALT: string = '\u200C';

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

interface InstalledGuestResolution {
  manifest: TargetManifest;
  appDirectory: string;
  sysrootDirectory: string;
  targetSoName: string;
  dataRoot: string;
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

interface SplashElementSpec {
  kind: string;
  file?: string;
  fileDark?: string;
  contentMode?: string;
  x: number;
  y: number;
  width: number;
  height: number;
  pointWidth?: number;
  pointHeight?: number;
  fullScreen?: boolean;
  color?: string;
  colorDark?: string;
  text?: string;
  fontSize?: number;
}

interface SplashSpec {
  backgroundColor: string;
  backgroundColorDark: string;
  elements: SplashElementSpec[];
}

interface SysrootManifest {
  files: string[];
  contentId?: string;
}

interface ProjectedBrightnessInfo {
  brightness: number;
  seq: number;
  landscape?: boolean;
}

interface ProjectedBrightnessRuntime {
  getIosSimulatorBrightness?: () => ProjectedBrightnessInfo;
}

interface CompatReport {
  appExecuted?: boolean;
}

interface FrameRecord {
  source: string;
  nonBlackPixels: number;
  nonTransparentPixels: number;
  presented?: boolean;
}

interface FrameDiagnostics {
  totalFrames?: number;
  recentFrames?: FrameRecord[];
}

interface StagingMarker {
  contentId?: string;
  files: string;
  bytes: number;
}

interface PasteboardBridgeState {
  text: string;
  guestSeq: number;
}

interface NativeBridgeRuntimeExports extends RuntimeExports {
  pollGuestSessionWebSheet?: (handle: number) => string;
  postGuestSessionWebSheetResult?: (handle: number, requestId: number, cancelled: boolean, callbackUrl: string) => boolean;
  pollGuestSessionPhotoPicker?: (handle: number) => string;
  postGuestSessionPhotoPickerResult?: (handle: number, requestId: number, cancelled: boolean, pathsJson: string) => boolean;
  requestGuestSessionPermission?: (handle: number, permissionKey: string) => number;
  pollGuestSessionPermission?: (handle: number) => string;
  postGuestSessionPermissionResult?: (handle: number, requestId: number, granted: boolean, status: number) => boolean;
  getGuestSessionPermissionStatus?: (handle: number, permissionKey: string) => number;
  setGuestPasteboardText?: (text: string) => boolean;
  getGuestPasteboardText?: () => string;
  getGuestPasteboardState?: () => PasteboardBridgeState;
}

interface OutboundRoutePayload {
  url?: string;
  bundleId?: string;
}

interface SharePollPayload {
  id: number;
  dataRoot?: string;
  items?: ShareBridgeItem[];
}

interface DocPickerPollPayload {
  id: number;
  multiple?: boolean;
  dataRoot?: string;
}

interface PhotoPickerPollPayload {
  id: number;
  kind?: string;
  multiple?: boolean;
  selectionLimit?: number;
  maxCount?: number;
  mediaType?: string;
  dataRoot?: string;
}

interface WebSheetPollPayload {
  id: number;
  url?: string;
  callbackScheme?: string;
  isAuth?: boolean;
}

interface PermissionPollPayload {
  id: number;
  permission?: string;
}

@Entry({ useSharedStorage: true })
@Component
struct AppRunner {
  @LocalStorageLink('currentAppWant') @Watch('targetAppChanged') currentWant: Want = {};
  @LocalStorageLink('guestActive') @Watch('guestActiveChanged') guestActive: boolean = true;
  @State appName: string = 'Harmonios';
  @State bundleId: string = 'devplaceholder.HDPAWPTN.SwiftUIHelloWorld';
  @State rendererStatus: string = '初始化渲染表面';
  @State launchElapsedText: string = '0 ms';
  @State isRunning: boolean = true;
  @State frameVisible: boolean = false;
  @State splashSpec: SplashSpec | null = null;
  private splashImages: Map<string, image.PixelMap> = new Map<string, image.PixelMap>();
  private launchStartMs: number = 0;
  private launchElapsedTimer: number = -1;

  @LocalStorageLink('guestInterfaceStyle') @Watch('guestInterfaceStyleChanged') guestInterfaceStyle: number = 0;
  @LocalStorageLink('safeTop') @Watch('safeAreaChanged') safeTop: number = 0;
  @LocalStorageLink('safeBottom') @Watch('safeAreaChanged') safeBottom: number = 0;
  @LocalStorageLink('safeLeft') @Watch('safeAreaChanged') safeLeft: number = 0;
  @LocalStorageLink('safeRight') @Watch('safeAreaChanged') safeRight: number = 0;

  private renderController: GuestSurfaceController = new GuestSurfaceController(() => this.attachRenderSurface());
  private glesController: GuestSurfaceController = new GuestSurfaceController(() => this.attachGlesSurface());
  @State glesOverlayActive: boolean = false;
  private glesSurfaceReady: boolean = false;
  private glesSurfaceId: string = '';
  private glesSurfaceWidth: number = 0;
  private glesSurfaceHeight: number = 0;
  private surfaceReady: boolean = false;
  private surfaceId: string = '';
  private surfaceWidth: number = 0;
  private surfaceHeight: number = 0;
  private runtime?: RuntimeExports;
  private managedTarget?: GuestTargetDescriptor;
  private installedTargetSoName?: string;
  private installedTargetCache?: InstalledGuestResolution;
  private managedHandle: number = 0;
  private managedStateTimer: number = -1;
  private projectedPid: number = 0;
  private projectedHandle: number = 0;
  private projectedBundleId: string = '';
  private isProjectedMode: boolean = false;
  private projectedStatusTimer: number = -1;
  private projectedOrientTimer: number = -1;
  private lastProjectedLandscape: boolean = false;
  private projectedVpmRequested: boolean = false;
  private projectedFingerSlots: Array<number | undefined> = [undefined, undefined, undefined, undefined, undefined];
  private lastStatusBarHidden: number = -1;
  private lastStatusBarStyle: number = -1;
  private lastOrientationMask: number = 0;
  private guestExitHandled: boolean = false;
  private imePollTimer: number = -1;
  private imeAttached: boolean = false;
  private imeFocusGen: number = 0;
  private imeSuppressChange: boolean = false;
  private imeSentinel: string = IME_SENTINEL_PRIMARY;
  private imeController: TextInputController = new TextInputController();
  @State private imeText: string = '';
  private imePrevText: string = '';

  // Native iOS <-> HarmonyOS bridge state (1-process Standalone App mode)
  private guestDataRoot: string = '';
  private nativeBridgeTimer: number = -1;
  private shareBusy: boolean = false;
  private docPickerBusy: boolean = false;
  private photoPickerBusy: boolean = false;
  private permBusy: boolean = false;
  private lastGuestPasteboardSeq: number = 0;
  private lastHostPasteboardText: string = '';
  private lastHostPasteboardCheckMs: number = 0;
  private pendingIncomingOpenUrl: string = '';

  // In-App Browser / OAuth Popup Sheet (SFSafariViewController & ASWebAuthenticationSession)
  @State private webSheetVisible: boolean = false;
  @State private webSheetUrl: string = '';
  @State private webSheetDisplayUrl: string = '';
  @State private webSheetTitle: string = '';
  @State private webSheetProgress: number = 0;
  @State private webSheetCanGoBack: boolean = false;
  @State private webSheetCanGoForward: boolean = false;
  @State private webSheetIsAuth: boolean = false;
  private webSheetReqId: number = 0;
  private webSheetCallbackScheme: string = '';
  private webSheetController: webview.WebviewController = new webview.WebviewController();
  private webSheetAttached: boolean = false;

  private stripImeSentinels(text: string): string {
    return text.split(IME_SENTINEL_PRIMARY).join('').split(IME_SENTINEL_ALT).join('');
  }

  private hasImeSentinel(text: string): boolean {
    return text.indexOf(IME_SENTINEL_PRIMARY) >= 0 || text.indexOf(IME_SENTINEL_ALT) >= 0;
  }

  private armImeSentinel(): void {
    this.imeSentinel = this.imeSentinel === IME_SENTINEL_PRIMARY ? IME_SENTINEL_ALT : IME_SENTINEL_PRIMARY;
    this.imeSuppressChange = true;
    this.imeText = this.imeSentinel;
    try {
      this.imeController.caretPosition(this.imeSentinel.length);
    } catch (_) {}
  }

  private syncGuestIme(): void {
    if (this.managedHandle <= 0 || this.isProjectedMode) return;
    const pollGen = this.imeFocusGen;
    let focused = false;
    try {
      focused = this.ensureRuntime().getGuestSessionTextFocus?.(this.managedHandle) ?? false;
    } catch (_) {
      return;
    }
    if (pollGen !== this.imeFocusGen) return;
    if (focused && !this.imeAttached) {
      this.imeFocusGen += 1;
      const attachGen = this.imeFocusGen;
      this.imeAttached = true;
      this.imePrevText = '';
      this.armImeSentinel();
      try {
        this.getUIContext().getFocusController().requestFocus('guestImeInput');
        try {
          this.imeController.caretPosition(this.imeSentinel.length);
        } catch (_) {}
        hilog.info(0x484d, 'AppRunner', 'IME requested focus for guestImeInput');
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'IME requestFocus failed: %{public}s', String(err));
        if (this.imeFocusGen === attachGen) {
          this.imeAttached = false;
          this.imeSuppressChange = false;
        }
      }
    } else if (!focused && this.imeAttached) {
      this.imeFocusGen += 1;
      this.imeAttached = false;
      this.imePrevText = '';
      this.imeSuppressChange = false;
      try {
        this.getUIContext().getFocusController().clearFocus();
      } catch (_) {}
    }
  }

  private stopGuestIme(): void {
    this.imeFocusGen += 1;
    if (this.imePollTimer >= 0) {
      clearInterval(this.imePollTimer);
      this.imePollTimer = -1;
    }
    this.imePrevText = '';
    this.imeSuppressChange = false;
    if (this.imeAttached) {
      this.imeAttached = false;
      try {
        this.getUIContext().getFocusController().clearFocus();
      } catch (_) {}
    }
  }

  private formatElapsedMs(ms: number): string {
    const clamped = Math.max(0, Math.round(ms));
    if (clamped >= 1000) {
      return `${(clamped / 1000).toFixed(2)} s`;
    }
    return `${clamped} ms`;
  }

  private startLaunchTimer(): void {
    this.stopLaunchTimer();
    this.launchStartMs = Date.now();
    this.launchElapsedText = '0 ms';
    this.launchElapsedTimer = setInterval(() => {
      if (this.frameVisible) {
        this.stopLaunchTimer();
        return;
      }
      this.launchElapsedText = this.formatElapsedMs(Date.now() - this.launchStartMs);
    }, 50);
  }

  private stopLaunchTimer(): void {
    if (this.launchElapsedTimer >= 0) {
      clearInterval(this.launchElapsedTimer);
      this.launchElapsedTimer = -1;
    }
  }

  private updateBootStatusFromRaw(parsed: Record<string, Object>): void {
    if (this.frameVisible) return;
    const glesActive = parsed['glesActive'] === true;
    const appExecuted = parsed['appExecuted'] === true;
    const dyldEntryNs = typeof parsed['dyldEntryNs'] === 'number' ? parsed['dyldEntryNs'] as number : 0;
    const dataFaultLoaded = typeof parsed['dataFaultLoaded'] === 'number' ? parsed['dataFaultLoaded'] as number : 0;
    const liveMetalTextures = typeof parsed['liveMetalTextures'] === 'number' ? parsed['liveMetalTextures'] as number : 0;
    const liveMetalPipelines = typeof parsed['liveMetalPipelines'] === 'number' ? parsed['liveMetalPipelines'] as number : 0;
    const scenePaints = typeof parsed['scenePaints'] === 'number' ? parsed['scenePaints'] as number : 0;
    const sceneReady = parsed['sceneFrameObserverReady'] === true;
    const windowPtr = typeof parsed['window'] === 'string' ? parsed['window'] as string : '';
    const hasWindow = windowPtr.length > 0 && windowPtr !== '0x0';

    if (glesActive) {
      this.rendererStatus = dataFaultLoaded > 0 ? `初始化 OpenGL ES · ${dataFaultLoaded} 页` : '初始化 OpenGL ES';
    } else if (liveMetalPipelines > 0 || liveMetalTextures > 0 || scenePaints > 0) {
      const parts: string[] = [];
      if (liveMetalPipelines > 0) parts.push(`管线 ${liveMetalPipelines}`);
      if (liveMetalTextures > 0) parts.push(`纹理 ${liveMetalTextures}`);
      this.rendererStatus = parts.length > 0 ? `渲染首帧 · ${parts.join(' · ')}` : '渲染首帧';
    } else if (hasWindow || sceneReady) {
      this.rendererStatus = dataFaultLoaded > 0 ? `创建窗口场景 · ${dataFaultLoaded} 页` : '创建窗口场景';
    } else if (appExecuted) {
      this.rendererStatus = dataFaultLoaded > 0 ? `初始化应用 · ${dataFaultLoaded} 页` : '初始化应用';
    } else if (dyldEntryNs > 0) {
      this.rendererStatus = dataFaultLoaded > 0 ? `链接系统库 · ${dataFaultLoaded} 页` : '链接系统库';
    } else {
      this.rendererStatus = '映射共享缓存';
    }
  }

  private syncGuestStatusBarFromRaw(rawState: string): void {
    try {
      const parsed = JSON.parse(rawState) as Record<string, Object>;
      if ((parsed['finished'] === true || parsed['stopRequested'] === true) && !this.guestExitHandled) {
        this.guestExitHandled = true;
        const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
        hilog.info(0x484d, 'AppRunner', 'Guest exited cleanly; terminating host ability');
        hostContext?.terminateSelf().catch(() => {});
        return;
      }
      this.updateBootStatusFromRaw(parsed);
      const glesActive = parsed['glesActive'] === true;
      if (glesActive !== this.glesOverlayActive) {
        this.glesOverlayActive = glesActive;
        if (glesActive && !this.frameVisible) {
          this.frameVisible = true;
          this.stopLaunchTimer();
        }
        hilog.info(0x484d, 'AppRunner', 'glesOverlayActive=%{public}d handle=%{public}d',
          glesActive ? 1 : 0, this.managedHandle);
      }
      const hidden = typeof parsed['statusBarHidden'] === 'number' ? parsed['statusBarHidden'] as number : -1;
      const style = typeof parsed['statusBarStyle'] === 'number' ? parsed['statusBarStyle'] as number : -1;
      const orientMask = typeof parsed['orientationMask'] === 'number' ? parsed['orientationMask'] as number : 0;
      const nextHidden = hidden >= 0 ? hidden : this.lastStatusBarHidden;
      const nextStyle = style >= 0 ? style : this.lastStatusBarStyle;
      const hiddenChanged = nextHidden !== this.lastStatusBarHidden && nextHidden >= 0;
      const styleChanged = nextStyle !== this.lastStatusBarStyle && nextStyle >= 0;
      const orientChanged = orientMask > 0 && orientMask !== this.lastOrientationMask;
      if (!hiddenChanged && !styleChanged && !orientChanged) return;
      this.lastStatusBarHidden = nextHidden;
      this.lastStatusBarStyle = nextStyle;
      if (orientChanged) this.lastOrientationMask = orientMask;
      const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      if (!hostContext) return;
      const contentColor = nextStyle === 1 ? '#FFFFFF' :
        (nextStyle === 3 ? '#000000' : (this.guestInterfaceStyle === 2 ? '#FFFFFF' : '#000000'));
      window.getLastWindow(hostContext).then((win: window.Window) => {
        if (hiddenChanged) {
          const bars: Array<'status' | 'navigation'> = nextHidden === 1 ? ['navigation'] : ['status', 'navigation'];
          win.setWindowSystemBarEnable(bars).catch(() => {});
        }
        if (styleChanged || (hiddenChanged && nextHidden === 0)) {
          win.setWindowSystemBarProperties({
            statusBarColor: '#00000000',
            statusBarContentColor: contentColor
          }).catch(() => {});
        }
        if (orientChanged) {
          const hasPortrait = (orientMask & 0x06) !== 0;
          const hasLandscape = (orientMask & 0x18) !== 0;
          let preferred = window.Orientation.PORTRAIT;
          if (hasLandscape && !hasPortrait) {
            preferred = (orientMask & 0x18) === 0x18 ? window.Orientation.AUTO_ROTATION_LANDSCAPE :
              ((orientMask & 0x10) !== 0 ? window.Orientation.LANDSCAPE : window.Orientation.LANDSCAPE_INVERTED);
          } else if (hasPortrait && !hasLandscape) {
            preferred = (orientMask & 0x06) === 0x06 ? window.Orientation.AUTO_ROTATION_PORTRAIT :
              ((orientMask & 0x02) !== 0 ? window.Orientation.PORTRAIT : window.Orientation.PORTRAIT_INVERTED);
          } else if (hasPortrait && hasLandscape) {
            preferred = window.Orientation.AUTO_ROTATION_RESTRICTED;
          }
          win.setPreferredOrientation(preferred).catch(() => {});
        }
      }).catch(() => {});
    } catch (_) {}
  }

  private async preOrientFromInfoPlist(appDirectory: string): Promise<boolean> {
    try {
      const plistPath = `${appDirectory}/Info.plist`;
      if (!fs.accessSync(plistPath)) return false;
      const stat = fs.statSync(plistPath);
      const readLen = Math.min(stat.size, 65536);
      if (readLen <= 0) return false;
      const file = fs.openSync(plistPath, fs.OpenMode.READ_ONLY);
      const buf = new ArrayBuffer(readLen);
      const n = fs.readSync(file.fd, buf);
      fs.closeSync(file);
      const bytes = new Uint8Array(buf, 0, n);
      let text = '';
      for (let i = 0; i < bytes.length; i++) {
        const c = bytes[i];
        text += (c >= 32 && c < 127) ? String.fromCharCode(c) : ' ';
      }
      const keyIdx = text.indexOf('UISupportedInterfaceOrientations');
      if (keyIdx < 0) return false;
      if (text.indexOf('UIInterfaceOrientationPortrait') >= 0) return false;
      const landIdx = text.indexOf('UIInterfaceOrientationLandscape', keyIdx);
      if (landIdx < 0) return false;
      const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      if (!hostContext) return false;
      const win = await window.getLastWindow(hostContext);
      await win.setPreferredOrientation(window.Orientation.AUTO_ROTATION_LANDSCAPE);
      this.lastOrientationMask = 24;
      for (let wait = 0; wait < 20; wait++) {
        if (this.surfaceWidth > this.surfaceHeight) break;
        await new Promise<void>((resolve) => { setTimeout(() => resolve(), 25); });
      }
      return true;
    } catch (_) {
      return false;
    }
  }

  aboutToDisappear(): void {
    this.stopLaunchTimer();
    this.stopGuestIme();
    this.stopNativeBridgePoller();
    if (this.managedStateTimer >= 0) clearInterval(this.managedStateTimer);
    this.managedStateTimer = -1;
    if (this.projectedStatusTimer >= 0) clearInterval(this.projectedStatusTimer);
    this.projectedStatusTimer = -1;
    if (this.projectedOrientTimer >= 0) clearInterval(this.projectedOrientTimer);
    this.projectedOrientTimer = -1;
    this.releaseProjectedWindow();
    this.releaseSplashImages();
  }

  onBackPress(): boolean {
    if (this.webSheetVisible) {
      if (this.webSheetAttached) {
        try {
          if (this.webSheetController.accessBackward()) {
            this.webSheetController.backward();
            this.refreshWebSheetNavState();
            return true;
          }
        } catch (_) {}
      }
      this.dismissWebSheet(true, '');
      return true;
    }
    return false;
  }

  private getBridgeRuntime(): NativeBridgeRuntimeExports | undefined {
    return this.runtime as NativeBridgeRuntimeExports | undefined;
  }

  private captureAndDeliverWantOpenUrl(): void {
    const params = this.currentWant?.parameters;
    const rawParam = params?.['openUrl'];
    const paramUrl = rawParam !== undefined ? String(rawParam).trim() : '';
    const uriUrl = this.currentWant?.uri ? String(this.currentWant.uri).trim() : '';
    const incomingUrl = paramUrl.length > 0 ? paramUrl : uriUrl;
    if (incomingUrl.length > 0) {
      this.pendingIncomingOpenUrl = incomingUrl;
    }
    if (this.pendingIncomingOpenUrl.length > 0 && this.managedHandle > 0 && !this.isProjectedMode) {
      const url = this.pendingIncomingOpenUrl;
      this.pendingIncomingOpenUrl = '';
      try {
        this.ensureRuntime().postGuestSessionOpenUrl(this.managedHandle, url);
        hilog.info(0x484d, 'AppRunner', 'Delivered incoming openUrl to guest handle=%{public}d url=%{public}s',
          this.managedHandle, url);
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'postGuestSessionOpenUrl failed: %{public}s', String(err));
      }
    }
  }

  private syncHostPasteboardToGuest(): void {
    const rt = this.getBridgeRuntime();
    if (!rt || !rt.setGuestPasteboardText) return;
    try {
      const text = readSystemPasteboardText();
      if (text.length > 0 && text !== this.lastHostPasteboardText) {
        this.lastHostPasteboardText = text;
        rt.setGuestPasteboardText(text);
      }
    } catch (_) {}
  }

  private syncGuestPasteboardToHost(): void {
    const rt = this.getBridgeRuntime();
    if (!rt || !rt.getGuestPasteboardState) return;
    try {
      const state = rt.getGuestPasteboardState();
      if (state && state.guestSeq > this.lastGuestPasteboardSeq) {
        this.lastGuestPasteboardSeq = state.guestSeq;
        this.lastHostPasteboardText = state.text;
        writeSystemPasteboardText(state.text);
      }
    } catch (_) {}
  }

  private startNativeBridgePoller(): void {
    this.stopNativeBridgePoller();
    this.syncHostPasteboardToGuest();
    this.captureAndDeliverWantOpenUrl();
    this.nativeBridgeTimer = setInterval(() => {
      this.pollNativeBridges();
    }, 150);
  }

  private stopNativeBridgePoller(): void {
    if (this.nativeBridgeTimer >= 0) {
      clearInterval(this.nativeBridgeTimer);
      this.nativeBridgeTimer = -1;
    }
  }

  private pollNativeBridges(): void {
    if (this.managedHandle <= 0 || this.isProjectedMode) return;
    const rt = this.getBridgeRuntime();
    if (!rt) return;
    const handle = this.managedHandle;
    const hostCtx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;

    // 1. Outbound URLs / cross-app links (UIApplication.openURL: / LSApplicationWorkspace)
    if (rt.pollGuestSessionOutboundRoute) {
      try {
        const rawRoute = rt.pollGuestSessionOutboundRoute(handle);
        if (rawRoute && rawRoute.length > 0) {
          const route = JSON.parse(rawRoute) as OutboundRoutePayload;
          const url = route.url ?? '';
          const bid = route.bundleId ?? '';
          if (url.length > 0 || bid.length > 0) {
            dispatchOutboundUrl(hostCtx, url, bid);
          }
        }
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'pollGuestSessionOutboundRoute error: %{public}s', String(err));
      }
    }

    // 2. In-App Web / OAuth Sheet (SFSafariViewController / ASWebAuthenticationSession)
    if (!this.webSheetVisible && rt.pollGuestSessionWebSheet) {
      try {
        const rawSheet = rt.pollGuestSessionWebSheet(handle);
        if (rawSheet && rawSheet.length > 0) {
          const req = JSON.parse(rawSheet) as WebSheetPollPayload;
          const targetUrl = (req.url ?? '').trim();
          if (req.id > 0 && targetUrl.length > 0) {
            this.openWebSheet(req.id, targetUrl, (req.callbackScheme ?? '').trim().toLowerCase(), Boolean(req.isAuth));
          }
        }
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'pollGuestSessionWebSheet error: %{public}s', String(err));
      }
    }

    // 3. System Share Sheet (UIActivityViewController)
    if (!this.shareBusy) {
      try {
        const rawShare = rt.pollGuestSessionShare(handle);
        if (rawShare && rawShare.length > 0) {
          const req = JSON.parse(rawShare) as SharePollPayload;
          if (req.id > 0) {
            this.shareBusy = true;
            const items = req.items ?? [];
            presentHarmonyShareSheet(hostCtx, items).then((completed: boolean) => {
              try {
                rt.postGuestSessionShareResult(handle, req.id, completed);
              } catch (_) {}
            }).catch(() => {
              try {
                rt.postGuestSessionShareResult(handle, req.id, false);
              } catch (_) {}
            }).finally(() => {
              this.shareBusy = false;
            });
          }
        }
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'pollGuestSessionShare error: %{public}s', String(err));
      }
    }

    // 4. Local Document / File Picker (UIDocumentPickerViewController / UIDocumentBrowserViewController)
    if (!this.docPickerBusy) {
      try {
        const rawPicker = rt.pollGuestSessionDocumentPicker(handle);
        if (rawPicker && rawPicker.length > 0) {
          const req = JSON.parse(rawPicker) as DocPickerPollPayload;
          if (req.id > 0) {
            this.docPickerBusy = true;
            const dataRoot = (req.dataRoot && req.dataRoot.length > 0) ? req.dataRoot : this.guestDataRoot;
            presentHarmonyDocumentPicker(hostCtx, Boolean(req.multiple), dataRoot, req.id).then((paths: Array<string>) => {
              try {
                rt.postGuestSessionDocumentPickerResult(handle, req.id, paths.length === 0, JSON.stringify(paths));
              } catch (_) {}
            }).catch(() => {
              try {
                rt.postGuestSessionDocumentPickerResult(handle, req.id, true, '[]');
              } catch (_) {}
            }).finally(() => {
              this.docPickerBusy = false;
            });
          }
        }
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'pollGuestSessionDocumentPicker error: %{public}s', String(err));
      }
    }

    // 5. HarmonyOS Device Photo Gallery Picker (PHPickerViewController / UIImagePickerController)
    if (!this.photoPickerBusy && rt.pollGuestSessionPhotoPicker && rt.postGuestSessionPhotoPickerResult) {
      try {
        const rawPhoto = rt.pollGuestSessionPhotoPicker(handle);
        if (rawPhoto && rawPhoto.length > 0) {
          const req = JSON.parse(rawPhoto) as PhotoPickerPollPayload;
          if (req.id > 0) {
            this.photoPickerBusy = true;
            const dataRoot = (req.dataRoot && req.dataRoot.length > 0) ? req.dataRoot : this.guestDataRoot;
            let limit = 1;
            if (typeof req.maxCount === 'number' && req.maxCount > 0) {
              limit = req.maxCount;
            } else if (typeof req.selectionLimit === 'number') {
              limit = req.selectionLimit === 0 ? 9 : Math.max(1, req.selectionLimit);
            } else if (req.multiple === true) {
              limit = 9;
            }
            const mediaType = req.mediaType ?? (req.kind === 'phpicker' ? 'all' : 'image');
            presentHarmonyPhotoPicker(limit, mediaType, dataRoot, req.id)
              .then((paths: Array<string>) => {
                try {
                  rt.postGuestSessionPhotoPickerResult?.(handle, req.id, paths.length === 0, JSON.stringify(paths));
                } catch (_) {}
              })
              .catch(() => {
                try {
                  rt.postGuestSessionPhotoPickerResult?.(handle, req.id, true, '[]');
                } catch (_) {}
              })
              .finally(() => {
                this.photoPickerBusy = false;
              });
          }
        }
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'pollGuestSessionPhotoPicker error: %{public}s', String(err));
      }
    }

    // 6. HarmonyOS Runtime Permission Bridge (camera, microphone, photos, location, bluetooth)
    if (!this.permBusy && rt.pollGuestSessionPermission && rt.postGuestSessionPermissionResult) {
      try {
        const rawPerm = rt.pollGuestSessionPermission(handle);
        if (rawPerm && rawPerm.length > 0) {
          const req = JSON.parse(rawPerm) as PermissionPollPayload;
          const permKey = (req.permission ?? '').trim();
          if (req.id > 0 && permKey.length > 0) {
            this.permBusy = true;
            requestHarmonyPermission(hostCtx, permKey).then((granted: boolean) => {
              try {
                rt.postGuestSessionPermissionResult?.(handle, req.id, granted, granted ? 1 : 0);
              } catch (_) {}
            }).catch(() => {
              try {
                rt.postGuestSessionPermissionResult?.(handle, req.id, false, 0);
              } catch (_) {}
            }).finally(() => {
              this.permBusy = false;
            });
          }
        }
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'pollGuestSessionPermission error: %{public}s', String(err));
      }
    }

    // 7. Bidirectional HarmonyOS System Pasteboard <-> UIPasteboard sync
    this.syncGuestPasteboardToHost();
    const now = Date.now();
    if (this.guestActive && now - this.lastHostPasteboardCheckMs >= 1000) {
      this.lastHostPasteboardCheckMs = now;
      this.syncHostPasteboardToGuest();
    }
  }

  private openWebSheet(reqId: number, url: string, callbackScheme: string, isAuth: boolean): void {
    this.webSheetReqId = reqId;
    this.webSheetCallbackScheme = callbackScheme;
    this.webSheetIsAuth = isAuth;
    this.webSheetUrl = url;
    this.webSheetDisplayUrl = url;
    this.webSheetTitle = isAuth ? '安全登录' : '';
    this.webSheetProgress = 10;
    this.webSheetCanGoBack = false;
    this.webSheetCanGoForward = false;
    this.webSheetAttached = false;
    this.webSheetController = new webview.WebviewController();
    this.webSheetVisible = true;
    hilog.info(0x484d, 'AppRunner', 'Opened In-App WebSheet id=%{public}d auth=%{public}d scheme=%{public}s url=%{public}s',
      reqId, isAuth ? 1 : 0, callbackScheme, url);
  }

  private dismissWebSheet(cancelled: boolean, callbackUrl: string): void {
    const reqId = this.webSheetReqId;
    this.webSheetVisible = false;
    this.webSheetReqId = 0;
    this.webSheetUrl = '';
    this.webSheetDisplayUrl = '';
    this.webSheetTitle = '';
    this.webSheetCallbackScheme = '';
    this.webSheetIsAuth = false;
    this.webSheetProgress = 0;
    this.webSheetAttached = false;
    if (reqId > 0 && this.managedHandle > 0) {
      try {
        this.getBridgeRuntime()?.postGuestSessionWebSheetResult?.(this.managedHandle, reqId, cancelled, callbackUrl);
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'postGuestSessionWebSheetResult failed: %{public}s', String(err));
      }
    }
  }

  private refreshWebSheetNavState(): void {
    if (!this.webSheetAttached) return;
    try {
      this.webSheetCanGoBack = this.webSheetController.accessBackward();
      this.webSheetCanGoForward = this.webSheetController.accessForward();
    } catch (_) {}
  }

  private formatWebSheetHost(rawUrl: string): string {
    const trimmed = rawUrl.trim();
    if (trimmed.length === 0) return '';
    const schemeEnd = trimmed.indexOf('://');
    if (schemeEnd < 0) return trimmed;
    const rest = trimmed.substring(schemeEnd + 3);
    const slashIdx = rest.indexOf('/');
    const host = slashIdx >= 0 ? rest.substring(0, slashIdx) : rest;
    return host.length > 0 ? host : trimmed;
  }

  private handleWebSheetUrlIntercept(url: string): boolean {
    const trimmed = url.trim();
    if (trimmed.length === 0) return false;
    const colonIdx = trimmed.indexOf(':');
    if (colonIdx <= 0) return false;
    const scheme = trimmed.substring(0, colonIdx).toLowerCase();
    if (scheme === 'http' || scheme === 'https' || scheme === 'about' ||
        scheme === 'blob' || scheme === 'data' || scheme === 'javascript' ||
        scheme === 'ws' || scheme === 'wss') {
      return false;
    }
    hilog.info(0x484d, 'AppRunner', 'WebSheet intercepted custom scheme=%{public}s expected=%{public}s url=%{public}s',
      scheme, this.webSheetCallbackScheme, trimmed);
    if ((this.webSheetCallbackScheme.length > 0 && scheme === this.webSheetCallbackScheme) || this.webSheetIsAuth) {
      if (this.managedHandle > 0) {
        try {
          this.ensureRuntime().postGuestSessionOpenUrl(this.managedHandle, trimmed);
        } catch (_) {}
      }
      this.dismissWebSheet(false, trimmed);
      return true;
    }
    const hostCtx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
    dispatchOutboundUrl(hostCtx, trimmed, '');
    return true;
  }

  private resolveIosRootDir(filesDir: string): string {
    const candidates: string[] = [
      `${filesDir}/ios-root`,
      '/data/storage/el2/base/files/ios-root',
    ];
    for (const dir of candidates) {
      try {
        if (fs.accessSync(`${dir}/sbin/launchd`)) {
          return dir;
        }
      } catch (_) {}
    }
    return `${filesDir}/ios-root`;
  }

  private ensureVpmBootedAndOpenProjectedApp(): void {
    const runtime = this.ensureRuntime();
    if (!runtime.startIosSimulator) {
      this.rendererStatus = '当前运行时不支持模拟器投影';
      return;
    }
    let alreadyRunning = false;
    let alreadyBooting = false;
    let initialFrames = 0;
    try {
      const raw = runtime.getIosSimulatorStatus?.() ?? '';
      if (raw.length > 0) {
        const st = JSON.parse(raw) as Record<string, Object>;
        alreadyRunning = st['running'] === true;
        alreadyBooting = st['booting'] === true;
        if (typeof st['presentedFrames'] === 'number') {
          initialFrames = st['presentedFrames'] as number;
        }
      }
    } catch (_) {}

    if (!alreadyRunning && !alreadyBooting && !this.projectedVpmRequested) {
      this.projectedVpmRequested = true;
      const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      const filesDir = ctx?.getApplicationContext()?.filesDir ?? '/data/storage/el2/base/files';
      const iosRoot = this.resolveIosRootDir(filesDir);
      let ppi = 458;
      try {
        const d = display.getDefaultDisplaySync();
        if (d.densityDPI > 0) ppi = Math.round(d.densityDPI);
      } catch (_) {}
      try {
        runtime.startIosAppBridgeServer?.(iosRoot, `${filesDir}/guest-icons`);
      } catch (_) {}
      this.rendererStatus = '正在启动 iOS 系统环境…';
      const res = runtime.startIosSimulator(
        iosRoot,
        filesDir,
        this.surfaceWidth > 0 ? this.surfaceWidth : 1284,
        this.surfaceHeight > 0 ? this.surfaceHeight : 2778,
        ppi,
        120
      );
      if (!res.success) {
        this.rendererStatus = `系统启动失败：${res.error}`;
        hilog.error(0x484d, 'AppRunner', 'Projected VPM startIosSimulator failed: %{public}s', res.error);
        return;
      }
    }

    if (this.projectedBundleId.length > 0) {
      runtime.openIosSimulatorApp?.(this.projectedBundleId);
      hilog.info(0x484d, 'AppRunner', 'Requested VPM openIosSimulatorApp bundleId=%{public}s', this.projectedBundleId);
    }

    this.startProjectedOrientationPoller();

    if (initialFrames > 0) {
      this.frameVisible = true;
      this.stopLaunchTimer();
      return;
    }

    if (this.projectedStatusTimer < 0) {
      this.startLaunchTimer();
      this.projectedStatusTimer = setInterval(() => {
        try {
          const raw = this.runtime?.getIosSimulatorStatus?.() ?? '';
          if (!raw) return;
          const st = JSON.parse(raw) as Record<string, Object>;
          const frames = typeof st['presentedFrames'] === 'number' ? st['presentedFrames'] as number : 0;
          const bootErr = typeof st['bootError'] === 'string' ? st['bootError'] as string : '';
          if (bootErr.length > 0) {
            this.rendererStatus = `启动失败：${bootErr}`;
            return;
          }
          if (frames > 0) {
            this.frameVisible = true;
            this.stopLaunchTimer();
            clearInterval(this.projectedStatusTimer);
            this.projectedStatusTimer = -1;
          } else if (st['unpackingRoot'] === true) {
            this.rendererStatus = '正在解压 iOS 系统环境…';
          } else {
            this.rendererStatus = `正在启动 ${this.appName}…`;
          }
        } catch (_) {}
      }, 150);
    }
  }

  private startProjectedOrientationPoller(): void {
    if (this.projectedOrientTimer >= 0) {
      return;
    }
    this.projectedOrientTimer = setInterval(() => {
      if (!this.isProjectedMode || !this.guestActive) {
        return;
      }
      try {
        const rt = this.runtime as ProjectedBrightnessRuntime | undefined;
        const br = rt?.getIosSimulatorBrightness?.();
        const guestLandscape = Boolean(br && br.landscape);
        if (guestLandscape !== this.lastProjectedLandscape) {
          this.lastProjectedLandscape = guestLandscape;
          const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
          if (ctx) {
            const target = guestLandscape
              ? window.Orientation.LANDSCAPE
              : window.Orientation.PORTRAIT;
            window.getLastWindow(ctx).then((win: window.Window) => {
              hilog.info(0x484d, 'AppRunner',
                'Projected setPreferredOrientation -> %{public}d (guestLandscape=%{public}s)',
                target, String(guestLandscape));
              win.setPreferredOrientation(target).catch((err: Error) => {
                hilog.warn(0x484d, 'AppRunner', 'Projected setPreferredOrientation failed: %{public}s', String(err));
              });
            }).catch(() => {});
          }
        }
      } catch (_) {}
    }, 250);
  }

  private syncProjectedModeFromWant(): boolean {
    const parameters = this.currentWant?.parameters;
    const rawPid = parameters?.simulatorProjectedPid;
    if (typeof rawPid === 'number' && Number.isFinite(rawPid) && rawPid > 0) {
      this.isProjectedMode = true;
      this.projectedPid = Math.trunc(rawPid);
      const rawBid = parameters?.bundleId ?? parameters?.targetBundleId;
      this.projectedBundleId = rawBid ? String(rawBid) : this.bundleId;
      this.bundleId = this.projectedBundleId;
      this.frameVisible = true;
      this.splashSpec = null;
      return true;
    }
    const rawBid = parameters?.bundleId ?? parameters?.targetBundleId;
    const bidStr = rawBid ? String(rawBid) : '';
    const explicitProj = parameters?.simulatorProjectedApp === true || parameters?.simulatorProjectedApp === 'true';
    const launchReason = parameters?.['ohos.params.launchReasonMessage'] ? String(parameters['ohos.params.launchReasonMessage']) : '';
    const isStandaloneShortcut = parameters?.standalone === true || launchReason === 'ReasonMessage_DesktopShortcut';
    if (explicitProj || (!isStandaloneShortcut && bidStr.length > 0)) {
      this.isProjectedMode = true;
      this.projectedPid = 0;
      this.projectedBundleId = bidStr;
      if (bidStr.length > 0) this.bundleId = bidStr;
      this.splashSpec = null;
      return true;
    }
    if (bidStr.length > 0) {
      this.bundleId = bidStr;
    }
    return false;
  }

  private releaseProjectedWindow(): void {
    if (this.projectedPid <= 0 && this.projectedHandle <= 0) return;
    try {
      const runtime = this.runtime;
      if (this.projectedPid > 0) {
        runtime?.detachIosSimulatorAppWindow?.(this.projectedPid);
      }
      if (this.projectedHandle > 0) {
        runtime?.destroyProjectedWindow?.(this.projectedHandle);
      }
    } catch (_) {}
    this.projectedHandle = 0;
  }

  private allocateProjectedFinger(pointerId: number, create: boolean): number {
    for (let i = 0; i < this.projectedFingerSlots.length; i++) {
      if (this.projectedFingerSlots[i] === pointerId) return i;
    }
    if (!create) return -1;
    for (let i = 0; i < this.projectedFingerSlots.length; i++) {
      if (this.projectedFingerSlots[i] === undefined) {
        this.projectedFingerSlots[i] = pointerId;
        return i;
      }
    }
    this.projectedFingerSlots[0] = pointerId;
    return 0;
  }

  private loadSplash(): void {
    try {
      const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      if (!hostContext) return;
      const raw = hostContext.resourceManager.getRawFileContentSync('target/splash.json');
      const text = util.TextDecoder.create('utf-8').decodeToString(raw);
      const spec = JSON.parse(text) as SplashSpec;
      if (!spec || !spec.backgroundColor) return;
      const imgs = new Map<string, image.PixelMap>();
      const loadImg = (path?: string): void => {
        if (!path || imgs.has(path)) return;
        try {
          const bytes = hostContext.resourceManager.getRawFileContentSync(path);
          const buf = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
          const src = image.createImageSource(buf);
          const pm = src.createPixelMapSync();
          src.release().catch(() => {});
          imgs.set(path, pm);
        } catch (err) {
          hilog.warn(0x484d, 'AppRunner', 'Splash image load failed %{public}s: %{public}s', path, String(err));
        }
      };
      if (spec.elements) {
        for (const el of spec.elements) {
          if (el.kind === 'image') {
            loadImg(el.file);
            loadImg(el.fileDark);
          }
        }
      }
      this.releaseSplashImages();
      this.splashImages = imgs;
      this.splashSpec = spec;
    } catch (_) {
      // No target/splash.json — fall back to default launch overlay.
    }
  }

  private releaseSplashImages(): void {
    this.splashImages.forEach((pm: image.PixelMap) => {
      try {
        pm.release().catch(() => {});
      } catch (_) {}
    });
    this.splashImages.clear();
  }

  private isSplashDark(): boolean {
    return this.guestInterfaceStyle === 2;
  }

  private splashObjectFit(mode?: string): ImageFit {
    if (mode === 'fill') return ImageFit.Fill;
    if (mode === 'cover') return ImageFit.Cover;
    return ImageFit.Contain;
  }

  private getSplashPixelMap(el: SplashElementSpec): image.PixelMap | undefined {
    if (this.isSplashDark() && el.fileDark) {
      const darkPm = this.splashImages.get(el.fileDark);
      if (darkPm) return darkPm;
    }
    if (el.file) {
      return this.splashImages.get(el.file);
    }
    return undefined;
  }
  private safeAreaChanged(): void {
    if (this.managedHandle > 0) this.runtime?.setGuestSessionSafeArea(this.managedHandle, this.safeTop, this.safeLeft, this.safeBottom, this.safeRight);
    else if (!this.managedTarget) this.runtime?.setGuestSafeArea(this.safeTop, this.safeLeft, this.safeBottom, this.safeRight);
  }
  private guestInterfaceStyleChanged(): void {
    if (this.managedHandle > 0) {
      this.runtime?.setGuestSessionInterfaceStyle(this.managedHandle, this.guestInterfaceStyle);
    } else if (!this.managedTarget) {
      this.runtime?.setGuestInterfaceStyle(this.guestInterfaceStyle);
    }
  }
  private launchStarted: boolean = false;
  private restartGeneration: number = 0;
  private framePolling: boolean = false;

  private guestActiveChanged(): void {
    if (this.isProjectedMode) {
      if (this.guestActive && this.projectedHandle > 0) {
        this.attachRenderSurface(true);
        this.ensureRuntime().setActiveProjectedWindow?.(this.projectedHandle);
        this.startProjectedOrientationPoller();
        if (this.projectedBundleId.length > 0) {
          this.ensureRuntime().openIosSimulatorApp?.(this.projectedBundleId);
        }
      }
      hilog.info(0x484d, 'AppRunner', 'Projected window visibility=%{public}d handle=%{public}d bundleId=%{public}s',
        this.guestActive ? 1 : 0, this.projectedHandle, this.projectedBundleId);
      return;
    }
    if (this.managedTarget) {
      if (this.managedHandle > 0) {
        if (this.guestActive) {
          this.attachRenderSurface(true);
          this.syncHostPasteboardToGuest();
        }
        this.ensureRuntime().setGuestSessionVisible(this.managedHandle, this.guestActive);
      }
      hilog.info(0x484d, 'AppRunner', 'Managed guest visibility=%{public}d handle=%{public}d', this.guestActive ? 1 : 0, this.managedHandle);
      return;
    }
    if (this.guestActive) return;
    try {
      this.ensureRuntime().cancelDiagnostics();
      hilog.info(0x484d, 'AppRunner', 'Guest suspended in background; diagnostics cancelled, frame state retained');
    } catch (error) {
      hilog.warn(0x484d, 'AppRunner', 'Guest suspend failed: %{public}s', String(error));
    }
  }

  private targetAppChanged(): void {
    const parameters = this.currentWant?.parameters;
    const nextName = parameters?.appName ? String(parameters.appName) : this.appName;
    const nextBundle = parameters?.bundleId ? String(parameters.bundleId) :
      (parameters?.targetBundleId ? String(parameters.targetBundleId) : this.bundleId);
    if (this.syncProjectedModeFromWant()) {
      this.appName = nextName;
      if (this.surfaceReady) {
        this.attachRenderSurface(true);
        if (this.projectedHandle > 0 && this.guestActive) {
          this.ensureRuntime().setActiveProjectedWindow?.(this.projectedHandle);
        }
        this.ensureVpmBootedAndOpenProjectedApp();
      }
      return;
    }
    if (this.launchStarted && nextBundle === this.bundleId) {
      this.appName = nextName;
      this.captureAndDeliverWantOpenUrl();
      // Explicit CLI diagnostic request; sample this existing guest once.
      if (parameters?.sampleRoot === true && this.managedHandle > 0) {
        hilog.info(0x484d, 'ManagedGuestState', '%{public}s',
          this.ensureRuntime().getGuestSessionState(this.managedHandle, true));
      }
      return;
    }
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
      if (this.isProjectedMode) {
        this.runtime = loadRuntime(cacheLibraryName);
      } else if (this.currentWant?.parameters?.managedGuest !== false && this.currentWant?.parameters?.privateGuest !== true) {
        if (!this.installedTargetSoName && this.bundleId) {
          try {
            const hostCtx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
            const appFilesDir = hostCtx?.getApplicationContext()?.filesDir;
            if (appFilesDir) {
              const resolved = this.resolveInstalledGuestTarget(appFilesDir, this.bundleId);
              if (resolved) {
                this.installedTargetCache = resolved;
                this.installedTargetSoName = resolved.targetSoName;
              }
            }
          } catch (_) {}
        }
        const loaded = loadRuntimeSession(cacheLibraryName, undefined, this.installedTargetSoName);
        this.runtime = loaded.runtime;
        this.managedTarget = loaded.descriptor;
      } else {
        this.runtime = loadRuntime(cacheLibraryName);
      }
    }
    return this.runtime;
  }

  private readPersistedLiquidGlassSetting(): boolean {
    try {
      const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      const filesDir = hostContext?.getApplicationContext()?.filesDir;
      if (filesDir) {
        const path = `${filesDir}/harmonios-settings.json`;
        if (fs.accessSync(path)) {
          const parsed = JSON.parse(fs.readTextSync(path)) as Record<string, Object>;
          if (typeof parsed['liquidGlassEnabled'] === 'boolean') {
            return parsed['liquidGlassEnabled'] as boolean;
          }
        }
      }
    } catch (_) {}
    const stored = AppStorage.get<boolean>('liquidGlassEnabled');
    return stored !== undefined ? stored : true;
  }

  private applyLiquidGlassSetting(): void {
    const enabled = this.readPersistedLiquidGlassSetting();
    AppStorage.setOrCreate('liquidGlassEnabled', enabled);
    try {
      const applied = this.ensureRuntime().setLiquidGlassEnabled(enabled);
      hilog.info(0x484d, 'AppRunner', 'Liquid Glass applied=%{public}s (requested=%{public}s)',
        String(applied), String(enabled));
    } catch (error) {
      hilog.error(0x484d, 'AppRunner', 'Liquid Glass apply failed: %{public}s', String(error));
    }
  }

  aboutToAppear(): void {
    if (this.currentWant?.parameters?.appName) {
      this.appName = String(this.currentWant.parameters.appName);
    }
    if (this.currentWant?.parameters?.bundleId) {
      this.bundleId = String(this.currentWant.parameters.bundleId);
    }
    this.captureAndDeliverWantOpenUrl();
    if (!this.syncProjectedModeFromWant()) {
      this.loadSplash();
    }
    hilog.info(0x484d, 'AppRunner', 'Launching %{public}s (%{public}s) projectedPid=%{public}d',
      this.appName, this.bundleId, this.projectedPid);
    try {
      hilog.info(0x484d, 'AppRunner', 'Vulkan preflight: %{public}s', this.ensureRuntime().vulkanPreflight());
      hilog.info(0x484d, 'AppRunner', 'Metal render probe: %{public}s', this.ensureRuntime().metalRenderProbe());
      this.applyLiquidGlassSetting();
    } catch (error) {
      this.rendererStatus = `Runtime unavailable: ${String(error)}`;
      hilog.error(0x484d, 'AppRunner', 'Runtime bring-up failed: %{public}s', String(error));
    }
  }

  private async watchFrames(): Promise<void> {
    if (this.framePolling) return;
    this.framePolling = true;
    const runtime = this.ensureRuntime();
    try {
      for (let attempt = 0; attempt < 2000 && !this.frameVisible; ++attempt) {
        await new Promise<void>((resolve) => setTimeout(() => resolve(), 50));
        try {
          if (this.managedTarget && this.managedHandle <= 0) continue;
          const frameJson = this.managedHandle > 0 ? runtime.getGuestSessionFrames(this.managedHandle) : runtime.getFrameDiagnostics();
          const diagnostics = JSON.parse(frameJson) as FrameDiagnostics;
          const validFrame = diagnostics.recentFrames?.some((frame) =>
            frame.presented !== false && frame.nonBlackPixels > 0 && frame.nonTransparentPixels > 0 &&
            (frame.source === 'apple-transaction' || frame.source === 'guest-layer-snapshot')) ?? false;
          if (validFrame) {
            this.frameVisible = true;
            this.stopLaunchTimer();
            this.rendererStatus = '首帧已就绪';
            hilog.info(0x484d, 'AppRunner', 'First valid guest frame visible for %{public}s', this.bundleId);
            hilog.info(0x484d, 'RecoveryFrames', 'guest=%{public}s frames=%{public}s', this.bundleId, JSON.stringify(diagnostics));
          }
        } catch (_) {}
      }
    } finally {
      this.framePolling = false;
    }
  }

  private resolveInstalledGuestTarget(appFilesDir: string, bundleId: string): InstalledGuestResolution | undefined {
    if (!bundleId) return undefined;
    const hapsDir = `${appFilesDir}/../haps`;
    const iosRoot = `${appFilesDir}/ios-root`;
    try {
      if (!fs.accessSync(hapsDir)) return undefined;
      const mods = fs.listFileSync(hapsDir);
      for (const modName of mods) {
        if (!modName.startsWith('guest_')) continue;
        const appsDir = `${hapsDir}/${modName}/files/apps`;
        if (!fs.accessSync(appsDir)) continue;
        const entries = fs.listFileSync(appsDir);
        for (const entry of entries) {
          if (!entry.endsWith('.app')) continue;
          const appDir = `${appsDir}/${entry}`;
          const manifestPath = `${appDir}/manifest.json`;
          if (!fs.accessSync(manifestPath)) continue;
          try {
            const st = fs.statSync(manifestPath);
            const buf = new ArrayBuffer(Math.min(st.size, 262144));
            const f = fs.openSync(manifestPath, fs.OpenMode.READ_ONLY);
            let readLen = 0;
            try {
              readLen = fs.readSync(f.fd, buf);
            } finally {
              fs.closeSync(f);
            }
            const manifest = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
              new Uint8Array(buf.slice(0, readLen))
            )) as TargetManifest;
            if (manifest.bundleId !== bundleId) continue;
            let dataRoot = `${appFilesDir}/guest-data/${bundleId}`;
            const bundleAppsDir = `${iosRoot}/private/var/containers/Bundle/Application`;
            if (fs.accessSync(bundleAppsDir)) {
              for (const uuid of fs.listFileSync(bundleAppsDir)) {
                const linkPath = `${bundleAppsDir}/${uuid}/${entry}`;
                if (!fs.accessSync(linkPath)) continue;
                try {
                  const lst = fs.statSync(linkPath);
                  if (lst.size > 0 && lst.size < 1024) {
                    const lbuf = new ArrayBuffer(lst.size);
                    const lf = fs.openSync(linkPath, fs.OpenMode.READ_ONLY);
                    let lread = 0;
                    try { lread = fs.readSync(lf.fd, lbuf); } finally { fs.closeSync(lf); }
                    const text = util.TextDecoder.create('utf-8').decodeToString(new Uint8Array(lbuf.slice(0, lread)));
                    if (text.includes(`/${modName}/`)) {
                      const containerData = `${iosRoot}/private/var/mobile/Containers/Data/Application/${uuid}`;
                      if (fs.accessSync(containerData)) {
                        dataRoot = containerData;
                      }
                      break;
                    }
                  }
                } catch (_) {}
              }
            }
            return {
              manifest,
              appDirectory: appDir,
              sysrootDirectory: iosRoot,
              targetSoName: `libhm_target_${modName}.so`,
              dataRoot
            };
          } catch (_) {}
        }
      }
    } catch (e) {
      hilog.warn(0x484d, 'AppRunner', 'resolveInstalledGuestTarget failed: %{public}s', String(e));
    }
    return undefined;
  }

  private async runApp(): Promise<void> {
    this.frameVisible = false;
    this.startLaunchTimer();
    this.rendererStatus = '加载应用配置';
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const appFilesDir = context.getApplicationContext().filesDir;
      const installed = this.installedTargetCache ?? this.resolveInstalledGuestTarget(appFilesDir, this.bundleId);
      if (installed) {
        this.installedTargetSoName = installed.targetSoName;
        this.appName = installed.manifest.name;
        this.bundleId = installed.manifest.bundleId;
        hilog.info(0x484d, 'AppRunner',
          '[TUNE] standalone_installed_app=1 bundle=%{public}s so=%{public}s dataRoot=%{public}s',
          this.bundleId, installed.targetSoName, installed.dataRoot);
      }
      this.watchFrames();
      if (installed) {
        const runtime = this.ensureRuntime();
        if (!this.managedTarget) {
          throw new Error(`Missing target descriptor for ${installed.targetSoName}`);
        }
        if (!fs.accessSync(installed.dataRoot)) {
          fs.mkdirSync(installed.dataRoot, true);
        }
        this.guestDataRoot = installed.dataRoot;
        this.rendererStatus = '启动独立运行环境';
        const preLandscape = await this.preOrientFromInfoPlist(installed.appDirectory);
        this.managedHandle = await runtime.startGuestSession(
          this.managedTarget,
          `${installed.appDirectory}/${installed.manifest.executable}`,
          installed.sysrootDirectory,
          {
            id: this.surfaceId,
            width: this.scaledRenderWidthPx(this.surfaceWidth),
            height: this.scaledRenderHeightPx(this.surfaceHeight),
            pixelRatio: this.scaledRenderPixelRatio(this.getUIContext().vp2px(1)),
            top: preLandscape ? 0 : this.safeTop,
            left: preLandscape ? 0 : this.safeLeft,
            bottom: preLandscape ? 0 : this.safeBottom,
            right: preLandscape ? 0 : this.safeRight,
            visible: this.guestActive,
            interfaceStyle: this.guestInterfaceStyle,
            dataRoot: installed.dataRoot
          }
        );
        this.guestInterfaceStyleChanged();
        this.attachRenderSurface(true);
        runtime.setGuestSessionVisible(this.managedHandle, this.guestActive);
        const firstState = runtime.getGuestSessionState(this.managedHandle);
        hilog.info(0x484d, 'ManagedGuestState', '%{public}s', firstState);
        this.syncGuestStatusBarFromRaw(firstState);
        if (this.managedStateTimer >= 0) clearInterval(this.managedStateTimer);
        this.managedStateTimer = setInterval(() => {
          const state = runtime.getGuestSessionState(this.managedHandle);
          hilog.info(0x484d, 'ManagedGuestState', '%{public}s', state);
          this.syncGuestStatusBarFromRaw(state);
        }, 500);
        if (this.imePollTimer >= 0) clearInterval(this.imePollTimer);
        this.imePollTimer = setInterval(() => {
          this.syncGuestIme();
        }, 120);
        this.startNativeBridgePoller();
        return;
      }
      const moduleContext = await application.createModuleContext(context, 'harmonios');
      const readRawFile = async (relative: string): Promise<Uint8Array> => {
        try {
          const bytes = await moduleContext.resourceManager.getRawFileContent(relative);
          return new Uint8Array(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
        } catch (error) {
          throw new Error(`Missing rawfile ${relative}: ${String(error)}`);
        }
      };
      const readTextFile = (path: string): string => {
        const file = fs.openSync(path, fs.OpenMode.READ_ONLY);
        try {
          const buffer = new ArrayBuffer(4096);
          const length = fs.readSync(file.fd, buffer, { length: 4096 });
          return util.TextDecoder.create('utf-8').decodeToString(new Uint8Array(buffer.slice(0, length)));
        } finally {
          fs.closeSync(file);
        }
      };
      const writeTextFile = (path: string, text: string): void => {
        const file = fs.openSync(path, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
        try {
          const encoded = new Uint8Array(text.length * 4);
          const info = util.TextEncoder.create('utf-8').encodeIntoUint8Array(text, encoded);
          fs.writeSync(file.fd, encoded.buffer.slice(encoded.byteOffset, encoded.byteOffset + info.written));
        } finally {
          fs.closeSync(file);
        }
      };
      const directory = `${context.filesDir}/probes`;
      // Every entry HAP is self-contained. Want parameters may update the
      // loading UI, but they must never select another module's executable.
      const manifestBytes = await readRawFile('target/manifest.json');
      const manifest = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(manifestBytes.buffer.slice(manifestBytes.byteOffset,
          manifestBytes.byteOffset + manifestBytes.byteLength))
      )) as TargetManifest;
      this.appName = manifest.name;
      this.bundleId = manifest.bundleId;

      const appDirectory = `${context.filesDir}/apps/${manifest.bundleDirectory}`;
      if (!fs.accessSync(appDirectory)) {
        fs.mkdirSync(appDirectory, true);
      }
      const totalBundleFiles = manifest.bundleFiles.length;
      for (let idx = 0; idx < totalBundleFiles; idx++) {
        const relative = manifest.bundleFiles[idx];
        if (idx === 0 || (idx + 1) % 32 === 0 || idx + 1 === totalBundleFiles) {
          this.rendererStatus = `解压资源 ${idx + 1}/${totalBundleFiles}`;
        }
        if (relative.startsWith('/') || relative.split('/').includes('..')) {
          throw new Error('Target bundle manifest contains an invalid path');
        }
        const path = `${appDirectory}/${relative}`;
        const parent = path.substring(0, path.lastIndexOf('/'));
        if (!fs.accessSync(parent)) {
          fs.mkdirSync(parent, true);
        }
        const encodedRaw = relative.split('/').map((part) => part.startsWith('.') ? `__hm_dot__${part.substring(1)}` : part).join('/');
        const bytes = await readRawFile(`target/bundle/${encodedRaw}`);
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
      const sysrootDirectory = `${context.getApplicationContext().filesDir}/sysroot`;
      let packagedSysroot = true;
      let sysrootBytes: Uint8Array | undefined;
      try {
        sysrootBytes = await readRawFile('sysroot/manifest.json');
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
        const sysrootFiles = sysrootManifest.files.slice();
        const requiredSysrootFiles = [
          'usr/lib/dyld',
          'usr/lib/libobjc-trampolines.dylib',
          'System/Library/CoreServices/SystemVersion.plist',
          'System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e'
        ];
        for (const required of requiredSysrootFiles) {
          if (!sysrootFiles.includes(required)) sysrootFiles.push(required);
        }
        // Stage once per content set: every guest launch used to rewrite the
        // whole shared sysroot (including the multi-GB cache) with TRUNC while
        // sibling guests of the same bundle may hold those files mapped.
        // A marker recording the exact file list and total byte size lets
        // later launches skip staging entirely; the installer is the only
        // authoritative writer and updates the rawfile manifest when the set
        // changes, which invalidates the marker.
        const stagingMarkerPath = `${sysrootDirectory}/.hm-staging-marker`;
        let stagingCurrent = false;
        if (fs.accessSync(stagingMarkerPath)) {
          try {
            const marker = JSON.parse(readTextFile(stagingMarkerPath)) as StagingMarker;
            if (marker.files === JSON.stringify(sysrootFiles) && marker.contentId === sysrootManifest.contentId) {
              let bytes = 0;
              for (const relative of sysrootFiles) {
                bytes += fs.statSync(`${sysrootDirectory}/${relative}`).size;
              }
              stagingCurrent = bytes === marker.bytes;
            }
          } catch (_) {}
        }
        if (!stagingCurrent) {
        hilog.info(0x484d, 'AppRunner', 'Staging %{public}d shared sysroot files', sysrootFiles.length);
        let stagedBytes = 0;
        for (let sIdx = 0; sIdx < sysrootFiles.length; sIdx++) {
          const relative = sysrootFiles[sIdx];
          if (sIdx === 0 || (sIdx + 1) % 8 === 0 || sIdx + 1 === sysrootFiles.length) {
            this.rendererStatus = `准备系统库 ${sIdx + 1}/${sysrootFiles.length}`;
          }
          if (relative.startsWith('/') || relative.split('/').includes('..')) {
            throw new Error('Runtime library manifest contains an invalid path');
          }
          const path = `${sysrootDirectory}/${relative}`;
          const parent = path.substring(0, path.lastIndexOf('/'));
          if (!fs.accessSync(parent)) {
            fs.mkdirSync(parent, true);
          }
          const bytes = await readRawFile(`sysroot/${relative}`);
          const file = fs.openSync(path, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
          } finally {
            fs.closeSync(file);
          }
          stagedBytes += fs.statSync(path).size;
        }
        writeTextFile(stagingMarkerPath, JSON.stringify({ contentId: sysrootManifest.contentId, files: JSON.stringify(sysrootFiles), bytes: stagedBytes }));
        } else {
          hilog.info(0x484d, 'AppRunner', 'Reusing previously staged sysroot at %{public}s', sysrootDirectory);
        }
      } else if (!fs.accessSync(sysrootDirectory)) {
        throw new Error('No packaged or previously staged sysroot is available');
      } else {
        hilog.info(0x484d, 'AppRunner', 'Reusing previously staged sysroot at %{public}s', sysrootDirectory);
      }
      // ApplicationContext.filesDir is shared by all modules in this bundle,
      // including the multi-GB deferred cache-data pack.
      if (!fs.accessSync(`${sysrootDirectory}/cache-data.pack`)) {
        throw new Error('Shared cache-data.pack is not staged in the application files directory');
      }
      const metalLibraryPath = `${sysrootDirectory}/System/Library/Frameworks/QuartzCore.framework/default.metallib`;
      hilog.info(0x484d, 'AppRunner', 'sysroot=%{public}s default.metallib exists=%{public}d', sysrootDirectory, fs.accessSync(metalLibraryPath) ? 1 : 0);
      hilog.info(0x484d, 'AppRunner', 'Starting iOS Userspace execution for %{public}s (%{public}s)', manifest.name, manifest.bundleId);
      if (this.managedTarget) {
        this.rendererStatus = '启动运行环境';
        const preLandscape = await this.preOrientFromInfoPlist(appDirectory);
        const guestDataRoot = `${context.filesDir}/guest-data/${manifest.bundleId}`;
        if (!fs.accessSync(guestDataRoot)) {
          fs.mkdirSync(guestDataRoot, true);
        }
        this.guestDataRoot = guestDataRoot;
        hilog.info(0x484d, 'AppRunner', 'Guest memory mode=managed dataRoot=%{public}s', guestDataRoot);
        this.managedHandle = await this.ensureRuntime().startGuestSession(this.managedTarget, `${appDirectory}/${manifest.executable}`, sysrootDirectory, {
          id: this.surfaceId,
          width: this.scaledRenderWidthPx(this.surfaceWidth),
          height: this.scaledRenderHeightPx(this.surfaceHeight),
          pixelRatio: this.scaledRenderPixelRatio(this.getUIContext().vp2px(1)),
          top: preLandscape ? 0 : this.safeTop,
          left: preLandscape ? 0 : this.safeLeft,
          bottom: preLandscape ? 0 : this.safeBottom,
          right: preLandscape ? 0 : this.safeRight,
          visible: this.guestActive, interfaceStyle: this.guestInterfaceStyle,
          dataRoot: guestDataRoot
        });
        this.guestInterfaceStyleChanged();
        this.attachRenderSurface(true);
        this.ensureRuntime().setGuestSessionVisible(this.managedHandle, this.guestActive);
        const firstState = this.ensureRuntime().getGuestSessionState(this.managedHandle);
        hilog.info(0x484d, 'ManagedGuestState', '%{public}s', firstState);
        this.syncGuestStatusBarFromRaw(firstState);
        this.managedStateTimer = setInterval(() => {
          const state = this.ensureRuntime().getGuestSessionState(this.managedHandle);
          hilog.info(0x484d, 'ManagedGuestState', '%{public}s', state);
          this.syncGuestStatusBarFromRaw(state);
        }, 500);
        if (this.imePollTimer >= 0) clearInterval(this.imePollTimer);
        this.imePollTimer = setInterval(() => {
          this.syncGuestIme();
        }, 120);
        this.startNativeBridgePoller();
        return;
      }
      const privateGuest = this.currentWant?.parameters?.privateGuest === true;
      hilog.info(0x484d, 'AppRunner', 'Guest memory mode=%{public}s', privateGuest ? 'private' : 'legacy');
      let privateSnapshotTimer: number = -1;
      if (privateGuest) {
        privateSnapshotTimer = setInterval(() => {
          hilog.info(0x484d, 'PrivateGuestState', '%{public}s', this.ensureRuntime().getPrivateDiagnosticState());
        }, 2000);
      }
      const result = privateGuest ?
        await this.ensureRuntime().runPrivateDiagnostics(directory, `${appDirectory}/${manifest.executable}`, sysrootDirectory) :
        await this.ensureRuntime().runDiagnostics(directory, `${appDirectory}/${manifest.executable}`, sysrootDirectory);
      if (privateSnapshotTimer >= 0) clearInterval(privateSnapshotTimer);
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
      const err = e as Error;
      hilog.error(0x484d, 'AppRunner', 'runApp error: %{public}s | name=%{public}s message=%{public}s stack=%{public}s',
        JSON.stringify(e), err?.name ?? 'null', err?.message ?? 'null', String(err?.stack ?? 'null').substring(0, 500));
    }
  }

  private scaledRenderWidthPx(widthPx: number): number {
    return Math.max(320, Math.round(widthPx * 0.62));
  }

  private scaledRenderHeightPx(heightPx: number): number {
    return Math.max(480, Math.round(heightPx * 0.62));
  }

  private scaledRenderPixelRatio(pixelRatio: number): number {
    return Math.max(1.25, pixelRatio * 0.62);
  }

  private scaledRenderPpi(ppi: number): number {
    return Math.max(140, Math.round(ppi * 0.62));
  }

  private attachRenderSurface(force: boolean = false): void {
    if (!this.surfaceReady) return;
    try {
      const surfaceId = this.renderController.getXComponentSurfaceId();
      const rect = this.renderController.getXComponentSurfaceRect();
      const width = Math.round(rect.surfaceWidth);
      const height = Math.round(rect.surfaceHeight);
      if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return;
      if (!force && surfaceId === this.surfaceId && width === this.surfaceWidth && height === this.surfaceHeight) return;
      const runtime = this.ensureRuntime();
      const pixelRatio = this.getUIContext().vp2px(1);
      const renderWidth = this.scaledRenderWidthPx(width);
      const renderHeight = this.scaledRenderHeightPx(height);
      const renderPixelRatio = this.scaledRenderPixelRatio(pixelRatio);
      if (this.isProjectedMode) {
        if (this.projectedHandle === 0) {
          const handle = runtime.createProjectedWindow?.(surfaceId, renderWidth, renderHeight, renderPixelRatio) ?? 0;
          if (handle <= 0) {
            this.rendererStatus = '投影窗口初始化失败';
            return;
          }
          this.projectedHandle = handle;
          if (this.projectedPid > 0) {
            const attached = runtime.attachIosSimulatorAppWindow?.(this.projectedPid, handle, this.projectedBundleId) ?? false;
            hilog.info(0x484d, 'AppRunner', 'Projected window pid=%{public}d handle=%{public}d attached=%{public}s',
              this.projectedPid, handle, String(attached));
          }
        } else {
          runtime.attachGuestSessionSurface(this.projectedHandle, surfaceId, renderWidth, renderHeight, renderPixelRatio);
        }
        this.surfaceId = surfaceId;
        this.surfaceWidth = width;
        this.surfaceHeight = height;
        if (this.guestActive) {
          runtime.setActiveProjectedWindow?.(this.projectedHandle);
        }
        if (this.projectedPid > 0) {
          this.frameVisible = true;
        } else {
          this.ensureVpmBootedAndOpenProjectedApp();
        }
        return;
      }
      if (this.managedTarget && this.managedHandle === 0) {
        this.surfaceId = surfaceId; this.surfaceWidth = width; this.surfaceHeight = height;
        if (!this.launchStarted) { this.launchStarted = true; this.runApp(); }
        return;
      }
      const result = this.managedHandle > 0 ?
        runtime.attachGuestSessionSurface(this.managedHandle, surfaceId, renderWidth, renderHeight, renderPixelRatio) :
        runtime.attachRenderSurface(surfaceId, renderWidth, renderHeight, renderPixelRatio);
      if (!result.success) {
        this.rendererStatus = `表面初始化失败: ${result.status}`;
      } else if (!this.launchStarted) {
        this.rendererStatus = '加载应用配置';
      }
      hilog.info(0x484d, 'AppRunner', 'attachRenderSurface: %{public}s (%{public}d x %{public}d)', result.status, width, height);
      if (result.success) {
        this.surfaceId = surfaceId;
        this.surfaceWidth = width;
        this.surfaceHeight = height;
      }
      if (result.success && !this.launchStarted) {
        this.launchStarted = true;
        this.ensureRuntime().setGuestSafeArea(this.safeTop, this.safeLeft, this.safeBottom, this.safeRight);
        this.guestInterfaceStyleChanged();
        this.runApp();
      }
    } catch (e) {
      this.rendererStatus = `Error: ${String(e)}`;
      hilog.error(0x484d, 'AppRunner', 'attach error: %{public}s', String(e));
    }
  }

  private attachGlesSurface(force: boolean = false): void {
    if (!this.glesSurfaceReady || this.managedHandle <= 0) return;
    try {
      const surfaceId = this.glesController.getXComponentSurfaceId();
      const rect = this.glesController.getXComponentSurfaceRect();
      const width = Math.round(rect.surfaceWidth);
      const height = Math.round(rect.surfaceHeight);
      if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return;
      if (!force && surfaceId === this.glesSurfaceId && width === this.glesSurfaceWidth && height === this.glesSurfaceHeight) return;
      const runtime = this.ensureRuntime();
      if (runtime.attachGuestGlesSurface) {
        const ok = runtime.attachGuestGlesSurface(
          this.managedHandle,
          surfaceId,
          this.scaledRenderWidthPx(width),
          this.scaledRenderHeightPx(height)
        );
        hilog.info(0x484d, 'AppRunner', 'attachGlesSurface: ok=%{public}d (%{public}d x %{public}d)', ok ? 1 : 0, width, height);
        if (ok) {
          this.glesSurfaceId = surfaceId;
          this.glesSurfaceWidth = width;
          this.glesSurfaceHeight = height;
        }
      }
    } catch (e) {
      hilog.error(0x484d, 'AppRunner', 'attachGlesSurface error: %{public}s', String(e));
    }
  }

  private detachGlesSurface(): void {
    this.glesSurfaceReady = false;
    this.glesSurfaceId = '';
    this.glesSurfaceWidth = 0;
    this.glesSurfaceHeight = 0;
    try {
      if (this.managedHandle > 0 && this.runtime?.detachGuestGlesSurface) {
        this.runtime.detachGuestGlesSurface(this.managedHandle);
      }
    } catch (_) {}
  }

  private detachRenderSurface(): void {
    this.surfaceReady = false;
    this.surfaceId = '';
    this.surfaceWidth = 0;
    this.surfaceHeight = 0;
    try {
      if (this.isProjectedMode) {
        this.releaseProjectedWindow();
      } else if (this.managedHandle > 0) {
        this.ensureRuntime().detachGuestSessionSurface(this.managedHandle);
      } else if (!this.managedTarget) {
        this.ensureRuntime().detachRenderSurface();
      }
    } catch (_) {}
  }

  @Builder
  private webSheetModal() {
    Column() {
      // Top navigation bar: Done/Close | URL & Title | Share & External Browser
      Row({ space: 8 }) {
        Button('完成')
          .height(32)
          .fontSize(14)
          .fontWeight(FontWeight.Medium)
          .fontColor('#0A84FF')
          .backgroundColor(Color.Transparent)
          .padding({ left: 8, right: 8 })
          .onClick(() => this.dismissWebSheet(true, ''))

        Column({ space: 1 }) {
          if (this.webSheetTitle.length > 0) {
            Text(this.webSheetTitle)
              .fontSize(13)
              .fontWeight(FontWeight.Medium)
              .fontColor(this.guestInterfaceStyle === 2 ? '#FFFFFF' : '#111111')
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
          }
          Text(this.formatWebSheetHost(this.webSheetDisplayUrl || this.webSheetUrl))
            .fontSize(11)
            .fontColor(this.guestInterfaceStyle === 2 ? '#A1A1AA' : '#666666')
            .maxLines(1)
            .textOverflow({ overflow: TextOverflow.Ellipsis })
        }
        .layoutWeight(1)
        .alignItems(HorizontalAlign.Center)

        Button('分享')
          .height(30)
          .fontSize(12.5)
          .fontColor('#0A84FF')
          .backgroundColor(Color.Transparent)
          .padding({ left: 6, right: 6 })
          .onClick(() => {
            const current = (this.webSheetDisplayUrl || this.webSheetUrl).trim();
            if (current.length > 0) {
              const hostCtx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
              presentHarmonyShareSheet(hostCtx, [{ type: 'url', value: current, title: this.webSheetTitle }]).catch(() => {});
            }
          })

        Button('浏览器')
          .height(30)
          .fontSize(12.5)
          .fontColor('#0A84FF')
          .backgroundColor(Color.Transparent)
          .padding({ left: 6, right: 8 })
          .onClick(() => {
            const current = (this.webSheetDisplayUrl || this.webSheetUrl).trim();
            if (current.length > 0) {
              const hostCtx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
              dispatchOutboundUrl(hostCtx, current, '');
            }
          })
      }
      .width('100%')
      .height(50)
      .padding({ left: 4, right: 4 })
      .backgroundColor(this.guestInterfaceStyle === 2 ? '#1C1C1E' : '#F7F7F8')
      .border({ width: { bottom: 0.5 }, color: this.guestInterfaceStyle === 2 ? '#38383A' : '#D1D1D6' })

      if (this.webSheetProgress > 0 && this.webSheetProgress < 100) {
        Progress({ value: this.webSheetProgress, total: 100, type: ProgressType.Linear })
          .width('100%')
          .height(2)
          .color('#0A84FF')
      }

      Web({ src: this.webSheetUrl, controller: this.webSheetController })
        .width('100%')
        .layoutWeight(1)
        .javaScriptAccess(true)
        .domStorageAccess(true)
        .fileAccess(true)
        .mixedMode(MixedMode.All)
        .cacheMode(CacheMode.Default)
        .backgroundColor('#FFFFFF')
        .onControllerAttached(() => {
          this.webSheetAttached = true;
          this.refreshWebSheetNavState();
        })
        .onProgressChange((ev) => {
          this.webSheetProgress = ev?.newProgress ?? 0;
        })
        .onTitleReceive((ev) => {
          if (ev?.title && ev.title.length > 0) {
            this.webSheetTitle = ev.title;
          }
        })
        .onPageBegin((ev) => {
          if (ev?.url && ev.url.length > 0) {
            this.webSheetDisplayUrl = ev.url;
          }
          this.refreshWebSheetNavState();
        })
        .onPageEnd((ev) => {
          if (ev?.url && ev.url.length > 0) {
            this.webSheetDisplayUrl = ev.url;
          }
          this.webSheetProgress = 100;
          this.refreshWebSheetNavState();
        })
        .onLoadIntercept((ev) => {
          const reqUrl = ev?.data?.getRequestUrl() ?? '';
          return this.handleWebSheetUrlIntercept(reqUrl);
        })

      // Bottom browser toolbar: Back | Forward | Reload
      Row() {
        Button('‹')
          .width(44)
          .height(36)
          .fontSize(22)
          .fontColor(this.webSheetCanGoBack ? '#0A84FF' : '#8E8E93')
          .backgroundColor(Color.Transparent)
          .enabled(this.webSheetCanGoBack)
          .onClick(() => {
            try {
              if (this.webSheetAttached && this.webSheetController.accessBackward()) {
                this.webSheetController.backward();
                this.refreshWebSheetNavState();
              }
            } catch (_) {}
          })
        Blank()
        Button('›')
          .width(44)
          .height(36)
          .fontSize(22)
          .fontColor(this.webSheetCanGoForward ? '#0A84FF' : '#8E8E93')
          .backgroundColor(Color.Transparent)
          .enabled(this.webSheetCanGoForward)
          .onClick(() => {
            try {
              if (this.webSheetAttached && this.webSheetController.accessForward()) {
                this.webSheetController.forward();
                this.refreshWebSheetNavState();
              }
            } catch (_) {}
          })
        Blank()
        Button('↻')
          .width(44)
          .height(36)
          .fontSize(18)
          .fontColor('#0A84FF')
          .backgroundColor(Color.Transparent)
          .onClick(() => {
            try {
              if (this.webSheetAttached) {
                this.webSheetController.refresh();
              }
            } catch (_) {}
          })
      }
      .width('100%')
      .height(44)
      .padding({ left: 16, right: 16 })
      .backgroundColor(this.guestInterfaceStyle === 2 ? '#1C1C1E' : '#F7F7F8')
      .border({ width: { top: 0.5 }, color: this.guestInterfaceStyle === 2 ? '#38383A' : '#D1D1D6' })
    }
    .width('100%')
    .height('100%')
    .backgroundColor(this.guestInterfaceStyle === 2 ? '#1C1C1E' : '#FFFFFF')
    .borderRadius(20)
    .clip(true)
    .zIndex(50)
  }

  build() {
    Stack({ alignContent: Alignment.Center }) {
      TextInput({ text: this.imeText, controller: this.imeController })
        .id('guestImeInput')
        .width(1)
        .height(1)
        .opacity(0)
        .focusable(true)
        .hitTestBehavior(HitTestMode.None)
        .enterKeyType(EnterKeyType.Search)
        .onChange((val: string) => {
          if (!this.imeAttached || this.managedHandle <= 0) return;
          if (this.imeSuppressChange) {
            this.imeSuppressChange = false;
            if (val === this.imeSentinel) return;
          }
          const sentinelPresent = this.hasImeSentinel(val);
          const cleanVal = this.stripImeSentinels(val);
          const prev = this.imePrevText;
          if (!sentinelPresent && prev.length === 0 && cleanVal.length === 0) {
            this.ensureRuntime().dispatchGuestSessionText?.(this.managedHandle, 1, '', 1);
            this.armImeSentinel();
            return;
          }
          if (cleanVal !== prev) {
            let common = 0;
            const minLen = Math.min(prev.length, cleanVal.length);
            while (common < minLen && prev.charAt(common) === cleanVal.charAt(common)) {
              common++;
            }
            const delCount = prev.length - common;
            const insText = cleanVal.slice(common);
            if (delCount > 0) {
              this.ensureRuntime().dispatchGuestSessionText?.(this.managedHandle, 1, '', delCount);
            }
            if (insText.length > 0) {
              this.ensureRuntime().dispatchGuestSessionText?.(this.managedHandle, 0, insText, 1);
            }
            this.imePrevText = cleanVal;
          }
          if (!sentinelPresent && cleanVal.length === 0) {
            this.armImeSentinel();
          }
        })
        .onSubmit(() => {
          if (this.imeAttached && this.managedHandle > 0) {
            this.ensureRuntime().dispatchGuestSessionText?.(this.managedHandle, 3, '', 1);
          }
        })
        .onBlur(() => {
          this.imeFocusGen += 1;
          this.imeAttached = false;
          this.imePrevText = '';
          this.imeSuppressChange = false;
        })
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
            const list = (event.changedTouches && event.changedTouches.length > 0) ? event.changedTouches :
              (event.touches && event.touches.length > 0) ? event.touches : [];
            for (let i = 0; i < list.length; i++) {
              const touch = list[i];
              const tType = touch.type !== undefined ? touch.type : event.type;
              const pointerId = touch.id !== undefined ? touch.id : 0;
              let handled = false;
              if (this.isProjectedMode) {
                const phase = tType === TouchType.Down ? 0 :
                  (tType === TouchType.Move ? 1 : (tType === TouchType.Up ? 2 : 3));
                const slot = this.allocateProjectedFinger(pointerId, phase === 0 || phase === 1);
                if (slot >= 0 && this.surfaceWidth > 0 && this.surfaceHeight > 0) {
                  const normX = Math.max(0.0, Math.min(1.0, this.getUIContext().vp2px(touch.x) / this.surfaceWidth));
                  const normY = Math.max(0.0, Math.min(1.0, this.getUIContext().vp2px(touch.y) / this.surfaceHeight));
                  handled = this.ensureRuntime().dispatchIosSimulatorTouch?.(slot, phase, normX, normY, 0) ?? false;
                  if (phase === 2 || phase === 3) {
                    this.projectedFingerSlots[slot] = undefined;
                  }
                }
              } else {
                handled = this.managedHandle > 0 ?
                  this.ensureRuntime().dispatchGuestSessionTouch(this.managedHandle, tType, touch.x, touch.y, pointerId) :
                  this.ensureRuntime().dispatchTouchEvent(tType, touch.x, touch.y, pointerId);
              }
              if (tType !== TouchType.Move) {
                hilog.info(0x484d, 'AppRunner', 'onTouch: type=%{public}d id=%{public}d x=%{public}s y=%{public}s handled=%{public}d',
                  tType, pointerId, `${touch.x}`, `${touch.y}`, handled ? 1 : 0);
              }
            }
          }
        })
      if (this.glesOverlayActive && this.managedHandle > 0) {
        XComponent({
          type: XComponentType.SURFACE,
          controller: this.glesController
        })
          .width('100%')
          .height('100%')
          .hitTestBehavior(HitTestMode.None)
          .onLoad(() => {
            this.glesSurfaceReady = true;
            this.attachGlesSurface(true);
          })
          .onDestroy(() => this.detachGlesSurface())
      }
      if (!this.frameVisible && this.splashSpec !== null) {
        Stack({ alignContent: Alignment.Bottom }) {
          Stack({ alignContent: Alignment.TopStart }) {
            ForEach(this.splashSpec.elements, (el: SplashElementSpec) => {
              if (el.kind === 'image') {
                if (el.fullScreen) {
                  Image(this.getSplashPixelMap(el))
                    .width('100%')
                    .height('100%')
                    .objectFit(this.splashObjectFit(el.contentMode))
                } else if (el.contentMode === 'center' && el.pointWidth && el.pointHeight) {
                  Column() {
                    Image(this.getSplashPixelMap(el))
                      .width(el.pointWidth)
                      .height(el.pointHeight)
                      .objectFit(ImageFit.Contain)
                  }
                  .width('100%')
                  .height('100%')
                  .justifyContent(FlexAlign.Center)
                  .alignItems(HorizontalAlign.Center)
                } else {
                  Image(this.getSplashPixelMap(el))
                    .position({ x: `${(el.x * 100).toFixed(2)}%`, y: `${(el.y * 100).toFixed(2)}%` })
                    .width(`${(el.width * 100).toFixed(2)}%`)
                    .height(`${(el.height * 100).toFixed(2)}%`)
                    .objectFit(this.splashObjectFit(el.contentMode))
                }
              } else if (el.kind === 'rect') {
                Column()
                  .position({ x: `${(el.x * 100).toFixed(2)}%`, y: `${(el.y * 100).toFixed(2)}%` })
                  .width(`${(el.width * 100).toFixed(2)}%`)
                  .height(`${(el.height * 100).toFixed(2)}%`)
                  .backgroundColor(this.isSplashDark() ? (el.colorDark || el.color || '#000000') : (el.color || '#FFFFFF'))
              } else if (el.kind === 'label' && el.text) {
                Text(el.text)
                  .position({ x: `${(el.x * 100).toFixed(2)}%`, y: `${(el.y * 100).toFixed(2)}%` })
                  .width(`${(el.width * 100).toFixed(2)}%`)
                  .height(`${(el.height * 100).toFixed(2)}%`)
                  .fontSize(el.fontSize || 20)
                  .fontColor(this.isSplashDark() ? (el.colorDark || el.color || '#FFFFFF') : (el.color || '#000000'))
                  .textAlign(TextAlign.Center)
              }
            }, (_el: SplashElementSpec, idx: number) => `splash_${idx}`)
          }
          .width('100%')
          .height('100%')

          Row({ space: 8 }) {
            LoadingProgress()
              .width(13)
              .height(13)
              .color('#FFFFFF')
            Text(this.rendererStatus)
              .fontSize(12)
              .fontColor('#F2F2F7')
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
              .constraintSize({ maxWidth: 220 })
            Text(this.launchElapsedText)
              .fontSize(12)
              .fontFamily('monospace')
              .fontWeight(FontWeight.Medium)
              .fontColor('#D1D1D6')
          }
          .padding({ left: 12, right: 12, top: 6, bottom: 6 })
          .borderRadius(16)
          .backgroundColor('#991C1C1E')
          .margin({ bottom: Math.max(this.safeBottom, 16) + 12 })
        }
        .width('100%')
        .height('100%')
        .backgroundColor(this.isSplashDark() ? this.splashSpec.backgroundColorDark : this.splashSpec.backgroundColor)
        .expandSafeArea([SafeAreaType.SYSTEM], [SafeAreaEdge.TOP, SafeAreaEdge.BOTTOM, SafeAreaEdge.START, SafeAreaEdge.END])
      } else if (!this.frameVisible) {
        Stack({ alignContent: Alignment.Bottom }) {
          Column({ space: 12 }) {
            LoadingProgress()
              .width(34)
              .height(34)
              .color($r('sys.color.ohos_id_color_emphasize'))
            Text(this.appName)
              .fontSize(20)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('sys.color.ohos_id_color_text_primary'))
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
            Text(this.rendererStatus)
              .fontSize(13)
              .fontColor($r('sys.color.ohos_id_color_text_secondary'))
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
          }
          .width('100%')
          .height('100%')
          .padding({ left: 32, right: 32 })
          .justifyContent(FlexAlign.Center)
          .alignItems(HorizontalAlign.Center)

          Text(this.launchElapsedText)
            .fontSize(12)
            .fontFamily('monospace')
            .fontColor($r('sys.color.ohos_id_color_text_tertiary'))
            .margin({ bottom: Math.max(this.safeBottom, 16) + 16 })
        }
        .width('100%')
        .height('100%')
        .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
      }
      if (this.webSheetVisible) {
        this.webSheetModal()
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
    .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
  }
}
