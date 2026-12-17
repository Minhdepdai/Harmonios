import { common } from '@kit.AbilityKit';
import { util } from '@kit.ArkTS';
import { fileIo as fs } from '@kit.CoreFileKit';
import { http } from '@kit.NetworkKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { display } from '@kit.ArkUI';
import { loadRuntime, RuntimeExports } from 'libhm_load_probe.so';
import { cacheLibraryName } from 'ioscache';
import { simulatorHardwareBridge } from '../model/SimulatorHardwareBridge';

const DOMAIN = 0x484d;
const TAG = 'HarmoniosSimulator';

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
}

interface GuestHttpRequestPayload {
  id: number;
  url: string;
  method: string;
  timeoutMs?: number;
  bodyBase64?: string;
  headers?: Array<[string, string]>;
}

interface SimulatorHwRuntimeExports extends RuntimeExports {
  setIosSimulatorMicPermission?: (granted: boolean) => boolean;
  setIosSimulatorBluetoothState?: (cbState: number, poweredOn: boolean) => boolean;
  getIosSimulatorBrightness?: () => SimulatorBrightnessPayload;
}

interface SimulatorStatusPayload {
  running?: boolean;
  booting?: boolean;
  unpackingRoot?: boolean;
  unpackBytesDone?: number;
  unpackBytesTotal?: number;
  unpackEntries?: number;
  presentedFrames?: number;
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

  @State firstFramePresented: boolean = false;
  @State bootPhaseText: string = '正在加载 iOS 27 系统内核…';
  @State bootDetailText: string = '';
  @State bootErrorText: string = '';
  @State elapsedText: string = '0 ms';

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
  private httpPollTimer: number = -1;
  private readonly base64Helper: util.Base64Helper = new util.Base64Helper();
  private simulatorStarted: boolean = false;
  private iosRootDir: string = '';

  private readonly xController: SimulatorXComponentController =
    new SimulatorXComponentController((sid: string, rect: SurfaceRect) => {
      this.handleSurfaceChanged(sid, rect);
    });

  aboutToAppear(): void {
    this.bootStartedMs = Date.now();
    this.readHostDisplayMetrics();
    this.startBootStatusPoller();
  }

