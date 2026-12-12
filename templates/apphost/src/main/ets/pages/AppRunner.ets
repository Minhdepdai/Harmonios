import { bundleManager, common, OpenLinkOptions, Want } from '@kit.AbilityKit';
import { pasteboard } from '@kit.BasicServicesKit';
import { fileIo as fs, fileUri, picker } from '@kit.CoreFileKit';
import { uniformTypeDescriptor as utd } from '@kit.ArkData';
import { systemShare } from '@kit.ShareKit';
import { image } from '@kit.ImageKit';
import { util } from '@kit.ArkTS';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { uiMaterial, window } from '@kit.ArkUI';
import { webview } from '@kit.ArkWeb';
import { http } from '@kit.NetworkKit';
import inputMethod from '@ohos.inputMethod';
import { BenchmarkTrace } from '../BenchmarkTrace';
import { loadRuntime, loadRuntimeSession, RuntimeExports, GuestTargetDescriptor } from 'libhm_load_probe___HM_MODULE_NAME__.so';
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

interface SpringBoardGuestMeta {
  name?: string;
  bundleId?: string;
  moduleName?: string;
  abilityName?: string;
}

interface SpringBoardLaunchReq {
  bundleId?: string;
  url?: string;
  ts?: number;
}

interface DocPickerReq {
  id: number;
  multiple: boolean;
  dataRoot: string;
}

interface GuestHttpReq {
  id: number;
  url: string;
  method: string;
  timeoutMs: number;
  bodyBase64: string;
  headers: Array<Array<string>>;
}

interface ShareItemPayload {
  type: string;
  value: string;
  mime: string;
  title: string;
}

interface ShareReq {
  id: number;
  dataRoot: string;
  items: ShareItemPayload[];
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

interface CompatReport {
  appExecuted?: boolean;
}

interface FrameRecord {
  source: string;
  nonBlackPixels: number;
  nonTransparentPixels: number;
  presented?: boolean;
  replayed?: boolean;
  timestampNs?: number;
}

interface FrameDiagnostics {
  totalFrames?: number;
  recentFrames?: FrameRecord[];
}

interface ManagedLaunchTiming {
  dyldEntryNs: number;
  appEntryNs: number;
}

interface ManagedGuestStateSnapshot {
  finished?: boolean;
  stopRequested?: boolean;
  crashed?: boolean;
  status?: string;
  terminalSignal?: number;
  crashSummary?: string;
  crashLogPath?: string;
  crashExceptionName?: string;
  crashExceptionReason?: string;
  statusBarHidden?: number;
  statusBarStyle?: number;
  orientationMask?: number;
  glesActive?: boolean;
  appExecuted?: boolean;
  dyldEntryNs?: number;
  dataFaultLoaded?: number;
  liveMetalTextures?: number;
  liveMetalPipelines?: number;
  scenePaints?: number;
  sceneFrameObserverReady?: boolean;
  window?: string;
}

interface StagingMarker {
  contentId?: string;
  files: string;
  bytes: number;
}

interface BundleStagingMarker {
  sha256: string;
  count: number;
}

interface WebViewSnapshot {
  id: number;
  x: number;
  y: number;
  w: number;
  h: number;
  visible: boolean;
  handlers: string[];
  schemes?: string[];
  userScripts?: string[];
}

interface WebViewCommand {
  id: number;
  evalId: number;
  op: string;
  arg1: string;
  arg2: string;
}

interface WebViewPollPayload {
  views?: WebViewSnapshot[];
  commands?: WebViewCommand[];
}

class WebViewBridgeProxy {
  private onPost: (name: string, bodyJson: string) => void;

  constructor(onPost: (name: string, bodyJson: string) => void) {
    this.onPost = onPost;
  }

  post(name: string, bodyJson: string): void {
    this.onPost(name, bodyJson);
  }
}

@Observed
class HostWebViewOverlay {
  id: number;
  x: number = 0;
  y: number = 0;
  w: number = 1;
  h: number = 1;
  visible: boolean = false;
  attached: boolean = false;
  hasLoaded: boolean = false;
  handlers: string[] = [];
  schemes: string[] = [];
  userScripts: string[] = [];
  pendingCommands: WebViewCommand[] = [];
  controller: webview.WebviewController = new webview.WebviewController();

  constructor(id: number) {
    this.id = id;
  }
}

function buildWebKitBridgeShim(handlers: string[]): string {
  const namesJson = JSON.stringify(handlers);
  return `(function(){if(!window.webkit)window.webkit={};if(!window.webkit.messageHandlers)window.webkit.messageHandlers={};` +
    `var names=${namesJson};for(var i=0;i<names.length;i++){(function(n){` +
    `window.webkit.messageHandlers[n]={postMessage:function(b){try{var j=(b===undefined)?'null':JSON.stringify(b);` +
    `if(window.__hmBridge&&window.__hmBridge.post){window.__hmBridge.post(n,j);}}catch(e){}}};})(names[i]);}})();`;
}

function injectShimIntoHtml(html: string, handlers: string[], userScripts: string[] = []): string {
  let scripts = `<script>${buildWebKitBridgeShim(handlers)}</script>`;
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

function guessMimeType(path: string): string {
  const lower = path.toLowerCase();
  if (lower.endsWith('.html') || lower.endsWith('.htm')) return 'text/html';
  if (lower.endsWith('.js') || lower.endsWith('.mjs')) return 'application/javascript';
  if (lower.endsWith('.css')) return 'text/css';
  if (lower.endsWith('.json') || lower.endsWith('.webmanifest')) return 'application/json';
  if (lower.endsWith('.svg')) return 'image/svg+xml';
  if (lower.endsWith('.png')) return 'image/png';
  if (lower.endsWith('.jpg') || lower.endsWith('.jpeg')) return 'image/jpeg';
  if (lower.endsWith('.webp')) return 'image/webp';
  if (lower.endsWith('.gif')) return 'image/gif';
  if (lower.endsWith('.ico')) return 'image/x-icon';
  if (lower.endsWith('.wasm')) return 'application/wasm';
  if (lower.endsWith('.otf')) return 'font/otf';
  if (lower.endsWith('.ttf')) return 'font/ttf';
  if (lower.endsWith('.woff')) return 'font/woff';
  if (lower.endsWith('.woff2')) return 'font/woff2';
  if (lower.endsWith('.mp3')) return 'audio/mpeg';
  if (lower.endsWith('.wav')) return 'audio/wav';
  if (lower.endsWith('.ogg')) return 'audio/ogg';
  if (lower.endsWith('.xml')) return 'application/xml';
  if (lower.endsWith('.txt')) return 'text/plain';
  return 'application/octet-stream';
}

function rewriteCustomSchemeUrl(rawUrl: string, schemes: string[]): string {
  if (!rawUrl || rawUrl.length === 0) return rawUrl;
  const idx = rawUrl.indexOf('://');
  if (idx <= 0) return rawUrl;
  const scheme = rawUrl.slice(0, idx).toLowerCase();
  if (scheme === 'http' || scheme === 'https' || scheme === 'file' || scheme === 'data' || scheme === 'about') {
    return rawUrl;
  }
  if (schemes.indexOf(scheme) < 0 && scheme !== 'capacitor' && scheme !== 'ionic') {
    return rawUrl;
  }
  const rest = rawUrl.slice(idx + 3);
  const slashIdx = rest.indexOf('/');
  const pathPart = slashIdx >= 0 ? rest.slice(slashIdx) : '/';
  return `https://${scheme}.harmonios.local${pathPart}`;
}

@Component
struct HostWebViewItem {
  @ObjectLink item: HostWebViewOverlay;
  @Prop hostVisible: boolean = true;
  @Prop appBundleDir: string = '';
  onPostEvent: (type: string, webViewId: number, evalId: number, arg1: string, arg2: string, arg3: string, flags: number) => void =
    () => {};
  onExecuteCommand: (item: HostWebViewOverlay, cmd: WebViewCommand) => void = () => {};
  onOpenExternalUrl: (url: string) => void = () => {};

  private proxy: WebViewBridgeProxy = new WebViewBridgeProxy((name: string, bodyJson: string) => {
    this.onPostEvent('scriptMessage', this.item.id, 0, name, bodyJson, '', 0);
  });

  private injectShim(): void {
    if (!this.item.attached) return;
    try {
      this.item.controller.runJavaScript(buildWebKitBridgeShim(this.item.handlers)).catch(() => {});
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

  private interceptBundleSchemeRequest(requestUrl: string): WebResourceResponse | null {
    if (!this.appBundleDir || !requestUrl) return null;
    const prefix = 'https://';
    if (!requestUrl.startsWith(prefix)) return null;
    const hostEnd = requestUrl.indexOf('/', prefix.length);
    const host = (hostEnd >= 0 ? requestUrl.slice(prefix.length, hostEnd) : requestUrl.slice(prefix.length)).toLowerCase();
    const suffix = '.harmonios.local';
    if (!host.endsWith(suffix)) return null;
    const rawPath = hostEnd >= 0 ? requestUrl.slice(hostEnd + 1) : '';
    const qIdx = rawPath.indexOf('?');
    const hIdx = rawPath.indexOf('#');
    let cleanPath = rawPath;
    if (qIdx >= 0) cleanPath = cleanPath.slice(0, qIdx);
    if (hIdx >= 0 && (qIdx < 0 || hIdx < qIdx)) cleanPath = cleanPath.slice(0, hIdx);
    try { cleanPath = decodeURIComponent(cleanPath); } catch (_) {}
    while (cleanPath.startsWith('/')) cleanPath = cleanPath.slice(1);
    if (cleanPath.indexOf('..') >= 0) return null;
    const rel = cleanPath.length > 0 ? cleanPath : 'index.html';
    const candidates: string[] = [
      `${this.appBundleDir}/public/${rel}`,
      `${this.appBundleDir}/www/${rel}`,
      `${this.appBundleDir}/${rel}`,
    ];
    if (rel.indexOf('.') < 0) {
      candidates.push(`${this.appBundleDir}/public/${rel}/index.html`);
      candidates.push(`${this.appBundleDir}/public/index.html`);
      candidates.push(`${this.appBundleDir}/www/index.html`);
    }
    let resolved = '';
    for (const candidate of candidates) {
      try {
        if (fs.accessSync(candidate) && fs.statSync(candidate).isFile()) {
          resolved = candidate;
          break;
        }
      } catch (_) {}
    }
    if (!resolved) {
      hilog.warn(0x484d, 'HarmoniosWebKit', 'Scheme intercept 404 url=%{public}s rel=%{public}s', requestUrl, rel);
      const notFound = new WebResourceResponse();
      notFound.setResponseData('');
      notFound.setResponseMimeType('text/plain');
      notFound.setResponseEncoding('utf-8');
      notFound.setResponseCode(404);
      notFound.setReasonMessage('Not Found');
      notFound.setResponseIsReady(true);
      return notFound;
    }
    try {
      const stat = fs.statSync(resolved);
      const buf = new ArrayBuffer(stat.size);
      if (stat.size > 0) {
        const file = fs.openSync(resolved, fs.OpenMode.READ_ONLY);
        try {
          fs.readSync(file.fd, buf, { length: stat.size });
        } finally {
          fs.closeSync(file);
        }
      }
      const mime = guessMimeType(resolved);
      const resp = new WebResourceResponse();
      if (mime === 'text/html') {
        const rawHtml = util.TextDecoder.create('utf-8').decodeToString(new Uint8Array(buf));
        resp.setResponseData(injectShimIntoHtml(rawHtml, this.item.handlers, this.item.userScripts));
        resp.setResponseEncoding('utf-8');
      } else {
        resp.setResponseData(buf);
        if (mime.startsWith('text/') || mime === 'application/javascript' || mime === 'application/json' || mime === 'image/svg+xml') {
          resp.setResponseEncoding('utf-8');
        }
      }
      resp.setResponseMimeType(mime);
      resp.setResponseCode(200);
      resp.setReasonMessage('OK');
      resp.setResponseHeader([
        { headerKey: 'Access-Control-Allow-Origin', headerValue: '*' },
        { headerKey: 'Cache-Control', headerValue: 'no-cache' }
      ]);
      resp.setResponseIsReady(true);
      hilog.info(0x484d, 'HarmoniosWebKit', 'Scheme intercept 200 url=%{public}s -> %{public}s (%{public}s, %{public}d B)',
        requestUrl, rel, mime, stat.size);
      return resp;
    } catch (err) {
      hilog.error(0x484d, 'HarmoniosWebKit', 'Scheme intercept read failed %{public}s: %{public}s', resolved, String(err));
      return null;
    }
  }

  private controllerAttached: boolean = false;

  private flushPendingCommands(): void {
    if (!this.controllerAttached || this.item.attached) return;
    this.item.attached = true;
    const queued = this.item.pendingCommands.splice(0, this.item.pendingCommands.length);
    for (const cmd of queued) {
      this.onExecuteCommand(this.item, cmd);
    }
  }

  build() {
    Web({ src: 'about:blank', controller: this.item.controller })
      .position({ x: this.item.x, y: this.item.y })
      .width(Math.max(1, this.item.w))
      .height(Math.max(1, this.item.h))
      .visibility(this.hostVisible && this.item.visible ? Visibility.Visible : Visibility.Hidden)
      .hitTestBehavior(this.hostVisible && this.item.visible ? HitTestMode.Default : HitTestMode.None)
      .javaScriptAccess(true)
      .domStorageAccess(true)
      .fileAccess(true)
      .metaViewport(true)
      .mixedMode(MixedMode.All)
      .multiWindowAccess(true)
      .onLoadIntercept((event: OnLoadInterceptEvent): boolean => {
        try {
          const url = event?.data?.getRequestUrl() || '';
          const colonIdx = url.indexOf(':');
          if (colonIdx <= 0) return false;
          const scheme = url.slice(0, colonIdx).toLowerCase();
          if (scheme === 'http' || scheme === 'https' || scheme === 'file' ||
            scheme === 'data' || scheme === 'about' || scheme === 'javascript' || scheme === 'blob') {
            return false;
          }
          if (this.item.schemes.indexOf(scheme) >= 0 || scheme === 'capacitor' || scheme === 'ionic') {
            return false;
          }
          hilog.info(0x484d, 'HarmoniosWebKit', 'Intercepting external URL scheme in WebView: %{public}s', url);
          this.onOpenExternalUrl(url);
          return true;
        } catch (_) {
          return false;
        }
      })
      .onWindowNew((event: OnWindowNewEvent) => {
        try {
          const url = event?.targetUrl || '';
          if (url.length > 0 && url !== 'about:blank') {
            hilog.info(0x484d, 'HarmoniosWebKit', 'Opening target=_blank / window.open externally: %{public}s', url);
            this.onOpenExternalUrl(url);
          }
          event?.handler?.setWebController(null);
        } catch (_) {}
      })
      .onInterceptRequest((event: OnInterceptRequestEvent): WebResourceResponse | null => {
        try {
          const url = event?.request?.getRequestUrl() || '';
          return this.interceptBundleSchemeRequest(url);
        } catch (_) {
          return null;
        }
      })
      .javaScriptProxy({
        object: this.proxy,
        name: '__hmBridge',
        methodList: ['post'],
        controller: this.item.controller
      })
      .onControllerAttached(() => {
        this.controllerAttached = true;
        // Defer flushing queued loadUrl/loadData until initial `about:blank`
        // finishes in onPageEnd so ArkWeb's initial src load cannot overwrite
        // a queued file:// or https:// navigation; fallback after 150ms.
        setTimeout(() => {
          this.flushPendingCommands();
        }, 150);
      })
      .onPageBegin((event: OnPageBeginEvent) => {
        if (!this.item.hasLoaded) return;
        const url = event.url || '';
        if (url === '' || url === 'about:blank') return;
        this.injectShim();
        this.onPostEvent('didStart', this.item.id, 0, url, '', '', 0);
      })
      .onPageEnd((event: OnPageEndEvent) => {
        if (!this.item.attached) {
          this.flushPendingCommands();
          return;
        }
        if (!this.item.hasLoaded) return;
        const url = event.url || '';
        if (url === '' || url === 'about:blank') return;
        this.injectShim();
        let title = '';
        try { title = this.item.controller.getTitle() || ''; } catch (_) {}
        this.onPostEvent('didFinish', this.item.id, 0, url, title, '', this.navFlags());
      })
      .onTitleReceive((event: OnTitleReceiveEvent) => {
        if (!this.item.hasLoaded) return;
        this.onPostEvent('titleChanged', this.item.id, 0, event.title || '', '', '', 0);
      })
      .onErrorReceive((event: OnErrorReceiveEvent) => {
        if (!this.item.hasLoaded) return;
        try {
          if (event.request && !event.request.isMainFrame()) return;
        } catch (_) {}
        let info = 'Load error';
        try { info = event.error.getErrorInfo() || info; } catch (_) {}
        this.onPostEvent('didFail', this.item.id, 0, info, '', '', 0);
      })
  }
}

@Entry({ useSharedStorage: true })
@Component
struct AppRunner {
  @LocalStorageLink('benchmarkTrace') benchmark?: BenchmarkTrace = undefined;
  @LocalStorageLink('currentAppWant') @Watch('targetAppChanged') currentWant: Want = {};
  @LocalStorageLink('incomingWantSeq') @Watch('incomingWantSeqChanged') incomingWantSeq: number = 0;
  @LocalStorageLink('guestActive') @Watch('guestActiveChanged') guestActive: boolean = true;
  @State appName: string = 'Harmonios';
  @State bundleId: string = 'devplaceholder.HDPAWPTN.SwiftUIHelloWorld';
  @State rendererStatus: string = '初始化渲染表面';
  @State launchElapsedText: string = '0 ms';
  @State launchFailure: string = '';
  private launchStartMs: number = 0;
  private launchElapsedTimer: number = -1;
  @State showCrashScreen: boolean = false;
  @State crashSummaryText: string = '';
  @State crashLogFilePath: string = '';
  @State crashLogText: string = '';
  @State isRunning: boolean = true;
  @State frameVisible: boolean = false;
  @State splashSpec: SplashSpec | null = null;
  @State webViews: HostWebViewOverlay[] = [];
  @State appBundleDir: string = '';
  @State glesActive: boolean = false;

  private splashImages: Map<string, image.PixelMap> = new Map<string, image.PixelMap>();

  @LocalStorageLink('guestInterfaceStyle') @Watch('guestInterfaceStyleChanged') guestInterfaceStyle: number = 0;
  @LocalStorageLink('safeTop') @Watch('safeAreaChanged') safeTop: number = 0;
  @LocalStorageLink('safeBottom') @Watch('safeAreaChanged') safeBottom: number = 0;
  @LocalStorageLink('safeLeft') @Watch('safeAreaChanged') safeLeft: number = 0;
  @LocalStorageLink('safeRight') @Watch('safeAreaChanged') safeRight: number = 0;

  private renderController: GuestSurfaceController = new GuestSurfaceController(() => this.attachRenderSurface());
  private glesController: GuestSurfaceController = new GuestSurfaceController(() => this.attachGlesSurface(true));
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
  private managedHandle: number = 0;
  private managedStateTimer: number = -1;
  private managedStateLogTicks: number = 0;
  private lastStatusBarHidden: number = -1;
  private lastStatusBarStyle: number = -1;
  private lastOrientationMask: number = 0;
  private crashHandled: boolean = false;
  private textFocusTimer: number = -1;
  private webViewTimer: number = -1;
  private springBoardLaunchTimer: number = -1;
  private lastSpringBoardLaunchTs: number = 0;
  private inputAttached: boolean = false;
  private inputAttaching: boolean = false;
  private inputPageActive: boolean = false;
  private inputPageGeneration: number = 0;
  private nextInputAttempt: number = 0;
  private readonly inputController = inputMethod.getInputMethodController();
  private readonly onTextInsert = (text: string): void => {
    if (this.managedHandle > 0) this.runtime?.dispatchGuestSessionText(this.managedHandle, 0, text, 0);
  };
  private readonly onTextDelete = (count: number): void => {
    if (this.managedHandle > 0) this.runtime?.dispatchGuestSessionText(this.managedHandle, 1, '', Math.min(256, Math.max(0, count)));
  };
  private readonly onKeyboardStatus = (status: inputMethod.KeyboardStatus): void => {
    if (status === inputMethod.KeyboardStatus.HIDE && this.managedHandle > 0) {
      this.runtime?.dispatchGuestSessionText(this.managedHandle, 2, '', 0);
      setTimeout(() => { this.updateTextFocus(); }, 30);
    }
  };
  private readonly onKeyboardDone = (_key: inputMethod.FunctionKey): void => {
    if (this.managedHandle > 0) {
      this.runtime?.dispatchGuestSessionText(this.managedHandle, 3, '', 0);
      setTimeout(() => { this.updateTextFocus(); }, 30);
    }
  };
  private async updateTextFocus(): Promise<void> {
    if (!this.inputPageActive || !this.runtime || this.managedHandle <= 0) return;
    const focused = this.guestActive && this.runtime.getGuestSessionTextFocus(this.managedHandle);
    if (focused && !this.inputAttached && !this.inputAttaching && Date.now() >= this.nextInputAttempt) {
      this.inputAttaching = true;
      const generation = this.inputPageGeneration;
      let attached = false;
      try {
        await this.inputController.attach(true, {
          inputAttribute: { textInputType: inputMethod.TextInputType.TEXT, enterKeyType: inputMethod.EnterKeyType.DONE }
        });
        attached = true;
        // Focus or visibility may have changed while the platform attached.
        // Do not register callbacks on a page which has already gone away.
        if (generation !== this.inputPageGeneration || !this.inputPageActive || !this.guestActive || !this.runtime ||
          this.managedHandle <= 0 || !this.runtime.getGuestSessionTextFocus(this.managedHandle)) {
          await this.inputController.detach().catch(() => {});
          return;
        }
        this.inputController.on('insertText', this.onTextInsert);
        this.inputController.on('deleteLeft', this.onTextDelete);
        this.inputController.on('sendKeyboardStatus', this.onKeyboardStatus);
        this.inputController.on('sendFunctionKey', this.onKeyboardDone);
        this.inputAttached = true;
        hilog.info(0x484d, 'HarmoniosInput', 'Host input method attached');
      } catch (error) {
        // Registration may fail after a successful attach. Remove whichever
        // callbacks were installed before the error, then release the client.
        if (attached) {
          this.removeInputListeners();
          await this.inputController.detach().catch(() => {});
        }
        this.nextInputAttempt = Date.now() + 3000;
        hilog.error(0x484d, 'HarmoniosInput', 'Host input method attach failed: %{public}s', String(error));
      } finally {
        this.inputAttaching = false;
      }
    } else if (!focused && this.inputAttached) {
      this.inputAttached = false;
      this.inputAttaching = true;
      this.removeInputListeners();
      try { await this.inputController.detach().catch(() => {}); }
      finally { this.inputAttaching = false; }
    }
  }
  private removeInputListeners(): void {
    try { this.inputController.off('insertText', this.onTextInsert); } catch (_) {}
    try { this.inputController.off('deleteLeft', this.onTextDelete); } catch (_) {}
    try { this.inputController.off('sendKeyboardStatus', this.onKeyboardStatus); } catch (_) {}
    try { this.inputController.off('sendFunctionKey', this.onKeyboardDone); } catch (_) {}
  }
  private readCrashReportFile(path: string): string {
    if (!path || path.length === 0) return '';
    try {
      if (!fs.accessSync(path)) return '';
      const stat = fs.statSync(path);
      const size = Math.min(Math.max(stat.size, 0), 65536);
      if (size <= 0) return '';
      const file = fs.openSync(path, fs.OpenMode.READ_ONLY);
      try {
        const buffer = new ArrayBuffer(size);
        const readLen = fs.readSync(file.fd, buffer, { length: size });
        const raw = util.TextDecoder.create('utf-8').decodeToString(new Uint8Array(buffer.slice(0, readLen)));
        try {
          return JSON.stringify(JSON.parse(raw), null, 2);
        } catch (_) {
          return raw;
        }
      } finally {
        fs.closeSync(file);
      }
    } catch (_) {
      return '';
    }
  }

  private copyCrashLog(): void {
    const content = this.crashLogText || this.crashSummaryText || this.launchFailure;
    if (!content) return;
    try {
      const data = pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, content);
      pasteboard.getSystemPasteboard().setData(data).then(() => {
        try {
          this.getUIContext().getPromptAction().showToast({
            message: '已复制崩溃日志到剪贴板',
            duration: 2000
          });
        } catch (_) {}
      }).catch((err: Object) => {
        hilog.error(0x484d, 'HarmoniosCrash', 'Copy crash log failed: %{public}s', String(err));
      });
    } catch (err) {
      hilog.error(0x484d, 'HarmoniosCrash', 'Copy crash log exception: %{public}s', String(err));
    }
  }

  private exitAfterCrash(): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      context.terminateSelf().catch(() => {});
    } catch (_) {}
  }

  private restartApp(): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const want: Want = {
        bundleName: context.abilityInfo.bundleName,
        abilityName: context.abilityInfo.name,
        moduleName: context.abilityInfo.moduleName,
        parameters: this.currentWant?.parameters
      };
      try {
        context.getApplicationContext().restartApp(want);
        return;
      } catch (err) {
        hilog.warn(0x484d, 'AppRunner', 'ApplicationContext.restartApp failed, trying UIAbilityContext: %{public}s', String(err));
      }
      context.restartApp(want).catch((err: Object) => {
        hilog.warn(0x484d, 'AppRunner', 'UIAbilityContext.restartApp failed, falling back to startAbility: %{public}s', String(err));
        context.startAbility(want).then(() => {
          context.terminateSelf().catch(() => {});
        }).catch(() => {});
      });
    } catch (e) {
      hilog.error(0x484d, 'AppRunner', 'restartApp failed: %{public}s', String(e));
    }
  }

  private handleGuestCrash(rawState: string, snapshot: ManagedGuestStateSnapshot): void {
    if (this.crashHandled) return;
    this.crashHandled = true;
    const handle = this.managedHandle;
    this.managedHandle = 0;
    if (this.managedStateTimer >= 0) { clearInterval(this.managedStateTimer); this.managedStateTimer = -1; }
    if (this.textFocusTimer >= 0) { clearInterval(this.textFocusTimer); this.textFocusTimer = -1; }
    if (this.webViewTimer >= 0) { clearInterval(this.webViewTimer); this.webViewTimer = -1; }
    if (this.springBoardLaunchTimer >= 0) { clearInterval(this.springBoardLaunchTimer); this.springBoardLaunchTimer = -1; }
    this.webViews = [];
    if (this.inputAttached) {
      this.inputAttached = false;
      this.removeInputListeners();
      this.inputController.detach().catch(() => {});
    }
    const detail = snapshot.crashSummary && snapshot.crashSummary.length > 0
      ? snapshot.crashSummary
      : (snapshot.status || `signal ${snapshot.terminalSignal ?? 0}`);
    const logPath = snapshot.crashLogPath ?? '';
    hilog.error(0x484d, 'HarmoniosCrash',
      'Guest terminated unexpectedly app=%{public}s bundle=%{public}s detail=%{public}s log=%{public}s',
      this.appName, this.bundleId, detail, logPath);
    hilog.info(0x484d, 'ManagedGuestState', 'guest=%{public}s module=__HM_MODULE_NAME__ state=%{public}s',
      this.bundleId, rawState);
    const reportBody = this.readCrashReportFile(logPath);
    const header =
      `App: ${this.appName} (${this.bundleId})\n` +
      `Summary: ${detail}\n` +
      (logPath ? `Log File: ${logPath}\n` : '');
    this.crashSummaryText = detail;
    this.crashLogFilePath = logPath;
    this.crashLogText = reportBody ? `${header}\n${reportBody}` : `${header}\n${rawState}`;
    this.showCrashScreen = true;
    this.frameVisible = false;
    this.stopLaunchTimer();
    this.launchFailure = detail;
    this.rendererStatus = `Crashed: ${detail}`;
    try {
      this.getUIContext().getPromptAction().showToast({
        message: `${this.appName} 发生崩溃，可查看或复制日志`,
        duration: 2500
      });
    } catch (_) {}
    if (handle > 0 && this.runtime) {
      this.runtime.stopGuestSession(handle).catch(() => {});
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
      if (this.frameVisible || this.showCrashScreen || this.launchFailure.length > 0) {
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

  private updateBootStatus(snapshot: ManagedGuestStateSnapshot): void {
    if (this.frameVisible || this.showCrashScreen || this.launchFailure.length > 0) return;
    const glesActive = Boolean(snapshot.glesActive);
    const appExecuted = Boolean(snapshot.appExecuted);
    const dyldEntryNs = typeof snapshot.dyldEntryNs === 'number' ? snapshot.dyldEntryNs : 0;
    const dataFaultLoaded = typeof snapshot.dataFaultLoaded === 'number' ? snapshot.dataFaultLoaded : 0;
    const liveMetalTextures = typeof snapshot.liveMetalTextures === 'number' ? snapshot.liveMetalTextures : 0;
    const liveMetalPipelines = typeof snapshot.liveMetalPipelines === 'number' ? snapshot.liveMetalPipelines : 0;
    const scenePaints = typeof snapshot.scenePaints === 'number' ? snapshot.scenePaints : 0;
    const sceneReady = Boolean(snapshot.sceneFrameObserverReady);
    const windowPtr = typeof snapshot.window === 'string' ? snapshot.window : '';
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

  private pollManagedState(): void {
    if (this.managedHandle <= 0 || this.crashHandled) return;
    let rawState = '';
    try {
      rawState = this.ensureRuntime().getGuestSessionState(this.managedHandle);
    } catch (_) {
      return;
    }
    this.managedStateLogTicks++;
    if (this.managedStateLogTicks % 5 === 0) {
      hilog.info(0x484d, 'ManagedGuestState', 'guest=%{public}s module=__HM_MODULE_NAME__ state=%{public}s',
        this.bundleId, rawState);
    }
    try {
      const snapshot = JSON.parse(rawState) as ManagedGuestStateSnapshot;
      this.updateBootStatus(snapshot);
      this.syncGuestStatusBar(snapshot.statusBarHidden, snapshot.statusBarStyle);
      this.syncGuestOrientation(snapshot.orientationMask);
      const nextGles = Boolean(snapshot.glesActive);
      if (nextGles !== this.glesActive) {
        this.glesActive = nextGles;
        if (nextGles && !this.frameVisible) {
          this.frameVisible = true;
          this.stopLaunchTimer();
        }
      }
      if (snapshot.stopRequested) {
        const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
        hilog.info(0x484d, 'AppRunner', 'Guest requested exit; terminating ability');
        hostContext?.terminateSelf().catch(() => {});
        return;
      }
      if (snapshot.finished && !snapshot.stopRequested) {
        this.handleGuestCrash(rawState, snapshot);
      }
    } catch (_) {}
  }

  private syncGuestStatusBar(hidden?: number, style?: number): void {
    const nextHidden = (typeof hidden === 'number' && hidden >= 0) ? hidden : this.lastStatusBarHidden;
    const nextStyle = (typeof style === 'number' && style >= 0) ? style : this.lastStatusBarStyle;
    const hiddenChanged = nextHidden !== this.lastStatusBarHidden && nextHidden >= 0;
    const styleChanged = nextStyle !== this.lastStatusBarStyle && nextStyle >= 0;
    if (!hiddenChanged && !styleChanged) return;
    this.lastStatusBarHidden = nextHidden;
    this.lastStatusBarStyle = nextStyle;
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
      hilog.info(0x484d, 'AppRunner',
        'Synced iOS status bar hidden=%{public}d style=%{public}d color=%{public}s',
        nextHidden, nextStyle, contentColor);
    }).catch(() => {});
  }

  private syncGuestOrientation(mask?: number): void {
    if (typeof mask !== 'number' || mask <= 0 || mask === this.lastOrientationMask) return;
    this.lastOrientationMask = mask;
    const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
    if (!hostContext) return;
    const hasPortrait = (mask & 0x06) !== 0; // Portrait (2) | PortraitUpsideDown (4)
    const hasLandscape = (mask & 0x18) !== 0; // LandscapeRight (8) | LandscapeLeft (16)
    let preferred = window.Orientation.PORTRAIT;
    if (hasLandscape && !hasPortrait) {
      if ((mask & 0x18) === 0x18) {
        preferred = window.Orientation.AUTO_ROTATION_LANDSCAPE;
      } else if ((mask & 0x10) !== 0) {
        preferred = window.Orientation.LANDSCAPE;
      } else {
        preferred = window.Orientation.LANDSCAPE_INVERTED;
      }
    } else if (hasPortrait && !hasLandscape) {
      if ((mask & 0x06) === 0x06) {
        preferred = window.Orientation.AUTO_ROTATION_PORTRAIT;
      } else if ((mask & 0x02) !== 0) {
        preferred = window.Orientation.PORTRAIT;
      } else {
        preferred = window.Orientation.PORTRAIT_INVERTED;
      }
    } else if (hasPortrait && hasLandscape) {
      preferred = window.Orientation.AUTO_ROTATION_RESTRICTED;
    }
    window.getLastWindow(hostContext).then((win: window.Window) => {
      win.setPreferredOrientation(preferred).catch(() => {});
      hilog.info(0x484d, 'AppRunner',
        'Synced iOS orientation mask=0x%{public}x preferred=%{public}d', mask, preferred);
    }).catch(() => {});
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
      const landIdx = text.indexOf('UIInterfaceOrientationLandscape', keyIdx);
      if (landIdx < 0) return false;
      const portIdx = text.indexOf('UIInterfaceOrientationPortrait', keyIdx);
      if (portIdx >= 0 && portIdx < landIdx) return false;
      const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      if (!hostContext) return false;
      const win = await window.getLastWindow(hostContext);
      await win.setPreferredOrientation(window.Orientation.AUTO_ROTATION_LANDSCAPE);
      this.lastOrientationMask = 24;
      hilog.info(0x484d, 'AppRunner', 'Pre-oriented landscape from Info.plist before guest start');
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
    this.inputPageActive = false;
    this.inputPageGeneration++;
    this.stopLaunchTimer();
    if (this.managedStateTimer >= 0) clearInterval(this.managedStateTimer);
    this.managedStateTimer = -1;
    if (this.textFocusTimer >= 0) clearInterval(this.textFocusTimer);
    this.textFocusTimer = -1;
    if (this.webViewTimer >= 0) clearInterval(this.webViewTimer);
    this.webViewTimer = -1;
    if (this.springBoardLaunchTimer >= 0) clearInterval(this.springBoardLaunchTimer);
    this.springBoardLaunchTimer = -1;
    this.webViews = [];
    if (this.inputAttached) {
      this.inputAttached = false;
      this.removeInputListeners();
      this.inputController.detach().catch(() => {});
    }
    if (this.managedHandle > 0 && !this.crashHandled && this.runtime) {
      const handle = this.managedHandle;
      this.detachRenderSurface();
      this.managedHandle = 0;
      this.runtime.stopGuestSession(handle).catch(() => {});
    }
    this.releaseSplashImages();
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
      hilog.info(0x484d, 'AppRunner', 'Loaded iOS splash: bg=%{public}s/%{public}s elements=%{public}d images=%{public}d',
        spec.backgroundColor, spec.backgroundColorDark, spec.elements ? spec.elements.length : 0, imgs.size);
    } catch (_) {
      // No target/splash.json in bundle — fall back to default launch overlay.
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
  private postWebViewEvent(type: string, webViewId: number, evalId: number, arg1: string, arg2: string, arg3: string, flags: number): void {
    if (this.managedHandle <= 0 || !this.runtime) return;
    try {
      this.runtime.postGuestSessionWebViewEvent(this.managedHandle, type, webViewId, evalId, arg1, arg2, arg3, flags);
    } catch (error) {
      hilog.error(0x484d, 'HarmoniosWebKit', 'postWebViewEvent failed: %{public}s', String(error));
    }
  }

  private executeWebViewCommand(item: HostWebViewOverlay, cmd: WebViewCommand): void {
    if (!item.attached) {
      item.pendingCommands.push(cmd);
      return;
    }
    try {
      if (cmd.op === 'loadHtml') {
        item.hasLoaded = true;
        const baseUrl = cmd.arg2 && cmd.arg2.length > 0 ? cmd.arg2 : 'https://harmonios.local/';
        const html = injectShimIntoHtml(cmd.arg1 || '', item.handlers, item.userScripts);
        item.controller.loadData(html, 'text/html', 'UTF-8', baseUrl, baseUrl);
      } else if (cmd.op === 'loadUrl') {
        item.hasLoaded = true;
        const targetUrl = rewriteCustomSchemeUrl(cmd.arg1 || 'about:blank', item.schemes);
        if (targetUrl !== cmd.arg1) {
          hilog.info(0x484d, 'HarmoniosWebKit', 'Rewrote custom scheme URL %{public}s -> %{public}s',
            cmd.arg1 || '', targetUrl);
        }
        item.controller.loadUrl(targetUrl);
      } else if (cmd.op === 'evalJs') {
        const evalId = cmd.evalId;
        const id = item.id;
        item.controller.runJavaScript(cmd.arg1 || '').then((result: string) => {
          this.postWebViewEvent('evalResult', id, evalId, result ?? 'null', '', '', 1);
        }).catch((err: Object) => {
          this.postWebViewEvent('evalResult', id, evalId, String(err), '', '', 0);
        });
      } else if (cmd.op === 'reload') {
        item.controller.refresh();
      } else if (cmd.op === 'goBack') {
        if (item.controller.accessBackward()) item.controller.backward();
      } else if (cmd.op === 'goForward') {
        if (item.controller.accessForward()) item.controller.forward();
      } else if (cmd.op === 'stopLoading') {
        item.controller.stop();
      }
    } catch (error) {
      hilog.error(0x484d, 'HarmoniosWebKit', 'Command %{public}s failed id=%{public}d: %{public}s',
        cmd.op, item.id, String(error));
      if (cmd.op === 'evalJs') {
        this.postWebViewEvent('evalResult', item.id, cmd.evalId, String(error), '', '', 0);
      }
    }
  }

  private docPickerActive: boolean = false;
  private shareActive: boolean = false;
  private guestDataRoot: string = '';
  private lastDeliveredWantKey: string = '';

  private deliverIncomingWant(want: Want | undefined): void {
    if (!want || this.managedHandle <= 0 || !this.runtime) return;
    const uris: Array<string> = [];
    if (want.uri && want.uri.length > 0) {
      uris.push(want.uri);
    }
    const params = want.parameters;
    if (params) {
      const openUrlParam = params['openUrl'];
      if (typeof openUrlParam === 'string' && openUrlParam.length > 0 && uris.indexOf(openUrlParam) < 0) {
        uris.push(openUrlParam);
      }
      const streamA = params['ability.params.stream'];
      if (Array.isArray(streamA)) {
        for (let i = 0; i < streamA.length; i++) {
          const v = String(streamA[i]);
          if (v.length > 0 && uris.indexOf(v) < 0) uris.push(v);
        }
      } else if (typeof streamA === 'string' && streamA.length > 0 && uris.indexOf(streamA) < 0) {
        uris.push(streamA);
      }
      const streamB = params['ohos.aafwk.param.stream'];
      if (Array.isArray(streamB)) {
        for (let i = 0; i < streamB.length; i++) {
          const v = String(streamB[i]);
          if (v.length > 0 && uris.indexOf(v) < 0) uris.push(v);
        }
      }
    }
    if (uris.length === 0) return;
    const wantKey = `${this.managedHandle}:${this.incomingWantSeq}:${uris.join('|')}`;
    if (wantKey === this.lastDeliveredWantKey) return;
    this.lastDeliveredWantKey = wantKey;

    const inboxDir = this.guestDataRoot.length > 0 ? `${this.guestDataRoot}/Documents/Inbox` : '';
    if (inboxDir.length > 0) {
      try {
        if (!fs.accessSync(inboxDir)) fs.mkdirSync(inboxDir, true);
      } catch (_) {}
    }
    for (let i = 0; i < uris.length; i++) {
      const rawUri = uris[i];
      if ((rawUri.startsWith('file://') || rawUri.startsWith('datashare://') || rawUri.startsWith('/')) && inboxDir.length > 0) {
        try {
          const tail = rawUri.substring(rawUri.lastIndexOf('/') + 1);
          let fileName = tail;
          try { fileName = decodeURIComponent(tail); } catch (_) {}
          if (!fileName || fileName === '.' || fileName === '..') fileName = `shared_${Date.now()}_${i}`;
          fileName = fileName.replace(/[\/\\]/g, '_');
          const dstPath = `${inboxDir}/${fileName}`;
          const srcFile = fs.openSync(rawUri, fs.OpenMode.READ_ONLY);
          try {
            fs.copyFileSync(srcFile.fd, dstPath);
          } finally {
            fs.closeSync(srcFile);
          }
          const guestUrl = `file:///HarmoniosData/Documents/Inbox/${fileName}`;
          this.runtime.postGuestSessionOpenUrl(this.managedHandle, guestUrl);
          hilog.info(0x484d, 'HarmoniosShare', 'Delivered incoming file to Inbox: %{public}s', guestUrl);
        } catch (err) {
          hilog.error(0x484d, 'HarmoniosShare', 'Copy incoming shared uri failed: %{public}s', String(err));
        }
      } else {
        this.runtime.postGuestSessionOpenUrl(this.managedHandle, rawUri);
        hilog.info(0x484d, 'HarmoniosShare', 'Delivered incoming URL: %{public}s', rawUri);
      }
    }
  }

  private pollShare(): void {
    if (this.managedHandle <= 0 || !this.runtime || this.shareActive) return;
    let raw = '';
    try {
      raw = this.runtime.pollGuestSessionShare(this.managedHandle);
    } catch (_) {
      return;
    }
    if (!raw || raw.length === 0) return;
    let req: ShareReq;
    try {
      req = JSON.parse(raw) as ShareReq;
    } catch (_) {
      return;
    }
    if (!req.items || req.items.length === 0) {
      this.runtime.postGuestSessionShareResult(this.managedHandle, req.id, false);
      return;
    }
    this.shareActive = true;
    const handle = this.managedHandle;
    const ctx = getContext(this) as common.UIAbilityContext;
    try {
      let sharedData: systemShare.SharedData | undefined = undefined;
      for (let i = 0; i < req.items.length; i++) {
        const item = req.items[i];
        let record: systemShare.SharedRecord | undefined = undefined;
        if (item.type === 'text') {
          record = {
            utd: utd.UniformDataType.PLAIN_TEXT,
            content: item.value,
            title: item.title && item.title.length > 0 ? item.title : undefined
          };
        } else if (item.type === 'url') {
          record = {
            utd: utd.UniformDataType.HYPERLINK,
            content: item.value,
            title: item.title && item.title.length > 0 ? item.title : undefined
          };
        } else if (item.type === 'file') {
          const dotIdx = item.value.lastIndexOf('.');
          const ext = dotIdx >= 0 ? item.value.substring(dotIdx) : '';
          let utdId: string = utd.UniformDataType.FILE;
          try {
            if (ext.length > 1) {
              const resolved = utd.getUniformDataTypeByFilenameExtension(ext);
              if (resolved && resolved.length > 0) utdId = resolved;
            }
          } catch (_) {}
          const uri = fileUri.getUriFromPath(item.value);
          record = {
            utd: utdId,
            uri: uri,
            title: item.title && item.title.length > 0 ? item.title : undefined
          };
        }
        if (record) {
          if (!sharedData) {
            sharedData = new systemShare.SharedData(record);
          } else {
            sharedData.addRecord(record);
          }
        }
      }
      if (!sharedData) {
        this.runtime.postGuestSessionShareResult(handle, req.id, false);
        this.shareActive = false;
        return;
      }
      const controller = new systemShare.ShareController(sharedData);
      controller.on('dismiss', () => {
        if (this.shareActive) {
          this.shareActive = false;
          this.runtime?.postGuestSessionShareResult(handle, req.id, true);
        }
      });
      controller.show(ctx, {
        previewMode: systemShare.SharePreviewMode.DEFAULT,
        selectionMode: systemShare.SelectionMode.SINGLE
      }).catch((err: Error) => {
        hilog.error(0x484d, 'HarmoniosShare', 'ShareController.show failed: %{public}s', String(err));
        if (this.shareActive) {
          this.shareActive = false;
          this.runtime?.postGuestSessionShareResult(handle, req.id, false);
        }
      });
    } catch (err) {
      hilog.error(0x484d, 'HarmoniosShare', 'ShareKit bridge error: %{public}s', String(err));
      this.shareActive = false;
      this.runtime?.postGuestSessionShareResult(handle, req.id, false);
    }
  }

  private pollDocumentPicker(): void {
    if (this.managedHandle <= 0 || !this.runtime || this.docPickerActive) return;
    let raw = '';
    try {
      raw = this.runtime.pollGuestSessionDocumentPicker(this.managedHandle);
    } catch (_) {
      return;
    }
    if (!raw || raw.length === 0) return;
    let req: DocPickerReq;
    try {
      req = JSON.parse(raw) as DocPickerReq;
    } catch (_) {
      return;
    }
    this.docPickerActive = true;
    const handle = this.managedHandle;
    const ctx = getContext(this) as common.UIAbilityContext;
    const docPicker = new picker.DocumentViewPicker(ctx);
    const opts = new picker.DocumentSelectOptions();
    opts.maxSelectNumber = req.multiple ? 20 : 1;
    docPicker.select(opts).then((uris: Array<string>) => {
      if (!uris || uris.length === 0) {
        this.runtime?.postGuestSessionDocumentPickerResult(handle, req.id, true, '[]');
        return;
      }
      const pickedDir = `${req.dataRoot}/tmp/hm_picked`;
      try {
        if (!fs.accessSync(pickedDir)) fs.mkdirSync(pickedDir, true);
      } catch (_) {}
      const guestPaths: Array<string> = [];
      for (let i = 0; i < uris.length; i++) {
        const uri = uris[i];
        try {
          const tail = uri.substring(uri.lastIndexOf('/') + 1);
          let fileName = tail;
          try { fileName = decodeURIComponent(tail); } catch (_) {}
          if (!fileName || fileName === '.' || fileName === '..') fileName = `picked_${Date.now()}_${i}`;
          fileName = fileName.replace(/[\/\\]/g, '_');
          const dstPath = `${pickedDir}/${fileName}`;
          const srcFile = fs.openSync(uri, fs.OpenMode.READ_ONLY);
          try {
            fs.copyFileSync(srcFile.fd, dstPath);
          } finally {
            fs.closeSync(srcFile);
          }
          guestPaths.push(`/HarmoniosData/tmp/hm_picked/${fileName}`);
        } catch (err) {
          hilog.error(0x484d, 'HarmoniosDocPicker', 'Copy picked uri failed: %{public}s', String(err));
        }
      }
      this.runtime?.postGuestSessionDocumentPickerResult(
        handle, req.id, guestPaths.length === 0, JSON.stringify(guestPaths));
    }).catch((err: Error) => {
      hilog.error(0x484d, 'HarmoniosDocPicker', 'DocumentViewPicker failed: %{public}s', String(err));
      this.runtime?.postGuestSessionDocumentPickerResult(handle, req.id, true, '[]');
    }).finally(() => {
      this.docPickerActive = false;
    });
  }

  private pollHttpRequests(): void {
    if (this.managedHandle <= 0 || !this.runtime || !this.runtime.pollGuestSessionHttpRequests || !this.runtime.postGuestSessionHttpResponse) {
      return;
    }
    let raw = '';
    try {
      raw = this.runtime.pollGuestSessionHttpRequests(this.managedHandle);
    } catch (_) {
      return;
    }
    if (!raw || raw.length < 3) return;
    let reqs: Array<GuestHttpReq> = [];
    try {
      reqs = JSON.parse(raw) as Array<GuestHttpReq>;
    } catch (_) {
      return;
    }
    const handle = this.managedHandle;
    const b64 = new util.Base64Helper();
    for (let i = 0; i < reqs.length; i++) {
      const req = reqs[i];
      const client = http.createHttp();
      const hdrs: Record<string, string> = {};
      if (req.headers) {
        for (let h = 0; h < req.headers.length; h++) {
          const pair = req.headers[h];
          if (pair && pair.length >= 2 && pair[0]) {
            const lk = pair[0].toLowerCase();
            if (lk === 'content-length' || lk === 'host') continue;
            hdrs[pair[0]] = pair[1] ?? '';
          }
        }
      }
      let methodEnum = http.RequestMethod.GET;
      const m = (req.method || 'GET').toUpperCase();
      if (m === 'POST') methodEnum = http.RequestMethod.POST;
      else if (m === 'PUT') methodEnum = http.RequestMethod.PUT;
      else if (m === 'DELETE') methodEnum = http.RequestMethod.DELETE;
      else if (m === 'HEAD') methodEnum = http.RequestMethod.HEAD;
      else if (m === 'OPTIONS') methodEnum = http.RequestMethod.OPTIONS;
      let extraData: ArrayBuffer | undefined = undefined;
      if (req.bodyBase64 && req.bodyBase64.length > 0) {
        try {
          const bytes = b64.decodeSync(req.bodyBase64);
          extraData = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
        } catch (_) {}
      }
      const timeout = req.timeoutMs > 1000 ? req.timeoutMs : 30000;
      const opts: http.HttpRequestOptions = {
        method: methodEnum,
        header: hdrs,
        extraData: extraData,
        expectDataType: http.HttpDataType.ARRAY_BUFFER,
        connectTimeout: timeout,
        readTimeout: timeout
      };
      client.request(req.url, opts).then((resp: http.HttpResponse) => {
        let outBuf = new ArrayBuffer(0);
        if (resp.result instanceof ArrayBuffer) {
          outBuf = resp.result;
        } else if (typeof resp.result === 'string' && resp.result.length > 0) {
          const enc = util.TextEncoder.create('utf-8').encodeInto(resp.result);
          outBuf = enc.buffer.slice(enc.byteOffset, enc.byteOffset + enc.byteLength);
        }
        let hdrJson = '{}';
        try {
          if (resp.header) hdrJson = JSON.stringify(resp.header);
        } catch (_) {}
        this.runtime?.postGuestSessionHttpResponse?.(
          handle, req.id, Number(resp.responseCode || 200), hdrJson, outBuf, 0, '');
        try { client.destroy(); } catch (_) {}
      }).catch((err: Object) => {
        let msg = '';
        try { msg = JSON.stringify(err); } catch (_) { msg = String(err); }
        this.runtime?.postGuestSessionHttpResponse?.(
          handle, req.id, 0, '{}', new ArrayBuffer(0), -1009, msg);
        try { client.destroy(); } catch (_) {}
      });
    }
  }

  private resolveBundleIdForUrl(rawUrl: string): string {
    const idx = rawUrl.indexOf(':');
    if (idx <= 0) return '';
    const scheme = rawUrl.slice(0, idx).toLowerCase();
    if (scheme === 'prefs' || scheme === 'app-prefs') return 'com.apple.Preferences';
    if (scheme === 'weather') return 'com.apple.weather';
    if (scheme === 'mobilenotes' || scheme === 'notes') return 'com.apple.mobilenotes';
    if (scheme === 'calshow') return 'com.apple.mobilecal';
    if (scheme === 'photos-redirect') return 'com.apple.mobileslideshow';
    if (scheme === 'shortcuts') return 'com.apple.shortcuts';
    if (scheme.startsWith('clock-')) return 'com.apple.mobiletimer';
    if (scheme === 'calculator') return 'com.apple.calculator';
    if (scheme === 'x-apple-reminderkit' || scheme === 'reminders') return 'com.apple.reminders';
    if (scheme === 'shareddocuments' || scheme === 'files') return 'com.apple.DocumentsApp';
    if (scheme === 'camera') return 'com.apple.camera';
    if (scheme === 'stocks') return 'com.apple.stocks';
    if (scheme === 'books' || scheme === 'ibooks') return 'com.apple.iBooks';
    if (scheme === 'shoebox' || scheme === 'wallet') return 'com.apple.Passbook';
    if (scheme === 'voicememos') return 'com.apple.VoiceMemos';
    if (scheme === 'passwords') return 'com.apple.Passwords';
    if (scheme === 'journal') return 'com.apple.journal';
    if (scheme === 'tips') return 'com.apple.tips';
    if (scheme === 'translate') return 'com.apple.Translate';
    if (scheme === 'compass') return 'com.apple.compass';
    if (scheme === 'measure') return 'com.apple.measure';
    if (scheme === 'magnifier') return 'com.apple.Magnifier';
    if (scheme === 'contacts') return 'com.apple.MobileAddressBook';
    if (scheme === 'code') return 'thebaselab.VS-Code';
    if (scheme === 'harmonioshome' || scheme === 'harmonios') return 'fun.oboard.harmonios.home';
    return '';
  }

  private openInHarmonyOS(context: common.UIAbilityContext, url: string, isWebUrl: boolean): void {
    const opts: OpenLinkOptions = { appLinkingOnly: false };
    hilog.info(0x484d, 'AppRunner', 'Opening external URL in HarmonyOS via openLink: %{public}s', url);
    context.openLink(url, opts).catch((openLinkErr: Object) => {
      hilog.warn(0x484d, 'AppRunner', 'openLink failed (%{public}s), falling back to viewData: %{public}s',
        String(openLinkErr), url);
      context.startAbility({
        action: 'ohos.want.action.viewData',
        entities: ['entity.system.browsable'],
        uri: url
      }).catch((browsableErr: Object) => {
        if (isWebUrl) {
          hilog.error(0x484d, 'AppRunner', 'External URL launch failed: %{public}s', String(browsableErr));
          return;
        }
        context.startAbility({
          action: 'ohos.want.action.viewData',
          uri: url
        }).catch((plainErr: Object) => {
          hilog.error(0x484d, 'AppRunner', 'External URL plain viewData failed: %{public}s', String(plainErr));
        });
      });
    });
  }

  private openExternalOrGuestUrl(reqUrl: string, explicitBundleId: string = ''): void {
    const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
    const trimmedUrl = reqUrl.trim();
    let bid = explicitBundleId.trim();
    if (bid.length === 0 && trimmedUrl.length === 0) return;

    if (bid === 'fun.oboard.harmonios.installer') {
      context.startAbility({ bundleName: 'fun.oboard.harmonios.installer', abilityName: 'InstallerAbility' })
        .catch((err: Object) => hilog.error(0x484d, 'AppRunner', 'Installer launch failed: %{public}s', String(err)));
      return;
    }

    const colonIdx = trimmedUrl.indexOf(':');
    const scheme = colonIdx > 0 ? trimmedUrl.substring(0, colonIdx).toLowerCase() : '';
    if (bid.length === 0 && (scheme === 'http' || scheme === 'https')) {
      this.openInHarmonyOS(context, trimmedUrl, true);
      return;
    }

    const flags = bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_HAP_MODULE |
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_ABILITY |
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_SKILL |
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_METADATA;
    const info = bundleManager.getBundleInfoForSelfSync(flags);
    const modules = info.hapModulesInfo || [];

    // 1. Dynamic scheme match across installed iOS guest skills when no explicit bundleId
    if (bid.length === 0 && scheme.length > 0) {
      for (const mod of modules) {
        const abilities = mod.abilitiesInfo || [];
        let matchedSkill = false;
        for (const ab of abilities) {
          const skills = ab.skills || [];
          for (const sk of skills) {
            const uris = sk.uris || [];
            for (const u of uris) {
              if ((u.scheme || '').trim().toLowerCase() === scheme) {
                matchedSkill = true;
                break;
              }
            }
            if (matchedSkill) break;
          }
          if (matchedSkill) break;
        }
        if (matchedSkill) {
          const metas = mod.metadata || [];
          for (const m of metas) {
            if (m.name !== 'harmonios.guest') continue;
            try {
              const guest = JSON.parse(m.value) as SpringBoardGuestMeta;
              if (guest.bundleId) {
                bid = guest.bundleId;
                break;
              }
            } catch (_) {}
          }
        }
        if (bid.length > 0) break;
      }
      if (bid.length === 0) {
        bid = this.resolveBundleIdForUrl(trimmedUrl);
      }
    }

    if (bid.length > 0) {
      for (const mod of modules) {
        const metas = mod.metadata || [];
        for (const m of metas) {
          if (m.name !== 'harmonios.guest') continue;
          try {
            const guest = JSON.parse(m.value) as SpringBoardGuestMeta;
            if (guest.bundleId && guest.bundleId.toLowerCase() === bid.toLowerCase() &&
              guest.moduleName && guest.abilityName) {
              const params: Record<string, Object> = {
                'bundleId': guest.bundleId,
                'appName': guest.name || guest.bundleId
              };
              if (trimmedUrl.length > 0) {
                params['openUrl'] = trimmedUrl;
              }
              const want: Want = {
                bundleName: 'fun.oboard.harmonios',
                moduleName: guest.moduleName,
                abilityName: guest.abilityName,
                uri: trimmedUrl.length > 0 ? trimmedUrl : undefined,
                parameters: params
              };
              hilog.info(0x484d, 'AppRunner', 'Launching %{public}s via foreground GuestAbility (%{public}s/%{public}s)',
                guest.bundleId, guest.moduleName, guest.abilityName);
              context.startAbility(want).catch((err: Object) => {
                hilog.error(0x484d, 'AppRunner', 'Foreground startAbility failed: %{public}s', String(err));
              });
              return;
            }
          } catch (_) {}
        }
      }
    }

    if (trimmedUrl.length > 0) {
      this.openInHarmonyOS(context, trimmedUrl, false);
    }
  }

  private pollSpringBoardHomeLaunch(): void {
    if (!this.guestDataRoot) return;
    const reqPath = `${this.guestDataRoot}/Library/SpringBoard/launch_request.json`;
    try {
      if (!fs.accessSync(reqPath)) return;
      const text = fs.readTextSync(reqPath);
      try { fs.unlinkSync(reqPath); } catch (_) {}
      const req = JSON.parse(text) as SpringBoardLaunchReq;
      const reqUrl = req.url?.trim() ?? '';
      const bid = req.bundleId?.trim() ?? '';
      const ts = req.ts ?? 0;
      if ((bid.length === 0 && reqUrl.length === 0) || (ts > 0 && ts === this.lastSpringBoardLaunchTs)) return;
      this.lastSpringBoardLaunchTs = ts;
      this.openExternalOrGuestUrl(reqUrl, bid);
    } catch (_) {}
  }

  private pollWebViews(): void {
    this.pollHttpRequests();
    this.pollDocumentPicker();
    this.pollShare();
    if (this.managedHandle <= 0 || !this.runtime) return;
    let raw = '';
    try {
      raw = this.runtime.pollGuestSessionWebViews(this.managedHandle);
    } catch (_) {
      return;
    }
    if (!raw || raw.length === 0) {
      if (this.webViews.length > 0) this.webViews = [];
      return;
    }
    let payload: WebViewPollPayload;
    try {
      payload = JSON.parse(raw) as WebViewPollPayload;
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
        existing = new HostWebViewOverlay(snap.id);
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
        if (existing.attached && existing.hasLoaded) {
          try {
            existing.controller.runJavaScript(buildWebKitBridgeShim(existing.handlers)).catch(() => {});
          } catch (_) {}
        }
      }
      const nextSchemes = snap.schemes ?? [];
      if (JSON.stringify(existing.schemes) !== JSON.stringify(nextSchemes)) {
        existing.schemes = nextSchemes.slice();
      }
      const nextUserScripts = snap.userScripts ?? [];
      if (JSON.stringify(existing.userScripts) !== JSON.stringify(nextUserScripts)) {
        existing.userScripts = nextUserScripts.slice();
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
          this.executeWebViewCommand(view, q);
        }
      }
    }
    for (const cmd of commands) {
      if (cmd.op === 'destroy') continue;
      const target = filtered.find((v) => v.id === cmd.id);
      if (target) {
        this.executeWebViewCommand(target, cmd);
      }
    }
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
    if (this.managedTarget) {
      if (this.managedHandle > 0) {
        if (this.guestActive) {
          this.attachRenderSurface(true);
        } else if (this.inputAttached || this.runtime?.getGuestSessionTextFocus(this.managedHandle)) {
          this.runtime?.dispatchGuestSessionText(this.managedHandle, 2, '', 0);
        }
        this.ensureRuntime().setGuestSessionVisible(this.managedHandle, this.guestActive);
        this.updateTextFocus();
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

  private incomingWantSeqChanged(): void {
    if (this.launchStarted && this.managedHandle > 0) {
      this.deliverIncomingWant(this.currentWant);
    }
  }

  private targetAppChanged(): void {
    const parameters = this.currentWant?.parameters;
    const nextName = parameters?.appName ? String(parameters.appName) : this.appName;
    const nextBundle = parameters?.bundleId ? String(parameters.bundleId) : this.bundleId;
    if (this.launchStarted && nextBundle === this.bundleId) {
      this.appName = nextName;
      // Explicit CLI diagnostic request; sample this existing guest once.
      if (parameters?.sampleRoot === true && this.managedHandle > 0) {
        hilog.info(0x484d, 'ManagedGuestState', 'guest=%{public}s module=__HM_MODULE_NAME__ state=%{public}s', this.bundleId,
          this.ensureRuntime().getGuestSessionState(this.managedHandle, true));
      }
      this.deliverIncomingWant(this.currentWant);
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
      if (this.currentWant?.parameters?.managedGuest !== false && this.currentWant?.parameters?.privateGuest !== true) {
        const loaded = loadRuntimeSession(cacheLibraryName);
        this.runtime = loaded.runtime;
        this.managedTarget = loaded.descriptor;
      } else {
        this.runtime = loadRuntime(cacheLibraryName);
      }
    }
    return this.runtime;
  }

  aboutToAppear(): void {
    this.loadSplash();
    this.inputPageActive = true;
    this.inputPageGeneration++;
    if (this.currentWant?.parameters?.appName) {
      this.appName = String(this.currentWant.parameters.appName);
    }
    if (this.currentWant?.parameters?.bundleId) {
      this.bundleId = String(this.currentWant.parameters.bundleId);
    }
    hilog.info(0x484d, 'AppRunner', 'Launching %{public}s (%{public}s)', this.appName, this.bundleId);
    // Runtime bring-up must never crash the process: a failed target
    // registration or preload surfaces as status text instead.
    try {
      hilog.info(0x484d, 'AppRunner', 'Vulkan preflight: %{public}s', this.ensureRuntime().vulkanPreflight());
      hilog.info(0x484d, 'AppRunner', 'Metal render probe: %{public}s', this.ensureRuntime().metalRenderProbe());
      // Read the persisted host Settings switch (default ON) so standalone
      // guest processes always respect the user's Liquid Glass setting.
      try {
        let enabled = true;
        try {
          const hostContext = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
          const filesDir = hostContext?.getApplicationContext()?.filesDir;
          if (filesDir) {
            const path = `${filesDir}/harmonios-settings.json`;
            if (fs.accessSync(path)) {
              const parsed = JSON.parse(fs.readTextSync(path)) as Record<string, Object>;
              if (typeof parsed['liquidGlassEnabled'] === 'boolean') {
                enabled = parsed['liquidGlassEnabled'] as boolean;
              }
            }
          }
        } catch (_) {}
        AppStorage.setOrCreate('liquidGlassEnabled', enabled);
        const applied = this.ensureRuntime().setLiquidGlassEnabled(enabled);
        hilog.info(0x484d, 'AppRunner', 'Liquid Glass applied=%{public}s (requested=%{public}s)',
          String(applied), String(enabled));
      } catch (glassError) {
        hilog.error(0x484d, 'AppRunner', 'Liquid Glass apply failed: %{public}s', String(glassError));
      }
    } catch (error) {
      this.rendererStatus = `Runtime unavailable: ${String(error)}`;
      this.launchFailure = this.rendererStatus;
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
          const validFrame = diagnostics.recentFrames?.find((frame) =>
            frame.presented !== false && frame.nonBlackPixels > 0 && frame.nonTransparentPixels > 0 &&
            (frame.source === 'apple-transaction' || frame.source === 'guest-layer-snapshot'));
          if (validFrame) {
            this.frameVisible = true;
            this.stopLaunchTimer();
            if (validFrame.presented && !validFrame.replayed && validFrame.timestampNs) {
              this.benchmark?.mark('first-frame-observed', this.managedHandle, validFrame.timestampNs);
              if (this.benchmark && this.managedHandle > 0) {
                try {
                  const timing = JSON.parse(runtime.getGuestSessionState(this.managedHandle)) as ManagedLaunchTiming;
                  if (timing.dyldEntryNs > 0) {
                    this.benchmark.mark('dyld-entry', this.managedHandle, 0, timing.dyldEntryNs);
                  }
                  if (timing.appEntryNs > 0) {
                    this.benchmark.mark('app-entry', this.managedHandle, 0, timing.appEntryNs);
                  }
                } catch (_) {}
              }
            }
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

  private async runApp(): Promise<void> {
    this.benchmark?.mark('surface-ready');
    this.frameVisible = false;
    this.launchFailure = '';
    this.startLaunchTimer();
    this.rendererStatus = '加载应用配置';
    this.reportGuestStartup('begin', '');
    this.watchFrames();
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const moduleContext = context.createModuleContext('__HM_MODULE_NAME__');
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
      this.appBundleDir = appDirectory;
      if (!fs.accessSync(appDirectory)) {
        fs.mkdirSync(appDirectory, true);
      }
      const bundleMarkerPath = `${appDirectory}/.hm-bundle-marker`;
      let bundleCurrent = false;
      if (fs.accessSync(bundleMarkerPath) && fs.accessSync(`${appDirectory}/${manifest.executable}`)) {
        try {
          const marker = JSON.parse(readTextFile(bundleMarkerPath)) as BundleStagingMarker;
          bundleCurrent = marker.sha256 === manifest.sha256 && marker.count === manifest.bundleFiles.length &&
            manifest.bundleFiles.every((rel) => !rel.split('/').some((p) => p.startsWith('.')) || fs.accessSync(`${appDirectory}/${rel}`));
        } catch (_) {}
      }
      if (!bundleCurrent) {
        hilog.info(0x484d, 'AppRunner', 'Staging %{public}d app bundle files', manifest.bundleFiles.length);
        const totalBundleFiles = manifest.bundleFiles.length;
        for (let bIdx = 0; bIdx < totalBundleFiles; bIdx++) {
          const relative = manifest.bundleFiles[bIdx];
          if (bIdx === 0 || (bIdx + 1) % 32 === 0 || bIdx + 1 === totalBundleFiles) {
            this.rendererStatus = `解压资源 ${bIdx + 1}/${totalBundleFiles}`;
          }
          if (relative.startsWith('/') || relative.split('/').includes('..')) {
            throw new Error('Target bundle manifest contains an invalid path');
          }
          const path = `${appDirectory}/${relative}`;
          const parent = path.substring(0, path.lastIndexOf('/'));
          if (!fs.accessSync(parent)) {
            fs.mkdirSync(parent, true);
          }
          let bytes: Uint8Array;
          const encodedRaw = relative.split('/').map((part) => part.startsWith('.') ? `__hm_dot__${part.substring(1)}` : part).join('/');
          try {
            bytes = await readRawFile(`target/bundle/${encodedRaw}`);
          } catch (rawErr) {
            if (encodedRaw !== relative) {
              try {
                bytes = await readRawFile(`target/bundle/${relative}`);
              } catch (rawErr2) {
                hilog.warn(0x484d, 'AppRunner', 'Skipping stripped dotfile rawfile %{public}s: %{public}s', relative, String(rawErr2));
                continue;
              }
            } else {
              throw rawErr as Error;
            }
          }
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
        writeTextFile(bundleMarkerPath, JSON.stringify({ sha256: manifest.sha256, count: manifest.bundleFiles.length }));
      } else {
        hilog.info(0x484d, 'AppRunner', 'Reusing previously staged app bundle at %{public}s', appDirectory);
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
        hilog.info(0x484d, 'AppRunner', 'Guest memory mode=managed');
        if (!/^[a-zA-Z0-9][a-zA-Z0-9.-]{0,254}$/.test(manifest.bundleId)) {
          throw new Error('Invalid bundle identifier for guest storage');
        }
        const dataRoot = `${context.getApplicationContext().filesDir}/guest-data/${manifest.bundleId}`;
        this.guestDataRoot = dataRoot;
        for (const directory of ['Documents', 'Documents/Inbox', 'Library/Preferences', 'Library/Caches', 'tmp']) {
          const path = `${dataRoot}/${directory}`;
          if (!fs.accessSync(path)) fs.mkdirSync(path, true);
        }
        const preLandscape = await this.preOrientFromInfoPlist(appDirectory);
        this.benchmark?.mark('guest-start-request');
        this.managedHandle = await this.ensureRuntime().startGuestSession(this.managedTarget, `${appDirectory}/${manifest.executable}`, sysrootDirectory, {
          id: this.surfaceId, width: this.surfaceWidth, height: this.surfaceHeight, dataRoot,
          pixelRatio: this.getUIContext().vp2px(1),
          top: preLandscape ? 0 : this.safeTop,
          left: preLandscape ? 0 : this.safeLeft,
          bottom: preLandscape ? 0 : this.safeBottom,
          right: preLandscape ? 0 : this.safeRight,
          visible: this.guestActive, interfaceStyle: this.guestInterfaceStyle
        });
        this.benchmark?.mark('guest-handle-ready', this.managedHandle);
        this.guestInterfaceStyleChanged();
        this.attachRenderSurface(true);
        this.ensureRuntime().setGuestSessionVisible(this.managedHandle, this.guestActive);
        this.crashHandled = false;
        this.managedStateLogTicks = 0;
        hilog.info(0x484d, 'ManagedGuestState', 'guest=%{public}s module=__HM_MODULE_NAME__ state=%{public}s', this.bundleId, this.ensureRuntime().getGuestSessionState(this.managedHandle));
        this.managedStateTimer = setInterval(() => {
          this.pollManagedState();
        }, 400);
        this.textFocusTimer = setInterval(() => { this.updateTextFocus(); }, 200);
        this.webViewTimer = setInterval(() => { this.pollWebViews(); }, 33);
        const launchPollMs = this.bundleId === 'fun.oboard.harmonios.home' ? 100 : 200;
        this.springBoardLaunchTimer = setInterval(() => { this.pollSpringBoardHomeLaunch(); }, launchPollMs);
        this.deliverIncomingWant(this.currentWant);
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
      const reason = err.message || String(e);
      this.launchFailure = reason === 'guest-session-capacity'
        ? '当前宿主已占用两个 iOS 应用会话，请点击下方按钮重启应用。'
        : (reason === 'guest-session-closed'
          ? `${this.appName} 上次运行已异常退出，点击下方按钮重启应用。`
          : reason);
      this.benchmark?.mark('launch-failed');
      this.reportGuestStartup('failed', reason);
      hilog.error(0x484d, 'AppRunner', 'runApp error: %{public}s | name=%{public}s message=%{public}s stack=%{public}s',
        JSON.stringify(e), err?.name ?? 'null', err?.message ?? 'null', String(err?.stack ?? 'null').substring(0, 500));
    }
  }

  private reportGuestStartup(phase: string, reason: string): void {
    hilog.info(0x484d, 'ManagedGuestStartup', 'module=__HM_MODULE_NAME__ event=%{public}s',
      JSON.stringify({ phase, reason, deviceMillis: Date.now() }));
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
      if (this.managedTarget && this.managedHandle === 0) {
        this.surfaceId = surfaceId; this.surfaceWidth = width; this.surfaceHeight = height;
        if (!this.launchStarted) { this.launchStarted = true; this.runApp(); }
        return;
      }
      const result = this.managedHandle > 0 ?
        runtime.attachGuestSessionSurface(this.managedHandle, surfaceId, width, height, this.getUIContext().vp2px(1)) :
        runtime.attachRenderSurface(surfaceId, width, height, this.getUIContext().vp2px(1));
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
      if (!surfaceId || !Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return;
      if (!force && surfaceId === this.glesSurfaceId && width === this.glesSurfaceWidth && height === this.glesSurfaceHeight) return;
      const runtime = this.ensureRuntime();
      if (runtime.attachGuestGlesSurface) {
        const ok = runtime.attachGuestGlesSurface(this.managedHandle, surfaceId, width, height);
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
      if (this.managedHandle > 0) this.ensureRuntime().detachGuestSessionSurface(this.managedHandle);
      else if (!this.managedTarget) this.ensureRuntime().detachRenderSurface();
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
        .onAreaChange((_, area) => {
          hilog.info(0x484d, 'AppRunner', 'Guest surface geometry x=%{public}s y=%{public}s width=%{public}s height=%{public}s safe=%{public}d,%{public}d',
            `${area.position.x}`, `${area.position.y}`, `${area.width}`, `${area.height}`, this.safeTop, this.safeBottom);
        })
        .onTouch((event: TouchEvent) => {
          if (event) {
            const list = (event.changedTouches && event.changedTouches.length > 0) ? event.changedTouches :
              (event.touches && event.touches.length > 0) ? event.touches : [];
            for (let i = 0; i < list.length; i++) {
              const touch = list[i];
              const tType = touch.type !== undefined ? touch.type : event.type;
              const pointerId = touch.id !== undefined ? touch.id : 0;
              if (tType === TouchType.Up) this.benchmark?.mark('touch-up', this.managedHandle);
              const handled = this.managedHandle > 0 ?
                this.ensureRuntime().dispatchGuestSessionTouch(this.managedHandle, tType, touch.x, touch.y, pointerId) :
                this.ensureRuntime().dispatchTouchEvent(tType, touch.x, touch.y, pointerId);
              if (tType === TouchType.Up && handled) {
                this.benchmark?.mark('touch-up-accepted', this.managedHandle);
              }
              if (tType !== TouchType.Move) {
                hilog.info(0x484d, 'AppRunner', 'onTouch: type=%{public}d id=%{public}d x=%{public}s y=%{public}s handled=%{public}d',
                  tType, pointerId, `${touch.x}`, `${touch.y}`, handled ? 1 : 0);
              }
            }
          }
        })
      if (this.glesActive) {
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
      ForEach(this.webViews, (item: HostWebViewOverlay) => {
        HostWebViewItem({
          item: item,
          hostVisible: this.guestActive && this.frameVisible,
          appBundleDir: this.appBundleDir,
          onPostEvent: (type: string, webViewId: number, evalId: number, arg1: string, arg2: string, arg3: string, flags: number) => {
            this.postWebViewEvent(type, webViewId, evalId, arg1, arg2, arg3, flags);
          },
          onExecuteCommand: (target: HostWebViewOverlay, cmd: WebViewCommand) => {
            this.executeWebViewCommand(target, cmd);
          },
          onOpenExternalUrl: (url: string) => {
            this.openExternalOrGuestUrl(url, '');
          }
        })
      }, (item: HostWebViewOverlay) => String(item.id))
      if (this.showCrashScreen) {
        Column({ space: 12 }) {
          Column({ space: 6 }) {
            Text(`${this.appName} 发生异常`)
              .fontSize(20)
              .fontWeight(FontWeight.Bold)
              .fontColor($r('sys.color.ohos_id_color_warning'))
              .width('100%')
            Text(this.crashSummaryText)
              .fontSize(14)
              .fontColor($r('sys.color.ohos_id_color_text_primary'))
              .width('100%')
              .maxLines(4)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
            if (this.crashLogFilePath) {
              Text(`日志文件: ${this.crashLogFilePath}`)
                .fontSize(11)
                .fontColor($r('sys.color.ohos_id_color_text_secondary'))
                .width('100%')
                .maxLines(2)
                .textOverflow({ overflow: TextOverflow.Ellipsis })
            }
          }
          .width('100%')
          .alignItems(HorizontalAlign.Start)

          Scroll() {
            Text(this.crashLogText)
              .fontSize(12)
              .fontFamily('monospace')
              .fontColor($r('sys.color.ohos_id_color_text_primary'))
              .copyOption(CopyOptions.LocalDevice)
              .width('100%')
          }
          .layoutWeight(1)
          .width('100%')
          .padding(12)
          .borderRadius(12)
          .backgroundColor($r('sys.color.ohos_id_color_card_bg'))
          .scrollBar(BarState.Auto)

          Row({ space: 10 }) {
            Button('重启应用')
              .type(ButtonType.Capsule)
              .layoutWeight(1)
              .height(44)
              .onClick(() => this.restartApp())
            Button('复制日志')
              .type(ButtonType.Capsule)
              .layoutWeight(1)
              .height(44)
              .backgroundColor($r('sys.color.ohos_id_color_button_normal'))
              .fontColor($r('sys.color.ohos_id_color_text_primary'))
              .onClick(() => this.copyCrashLog())
            Button('退出')
              .type(ButtonType.Capsule)
              .width(84)
              .height(44)
              .backgroundColor($r('sys.color.ohos_id_color_button_normal'))
              .fontColor($r('sys.color.ohos_id_color_text_primary'))
              .onClick(() => this.exitAfterCrash())
          }
          .width('100%')
        }
        .width('100%')
        .height('100%')
        .padding({
          top: Math.max(this.safeTop, 44) + 12,
          bottom: Math.max(this.safeBottom, 24) + 12,
          left: 16,
          right: 16
        })
        .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
      } else if (!this.frameVisible && !this.launchFailure && this.splashSpec !== null) {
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
            if (!this.launchFailure) {
              LoadingProgress()
                .width(34)
                .height(34)
                .color($r('sys.color.ohos_id_color_emphasize'))
            }
            Text(this.launchFailure ? `无法打开 ${this.appName}` : this.appName)
              .fontSize(20)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('sys.color.ohos_id_color_text_primary'))
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
            Text(this.launchFailure || this.rendererStatus)
              .fontSize(13)
              .fontColor($r('sys.color.ohos_id_color_text_secondary'))
              .textAlign(TextAlign.Center)
              .maxLines(this.launchFailure ? 4 : 1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
            if (this.launchFailure) {
              Row({ space: 12 }) {
                Button('重启应用')
                  .type(ButtonType.Capsule)
                  .width(140)
                  .height(42)
                  .onClick(() => this.restartApp())
                Button('退出应用')
                  .type(ButtonType.Capsule)
                  .width(120)
                  .height(42)
                  .backgroundColor($r('sys.color.ohos_id_color_button_normal'))
                  .fontColor($r('sys.color.ohos_id_color_text_primary'))
                  .onClick(() => this.exitAfterCrash())
              }
              .margin({ top: 10 })
            }
          }
          .width('100%')
          .height('100%')
          .padding({ left: 32, right: 32 })
          .justifyContent(FlexAlign.Center)
          .alignItems(HorizontalAlign.Center)

          if (!this.launchFailure) {
            Text(this.launchElapsedText)
              .fontSize(12)
              .fontFamily('monospace')
              .fontColor($r('sys.color.ohos_id_color_text_tertiary'))
              .margin({ bottom: Math.max(this.safeBottom, 16) + 16 })
          }
        }
        .width('100%')
        .height('100%')
        .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
      }
    }
    .width('100%')
    .height('100%')
    .backgroundColor($r('sys.color.ohos_id_color_sub_background'))
  }
}