  aboutToDisappear(): void {
    this.stopBootStatusPoller();
    this.stopHardwareSyncPoller();
    this.stopHttpBridgePoller();
    simulatorHardwareBridge.stopBluetoothObserver();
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
      this.runtime.attachRenderSurface(
        this.surfaceId,
        this.surfaceWidthPx,
        this.surfaceHeightPx,
        this.pixelRatio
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

  private ensureSimulatorBooted(): void {
    if (!this.runtime) {
      try {
        this.runtime = loadRuntime(cacheLibraryName);
      } catch (err) {
        this.bootErrorText = `加载运行时失败：${String(err)}`;
        hilog.error(DOMAIN, TAG, '%{public}s', this.bootErrorText);
        return;
      }
    }

    if (this.surfaceId.length > 0) {
      const attachRes = this.runtime.attachRenderSurface(
        this.surfaceId,
        this.surfaceWidthPx,
        this.surfaceHeightPx,
        this.pixelRatio
      );
      hilog.info(DOMAIN, TAG, 'Attached simulator XComponent surface=%{public}s %{public}dx%{public}d ok=%{public}s',
        this.surfaceId, this.surfaceWidthPx, this.surfaceHeightPx, String(attachRes.success));
    }

    if (this.simulatorStarted) {
      return;
    }

    const startFn = this.runtime.startIosSimulator;
    if (!startFn) {
      this.bootErrorText = '当前 hmruntime 未导出 startIosSimulator 接口';
      return;
    }

    const ctx = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
    const filesDir = ctx?.getApplicationContext()?.filesDir ?? '/data/storage/el2/base/files';
    const iosRoot = this.resolveIosRootDir(filesDir);
    this.iosRootDir = iosRoot;
    try {
      this.runtime.startIosAppBridgeServer?.(iosRoot, `${filesDir}/guest-icons`);
    } catch (_) {}
    const res = startFn(
      iosRoot,
      filesDir,
      this.surfaceWidthPx,
      this.surfaceHeightPx,
      this.displayPpi,
      120
    );
    if (!res.success) {
      this.bootErrorText = this.describeBootError(res.error, iosRoot);
      hilog.error(DOMAIN, TAG, 'startIosSimulator failed: %{public}s', res.error);
      return;
    }
    this.simulatorStarted = true;
    this.bootErrorText = '';
    this.initHardwareBridges(ctx);
  }

  private initHardwareBridges(ctx: common.UIAbilityContext | undefined): void {
    this.startHardwareSyncPoller();
    this.startHttpBridgePoller();
    if (!ctx) {
      return;
    }
    simulatorHardwareBridge.requestHardwarePermissions(ctx).then((state) => {
      this.syncHostHardwareState(state.microphoneGranted, state.bluetoothCbState, state.bluetoothPoweredOn);
      simulatorHardwareBridge.startBluetoothObserver((cbState: number, poweredOn: boolean) => {
        this.syncHostHardwareState(state.microphoneGranted, cbState, poweredOn);
      });
    }).catch(() => {});
  }

  private syncHostHardwareState(micGranted: boolean, btCbState: number, btPoweredOn: boolean): void {
    const rt = this.runtime as SimulatorHwRuntimeExports | undefined;
    if (!rt) {
      return;
    }
    try {
      rt.setIosSimulatorMicPermission?.(micGranted);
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

  private startHttpBridgePoller(): void {
    if (this.httpPollTimer !== -1) {
      return;
    }
    this.httpPollTimer = setInterval(() => {
      const rt = this.runtime;
      if (!rt || !rt.pollGuestSessionHttpRequests || !rt.postGuestSessionHttpResponse) {
        return;
      }
      let raw = '';
      try {
        raw = rt.pollGuestSessionHttpRequests(0);
      } catch (_) {
        return;
      }
      if (!raw || raw.length < 2) {
        return;
      }
      let reqs: GuestHttpRequestPayload[] = [];
      try {
        reqs = JSON.parse(raw) as GuestHttpRequestPayload[];
      } catch (_) {
        return;
      }
      for (const req of reqs) {
        this.executeGuestHttpRequest(req);
      }
    }, 50);
  }

  private stopHttpBridgePoller(): void {
    if (this.httpPollTimer !== -1) {
      clearInterval(this.httpPollTimer);
      this.httpPollTimer = -1;
    }
  }

  private executeGuestHttpRequest(req: GuestHttpRequestPayload): void {
    const rt = this.runtime;
    if (!rt || !rt.postGuestSessionHttpResponse) {
      return;
    }
    const client = http.createHttp();
    const headerObj: Record<string, string> = {};
    if (req.headers) {
      for (const pair of req.headers) {
        if (pair && pair.length >= 2 && pair[0]) {
          headerObj[pair[0]] = pair[1];
        }
      }
    }
    const methodUpper = (req.method || 'GET').toUpperCase();
    let method: http.RequestMethod = http.RequestMethod.GET;
    if (methodUpper === 'POST') {
      method = http.RequestMethod.POST;
    } else if (methodUpper === 'PUT') {
      method = http.RequestMethod.PUT;
    } else if (methodUpper === 'DELETE') {
      method = http.RequestMethod.DELETE;
    } else if (methodUpper === 'HEAD') {
      method = http.RequestMethod.HEAD;
    } else if (methodUpper === 'OPTIONS') {
      method = http.RequestMethod.OPTIONS;
    }
    const timeoutMs = req.timeoutMs && req.timeoutMs > 0 ? req.timeoutMs : 30000;
    const opts: http.HttpRequestOptions = {
      method,
      header: headerObj,
      expectDataType: http.HttpDataType.ARRAY_BUFFER,
      connectTimeout: timeoutMs,
      readTimeout: timeoutMs,
    };
    if (req.bodyBase64 && req.bodyBase64.length > 0) {
      try {
        const bytes = this.base64Helper.decodeSync(req.bodyBase64);
        opts.extraData = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
      } catch (_) {}
    }
    client.request(req.url, opts).then((resp: http.HttpResponse) => {
      let bodyBuf = new ArrayBuffer(0);
      if (resp.result instanceof ArrayBuffer) {
        bodyBuf = resp.result;
      } else if (typeof resp.result === 'string') {
        const encoder = new util.TextEncoder();
        const encoded = encoder.encodeInto(resp.result);
        bodyBuf = encoded.buffer.slice(encoded.byteOffset, encoded.byteOffset + encoded.byteLength);
      }
      let headersJson = '{}';
      try {
        if (resp.header) {
          headersJson = JSON.stringify(resp.header);
        }
      } catch (_) {}
      try {
        rt.postGuestSessionHttpResponse?.(0, req.id, resp.responseCode, headersJson, bodyBuf, 0, '');
      } catch (_) {}
      client.destroy();
    }).catch((err: Object) => {
      const msg = String(err);
      try {
        rt.postGuestSessionHttpResponse?.(0, req.id, 0, '{}', new ArrayBuffer(0), -1009, msg);
      } catch (_) {}
      client.destroy();
    });
  }

  private describeBootError(code: string, iosRoot: string): string {
    if (code.indexOf('simulator-ios-root-not-found') >= 0 ||
        code.indexOf('missing-ios-system-targets-manifest') >= 0) {
      return `尚未准备完整 iOS 模拟器系统根目录（${iosRoot}）。请先在安装器或命令行完成 iOS 27 系统镜像准备。`;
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
          this.surfaceWidthPx,
          this.surfaceHeightPx,
          this.pixelRatio
        );
      }
    }
  }

  private startBootStatusPoller(): void {
    if (this.statusTimer !== -1) {
      return;
    }
    this.statusTimer = setInterval(() => {
      if (this.firstFramePresented) {
        this.stopBootStatusPoller();
        return;
      }
      const elapsed = Date.now() - this.bootStartedMs;
      this.elapsedText = elapsed < 1000 ? `${elapsed} ms` : `${(elapsed / 1000).toFixed(2)} s`;

      const statusFn = this.runtime?.getIosSimulatorStatus;
      if (!statusFn) {
        return;
      }
      try {
        const snap = JSON.parse(statusFn()) as SimulatorStatusPayload;
        if ((snap.presentedFrames ?? 0) > 0) {
          this.firstFramePresented = true;
          this.stopBootStatusPoller();
          return;
        }
        if (snap.bootError && snap.bootError.length > 0) {
          this.bootErrorText = this.describeBootError(snap.bootError, this.iosRootDir);
          return;
        }
        if (snap.unpackingRoot) {
          const total = snap.unpackBytesTotal ?? 0;
          const done = snap.unpackBytesDone ?? 0;
          const pct = total > 0 ? Math.min(100, Math.round((done * 100) / total)) : 0;
          this.bootPhaseText = `正在首次部署 iOS 27 系统根目录（${pct}%）…`;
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
          if (p.executable.indexOf('SpringBoard') >= 0) hasSpringBoard = true;
        }
        if (hasSpringBoard) {
          this.bootPhaseText = '正在启动 Apple SpringBoard 桌面…';
        } else if (hasBackboard) {
          this.bootPhaseText = '正在初始化 backboardd 与 CARenderServer…';
        } else if (hasLaunchd) {
          this.bootPhaseText = 'launchd 正在拉起 iOS 系统守护进程…';
        }
        this.bootDetailText = `活跃虚拟进程 ${snap.liveProcessCount ?? 0} · 已拉起 ${snap.totalSpawns ?? 0}`;
      } catch (_) {}
    }, 100);
  }

  private stopBootStatusPoller(): void {
    if (this.statusTimer !== -1) {
      clearInterval(this.statusTimer);
      this.statusTimer = -1;
    }
  }

  build() {
    Stack({ alignContent: Alignment.Center }) {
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
        .expandSafeArea([SafeAreaType.SYSTEM, SafeAreaType.CUTOUT],
          [SafeAreaEdge.TOP, SafeAreaEdge.BOTTOM, SafeAreaEdge.START, SafeAreaEdge.END])

      if (!this.firstFramePresented) {
        Column({ space: 14 }) {
          if (this.bootErrorText.length === 0) {
            LoadingProgress()
              .width(40)
              .height(40)
              .color('#FFFFFF')
            Text('iOS 27')
              .fontSize(22)
              .fontWeight(FontWeight.Medium)
              .fontColor('#FFFFFF')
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
            Text('iOS 27 模拟器')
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
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#000000')
    .expandSafeArea([SafeAreaType.SYSTEM, SafeAreaType.CUTOUT],
      [SafeAreaEdge.TOP, SafeAreaEdge.BOTTOM, SafeAreaEdge.START, SafeAreaEdge.END])
  }
}
