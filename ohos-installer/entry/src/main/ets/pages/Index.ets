import { bundleManager, common, Want } from '@kit.AbilityKit';
import { fileIo as fs, fileUri, picker } from '@kit.CoreFileKit';
import { BusinessError, pasteboard } from '@kit.BasicServicesKit';
import { productViewManager } from '@kit.AppGalleryKit';
import { systemShare } from '@kit.ShareKit';
import { uniformTypeDescriptor as utd } from '@kit.ArkData';
import { curves, SymbolGlyphModifier, window } from '@kit.ArkUI';
import { webview } from '@kit.ArkWeb';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { CheckItemRow, SectionHeader } from '../components/CommonRows';
import { FeatheredHeaderBackdrop } from '../components/FeatheredHeaderBackdrop';
import {
  cancelHuaweiSign,
  cancelJob,
  closeRootfsBrowser,
  connectHdc,
  ensureTemplatesExtracted,
  exportRecentLogs,
  formatBytes,
  getSnapshot,
  getSnapshotRaw,
  importSileoDeb,
  initEngine,
  InstalledGuestItem,
  InstallerSnapshot,
  launchApp,
  listRootfsDirs,
  parseSnapshot,
  RECOMMENDED_IPSW_FILENAME,
  RECOMMENDED_IPSW_TITLE,
  RECOMMENDED_IPSW_URL,
  RootfsTreeEntry,
  setSileoEnabled,
  setTweaksEnabled,
  startFactoryReset,
  startHuaweiSign,
  startImportIpsw,
  startInstallIpa,
  startUpdateComponent,
  startUpdateRuntime,
  uninstallApp,
  UpdateComponentKind
} from '../model/InstallerBridge';

const DOMAIN = 0x484d;
const AUTHOR_GITHUB_HANDLE = '@oboard';
const AUTHOR_GITHUB_URL = 'https://github.com/oboard';

type QueueItemStatus = 'pending' | 'copying' | 'installing' | 'done' | 'failed';

interface QueuedInstallItem {
  id: number;
  name: string;
  sourceUri: string;
  localPath: string;
  status: QueueItemStatus;
  error: string;
}

type RootfsCheckState = 'checked' | 'partial' | 'unchecked';

interface RootfsVisibleNode {
  path: string;
  name: string;
  depth: number;
  hasChildren: boolean;
  expanded: boolean;
  loading: boolean;
  checkState: RootfsCheckState;
  hint: string;
}

@Entry
@Component
struct Index {
  @StorageLink('safeTop') safeTop: number = 0;
  @StorageLink('safeBottom') safeBottom: number = 0;
  @StorageLink('incomingPkgSeq') @Watch('onIncomingPkgChanged') incomingPkgSeq: number = 0;

  // Dual-mode navigation:
  // - Setup wizard (when not yet ready): setupStep 0 = 连接, 1 = 签名, 2 = 环境
  // - Daily console (when environment ready): activeTab 0 = 应用, 1 = 环境, 2 = 设置
  @State setupStep: number = 0;
  @State activeTab: number = 0;
  @State snapshot?: InstallerSnapshot = undefined;
  @State hdcAddrInput: string = '127.0.0.1:';
  @State connecting: boolean = false;
  @State authSheetVisible: boolean = false;
  @State authUrl: string = '';
  @State taskSheetVisible: boolean = false;
  @State taskDockDismissed: boolean = false;
  @State showSystemApps: boolean = false;
  @State appSearchQuery: string = '';
  @State installerVersionName: string = '1.0.0';
  @State installerVersionCode: number = 0;
  @State installQueue: QueuedInstallItem[] = [];
  @State userApps: InstalledGuestItem[] = [];
  @State systemApps: InstalledGuestItem[] = [];
  @State shortcutBusyId: string = '';
  @State jobCancelling: boolean = false;
  @State exportingLogs: boolean = false;
  @State rootfsTreeSheetVisible: boolean = false;
  @State rootfsTreeLoading: boolean = false;
  @State rootfsTreeError: string = '';
  @State rootfsTreeIpswName: string = '';
  @State rootfsTreeNodes: RootfsVisibleNode[] = [];
  @State rootfsSelectedPaths: string[] = [];

  private wasJobRunning: boolean = false;
  private rootfsTreeIpswFdPath: string = '';
  private rootfsChildrenCache: Map<string, RootfsTreeEntry[]> = new Map<string, RootfsTreeEntry[]>();
  private rootfsExpandedSet: Set<string> = new Set<string>();
  private rootfsLoadingSet: Set<string> = new Set<string>();

  private pollTimer: number = -1;
  private pollInFlight: boolean = false;
  private pageVisible: boolean = true;
  private lastSnapshotRaw: string = '';
  private webController: webview.WebviewController = new webview.WebviewController();
  private activeIpswFile?: fs.File = undefined;
  private engineReady: boolean = false;
  private filesDir: string = '';
  private handledIncomingSeq: number = 0;
  private nextQueueId: number = 0;
  private activeQueueItemId: number = 0;
  private activeQueueJobSubmitted: boolean = false;
  private queueAdvancing: boolean = false;
  private keepScreenOnActive: boolean = false;
  private lastPageHideAtMs: number = 0;
  private resumeVerifyInFlight: boolean = false;

  private syncKeepScreenOn(shouldKeepOn: boolean): void {
    if (this.keepScreenOnActive === shouldKeepOn) {
      return;
    }
    this.keepScreenOnActive = shouldKeepOn;
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      if (!context) {
        return;
      }
      window.getLastWindow(context).then((win: window.Window) => {
        win.setWindowKeepScreenOn(shouldKeepOn).catch(() => {});
      }).catch(() => {});
    } catch (_) {}
  }

  aboutToAppear(): void {
    this.pageVisible = true;
    this.bootstrap();
  }

  onPageShow(): void {
    this.pageVisible = true;
    if (this.engineReady) {
      this.refreshSnapshotNow();
      const hiddenMs = this.lastPageHideAtMs > 0 ? Date.now() - this.lastPageHideAtMs : 0;
      if (hiddenMs >= 1500) {
        this.verifyConnectionOnResume();
      }
    }
  }

  onPageHide(): void {
    this.pageVisible = false;
    this.lastPageHideAtMs = Date.now();
    this.stopPolling();
  }

  aboutToDisappear(): void {
    this.pageVisible = false;
    this.stopPolling();
    this.syncKeepScreenOn(false);
    closeRootfsBrowser();
    this.closeActiveIpswFd();
  }

  onBackPress(): boolean {
    if (this.taskSheetVisible) {
      this.taskSheetVisible = false;
      return true;
    }
    if (this.isCriticalJobLocked()) {
      this.showToast('正在安装运行环境，请先取消后再离开');
      return true;
    }
    return false;
  }

  private isFirmwareJobKind(kind: string): boolean {
    return kind === 'ipsw-env'
      || kind === 'update-ioscache'
      || kind === 'update-iossystm'
      || kind === 'update-sysapps'
      || kind === 'update-fonts'
      || kind === 'update-rootfs'
      || kind === 'update-runtime'
      || kind === 'update-app';
  }

  private isCriticalJobLocked(): boolean {
    return this.snapshot !== undefined
      && this.snapshot.job.running
      && this.isFirmwareJobKind(this.snapshot.job.kind);
  }

  private isConnected(): boolean {
    return this.snapshot?.device.connected ?? false;
  }

  private isEnvironmentReady(snap: InstallerSnapshot): boolean {
    return snap.device.connected
      && snap.signingReady
      && snap.device.hasLauncher
      && snap.device.hasRuntime
      && snap.device.hasIoscache
      && (snap.device.hasIossystm ?? false)
      && snap.ioscacheSoReady;
  }

  private isDailyMode(): boolean {
    return this.snapshot !== undefined && this.isEnvironmentReady(this.snapshot);
  }

  private recommendedSetupStep(snap: InstallerSnapshot): number {
    if (!snap.device.connected) {
      return 0;
    }
    if (!snap.signingReady) {
      return 1;
    }
    return 2;
  }

  private tryNavigateSetupStep(target: number): void {
    if (this.isCriticalJobLocked()) {
      return;
    }
    if (target <= 0) {
      this.setupStep = 0;
      return;
    }
    const snap = this.snapshot;
    if (!snap || !snap.device.connected) {
      this.setupStep = 0;
      this.showToast('请先连接无线调试');
      return;
    }
    if (target >= 2 && !snap.signingReady) {
      this.setupStep = 1;
      this.showToast('请先完成签名配置');
      return;
    }
    this.setupStep = target;
  }

  private closeActiveIpswFd(): void {
    if (this.activeIpswFile) {
      try {
        fs.closeSync(this.activeIpswFile);
      } catch (_) {}
      this.activeIpswFile = undefined;
    }
  }

  private async verifyConnectionOnResume(): Promise<void> {
    if (this.resumeVerifyInFlight || this.connecting || !this.engineReady) {
      return;
    }
    const snap = this.snapshot;
    if (!snap || snap.job.running || this.hasActiveInstallQueue()) {
      return;
    }
    const addr = snap.device.addr.trim();
    if (!addr) {
      return;
    }
    this.resumeVerifyInFlight = true;
    try {
      await connectHdc(addr);
      const updated = await this.refreshSnapshotNow();
      if (updated && !this.isEnvironmentReady(updated)) {
        this.setupStep = this.recommendedSetupStep(updated);
      }
    } catch (_) {
      await this.refreshSnapshotNow();
      if (!this.isConnected()) {
        this.setupStep = 0;
      }
    } finally {
      this.resumeVerifyInFlight = false;
    }
  }

  private async bootstrap(): Promise<void> {
    try {
      try {
        const selfInfo = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
        if (selfInfo.versionName) {
          this.installerVersionName = selfInfo.versionName;
        }
        this.installerVersionCode = selfInfo.versionCode;
      } catch (_) {}
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const baseFilesDir = context.getApplicationContext().filesDir;
      this.filesDir = baseFilesDir;
      const templatesDir = await ensureTemplatesExtracted(context);
      const snap = await initEngine(baseFilesDir, templatesDir);
      this.engineReady = true;
      this.snapshot = snap;
      this.syncAppLists(snap);
      if (snap.device.addr && snap.device.addr.length > 0) {
        this.hdcAddrInput = snap.device.addr;
      }
      this.setupStep = snap.device.connected ? this.recommendedSetupStep(snap) : 0;
      this.scheduleNextPoll();

      if (snap.device.addr && snap.device.addr.length > 0 && !snap.device.connected) {
        this.connecting = true;
        try {
          await connectHdc(snap.device.addr);
          const updated = await this.refreshSnapshotNow();
          if (updated) {
            this.setupStep = this.recommendedSetupStep(updated);
          }
        } catch (_) {
          await this.refreshSnapshotNow();
          this.setupStep = 0;
        } finally {
          this.connecting = false;
        }
      }

      await this.consumePendingIncomingPackage();
    } catch (err) {
      hilog.error(DOMAIN, 'HmInstaller', 'Bootstrap error: %{public}s', String(err));
    }
  }

  private onIncomingPkgChanged(): void {
    if (this.engineReady) {
      this.consumePendingIncomingPackage();
    }
  }

  private stageCliJobId(jobId: string): void {
    if (!this.filesDir || jobId.length === 0) {
      return;
    }
    try {
      const f = fs.openSync(`${this.filesDir}/cli_job_id.txt`, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(f.fd, jobId);
      } finally {
        fs.closeSync(f);
      }
    } catch (_) {}
  }

  private writeCliPreconditionError(jobId: string, kind: string, msg: string): void {
    if (!this.filesDir || jobId.length === 0) {
      return;
    }
    try {
      const payload = JSON.stringify({
        jobId,
        kind,
        running: false,
        done: true,
        ok: false,
        progress: 0,
        stage: msg,
        error: msg,
        updatedAt: Math.floor(Date.now() / 1000)
      });
      const tmp = `${this.filesDir}/cli_status.json.tmp`;
      const dst = `${this.filesDir}/cli_status.json`;
      const f = fs.openSync(tmp, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(f.fd, payload);
      } finally {
        fs.closeSync(f);
      }
      fs.renameSync(tmp, dst);
    } catch (_) {}
  }

  private async consumePendingIncomingPackage(): Promise<void> {
    const seq = AppStorage.get<number>('incomingPkgSeq') ?? 0;
    const pkgPath = AppStorage.get<string>('incomingPkgPath') ?? '';
    const cliJobId = AppStorage.get<string>('incomingCliJobId') ?? '';
    const cliAction = AppStorage.get<string>('incomingCliAction') ?? 'install';
    const autoLaunch = AppStorage.get<boolean>('incomingPkgLaunch') ?? false;
    const uninstallAppName = AppStorage.get<string>('incomingUninstallAppName') ?? '';
    const uninstallBundleId = AppStorage.get<string>('incomingUninstallBundleId') ?? '';
    const uninstallContainerUuid = AppStorage.get<string>('incomingUninstallContainerUuid') ?? '';
    const hasUninstallTarget = cliAction === 'uninstall' &&
      (pkgPath.length > 0 || uninstallBundleId.length > 0 || uninstallContainerUuid.length > 0);
    const isNoPkgCliAction = cliAction === 'updateRuntime'
      || cliAction === 'updateRuntimeOnly'
      || cliAction === 'updateApp'
      || cliAction === 'factoryReset';
    if (seq === 0 || seq === this.handledIncomingSeq ||
        (pkgPath.length === 0 && !isNoPkgCliAction && !hasUninstallTarget)) {
      return;
    }
    this.handledIncomingSeq = seq;
    AppStorage.setOrCreate('incomingPkgPath', '');
    AppStorage.setOrCreate('incomingCliJobId', '');
    AppStorage.setOrCreate('incomingCliAction', '');
    AppStorage.setOrCreate('incomingPkgLaunch', false);
    AppStorage.setOrCreate('incomingUninstallAppName', '');
    AppStorage.setOrCreate('incomingUninstallBundleId', '');
    AppStorage.setOrCreate('incomingUninstallContainerUuid', '');

    let snap = await this.refreshSnapshotNow() ?? await getSnapshot();
    if (!snap.device.connected && snap.device.addr && snap.device.addr.length > 0 && !this.connecting) {
      this.connecting = true;
      try {
        await connectHdc(snap.device.addr);
        snap = await this.refreshSnapshotNow() ?? snap;
      } catch (_) {
      } finally {
        this.connecting = false;
      }
    }

    if (!snap.device.connected) {
      this.setupStep = 0;
      const msg = '已收到任务，请先连接本机无线调试';
      this.writeCliPreconditionError(cliJobId, cliAction, msg);
      this.showToast(msg);
      return;
    }
    if (cliAction === 'uninstall') {
      this.activeTab = 0;
      const label = uninstallAppName.length > 0
        ? uninstallAppName
        : (uninstallBundleId.length > 0 ? uninstallBundleId : pkgPath);
      try {
        await uninstallApp(pkgPath, uninstallBundleId, uninstallContainerUuid);
        await this.refreshSnapshotNow();
        this.showToast(`已卸载 ${label}`);
      } catch (err) {
        const msg = `卸载失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'uninstall', msg);
        this.showToast(msg);
      }
      return;
    }
    if (cliAction === 'factoryReset') {
      this.activeTab = 2;
      if (snap.job.running) {
        const msg = '当前有任务正在执行，请稍后再试';
        this.writeCliPreconditionError(cliJobId, 'factory-reset', msg);
        this.showToast(msg);
        return;
      }
      try {
        this.stageCliJobId(cliJobId);
        startFactoryReset();
        await this.refreshSnapshotNow();
        this.showToast('正在恢复出厂设置...');
      } catch (err) {
        const msg = `恢复出厂设置失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'factory-reset', msg);
        this.showToast(msg);
      }
      return;
    }
    if (!snap.signingReady) {
      this.setupStep = 1;
      const msg = '已收到任务，请先登录华为开发者账号';
      this.writeCliPreconditionError(cliJobId, cliAction, msg);
      this.showToast(msg);
      return;
    }
    if (snap.job.running) {
      const msg = '当前有任务正在执行，请稍后再试';
      this.writeCliPreconditionError(cliJobId, cliAction, msg);
      this.showToast(msg);
      return;
    }

    if (cliAction === 'updateRuntime') {
      this.activeTab = 1;
      try {
        this.stageCliJobId(cliJobId);
        startUpdateRuntime();
        await this.refreshSnapshotNow();
        this.showToast('正在更新果易通与运行环境...');
      } catch (err) {
        const msg = `更新运行环境失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'update-runtime', msg);
        this.showToast(msg);
      }
      return;
    }

    if (cliAction === 'updateApp' || cliAction === 'updateRuntimeOnly' ||
        cliAction === 'updateIoscache' || cliAction === 'updateIossystm' ||
        cliAction === 'updateSysapps' || cliAction === 'updateFonts' ||
        cliAction === 'updateRootfs') {
      const compMap: Record<string, UpdateComponentKind> = {
        'updateApp': 'app',
        'updateRuntimeOnly': 'runtime',
        'updateIoscache': 'ioscache',
        'updateIossystm': 'iossystm',
        'updateSysapps': 'sysapps',
        'updateFonts': 'fonts',
        'updateRootfs': 'rootfs'
      };
      const comp: UpdateComponentKind = compMap[cliAction];
      this.activeTab = 1;
      this.setupStep = 2;
      try {
        this.stageCliJobId(cliJobId);
        startUpdateComponent(comp, pkgPath);
        await this.refreshSnapshotNow();
        this.showToast(`正在单独更新 ${comp}...`);
      } catch (err) {
        const msg = `更新 ${comp} 失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, `update-${comp}`, msg);
        this.showToast(msg);
      }
      return;
    }

    if (cliAction === 'importIpsw') {
      this.setupStep = 2;
      this.activeTab = 1;
      try {
        this.stageCliJobId(cliJobId);
        startImportIpsw(pkgPath);
        await this.refreshSnapshotNow();
        this.showToast('正在一次性构建并安装运行环境、模拟器与全部系统应用...');
      } catch (err) {
        const msg = `导入 IPSW 失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'ipsw-env', msg);
        this.showToast(msg);
      }
      return;
    }

    if (!snap.ioscacheSoReady) {
      this.setupStep = 2;
      const msg = '已收到安装包，请先导入 iOS 固件安装完整运行环境';
      this.writeCliPreconditionError(cliJobId, 'install-ipa', msg);
      this.showToast(msg);
      return;
    }

    this.activeTab = 0;
    try {
      this.stageCliJobId(cliJobId);
      startInstallIpa(pkgPath, autoLaunch);
      await this.refreshSnapshotNow();
      this.showToast('已收到安装包，正在安装...');
    } catch (err) {
      const msg = `安装失败: ${String(err)}`;
      this.writeCliPreconditionError(cliJobId, 'install-ipa', msg);
      this.showToast(msg);
    }
  }

  private stopPolling(): void {
    if (this.pollTimer >= 0) {
      clearTimeout(this.pollTimer);
      this.pollTimer = -1;
    }
  }

  private pollIntervalMs(): number {
    const active = this.connecting
      || this.authSheetVisible
      || this.hasActiveInstallQueue()
      || (this.snapshot?.job.running ?? false)
      || ((this.snapshot?.pendingAuthUrl.length ?? 0) > 0);
    return active ? 350 : 1500;
  }

  private applySnapshotRaw(raw: string): InstallerSnapshot | undefined {
    if (raw === this.lastSnapshotRaw && this.snapshot !== undefined) {
      return this.snapshot;
    }
    const snap = parseSnapshot(raw);
    this.lastSnapshotRaw = raw;
    this.snapshot = snap;
    this.syncAppLists(snap);
    this.syncKeepScreenOn(snap.job.running || this.hasActiveInstallQueue());

    if (snap.pendingAuthUrl && snap.pendingAuthUrl.length > 0 && snap.pendingAuthUrl !== this.authUrl) {
      this.authUrl = snap.pendingAuthUrl;
      this.authSheetVisible = true;
    } else if (!snap.pendingAuthUrl && this.authSheetVisible) {
      this.authSheetVisible = false;
      this.authUrl = '';
    }

    if (snap.job.running) {
      this.wasJobRunning = true;
      this.taskDockDismissed = false;
    } else if (this.wasJobRunning && !snap.job.running) {
      this.wasJobRunning = false;
      this.jobCancelling = false;
      if (snap.job.done && snap.job.ok) {
        if (snap.job.kind !== 'install-ipa' || !this.hasActiveInstallQueue()) {
          this.showToast(snap.job.stage || '任务已完成');
        }
      } else if (snap.job.done && snap.job.cancelled) {
        this.showToast('已取消当前任务');
      }
    }

    if (!snap.job.running && !this.connecting && !this.isEnvironmentReady(snap)) {
      const rec = this.recommendedSetupStep(snap);
      if (!snap.device.connected) {
        this.setupStep = 0;
      } else if (this.setupStep < rec && rec === 2 && snap.signingReady) {
        this.setupStep = 2;
      }
    }

    if (!snap.job.running && this.activeIpswFile) {
      this.closeActiveIpswFd();
    }

    if (this.activeQueueItemId > 0 && this.activeQueueJobSubmitted &&
        snap.job.kind === 'install-ipa' && !snap.job.running && snap.job.done) {
      this.onActiveQueueItemFinished(snap.job.ok, snap.job.error);
    } else if (this.activeQueueItemId === 0 && !this.queueAdvancing &&
        !snap.job.running && this.hasPendingInstallQueue()) {
      setTimeout(() => {
        this.advanceInstallQueue();
      }, 0);
    }
    return snap;
  }

  private scheduleNextPoll(): void {
    this.stopPolling();
    if (!this.pageVisible || !this.engineReady) {
      return;
    }
    this.pollTimer = setTimeout(() => {
      this.pollTimer = -1;
      this.pollOnce();
    }, this.pollIntervalMs());
  }

  private async pollOnce(): Promise<void> {
    if (this.pollInFlight || !this.engineReady) {
      return;
    }
    this.pollInFlight = true;
    try {
      const raw = await getSnapshotRaw();
      this.applySnapshotRaw(raw);
    } catch (_) {
    } finally {
      this.pollInFlight = false;
      if (this.pageVisible && this.engineReady) {
        this.scheduleNextPoll();
      }
    }
  }

  private async refreshSnapshotNow(): Promise<InstallerSnapshot | undefined> {
    if (!this.engineReady) {
      return undefined;
    }
    this.stopPolling();
    try {
      const raw = await getSnapshotRaw();
      return this.applySnapshotRaw(raw);
    } catch (_) {
      return this.snapshot;
    } finally {
      if (this.pageVisible && this.engineReady) {
        this.scheduleNextPoll();
      }
    }
  }

  private showToast(msg: string): void {
    try {
      this.getUIContext().getPromptAction().showToast({ message: msg, duration: 2500 });
    } catch (_) {}
  }

  private async onConnectHdc(): Promise<void> {
    if (this.connecting) {
      return;
    }
    const addr = this.hdcAddrInput.trim();
    if (!addr || addr.endsWith(':')) {
      this.showToast('请输入完整的无线调试 IP:端口（如 127.0.0.1:37269）');
      return;
    }
    try {
      this.getUIContext().getFocusController().clearFocus();
    } catch (_) {}
    this.connecting = true;
    try {
      const dev = await connectHdc(addr);
      if (dev.addr && dev.addr.length > 0) {
        this.hdcAddrInput = dev.addr;
      }
      const updated = await this.refreshSnapshotNow();
      this.showToast(`连接成功: ${dev.model}`);
      if (updated && !this.isEnvironmentReady(updated)) {
        this.setupStep = this.recommendedSetupStep(updated);
      }
    } catch (err) {
      this.showToast(String(err));
    } finally {
      this.connecting = false;
    }
  }

  private async onStartHuaweiSign(): Promise<void> {
    try {
      startHuaweiSign();
      await this.refreshSnapshotNow();
    } catch (err) {
      this.showToast(String(err));
    }
  }

  private onCopyIpswUrl(): void {
    try {
      const data = pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, RECOMMENDED_IPSW_URL);
      pasteboard.getSystemPasteboard().setDataSync(data);
      this.showToast('已复制 iOS 27 IPSW 下载链接');
    } catch (err) {
      this.showToast(`复制失败: ${String(err)}`);
    }
  }

  private onOpenUrl(url: string): void {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const want: Want = {
        action: 'ohos.want.action.viewData',
        entities: ['entity.system.browsable'],
        uri: url
      };
      context.startAbility(want).catch((err: Error) => {
        this.showToast(`无法打开浏览器: ${err.message}`);
      });
    } catch (err) {
      this.showToast(`无法打开浏览器: ${String(err)}`);
    }
  }

  private onOpenIpswDownload(): void {
    this.onOpenUrl(RECOMMENDED_IPSW_URL);
  }

  private async onPickAndImportIpsw(): Promise<void> {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.fileSuffixFilters = ['iOS Firmware|.ipsw'];
      options.maxSelectNumber = 1;
      const uris = await new picker.DocumentViewPicker(context).select(options);
      if (uris.length === 0) {
        return;
      }
      this.closeActiveIpswFd();
      const opened = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      this.activeIpswFile = opened;
      const fdPath = `/proc/self/fd/${opened.fd}`;
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      startImportIpsw(fdPath);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`导入 IPSW 失败: ${String(err)}`);
    }
  }

  private async onCancelCurrentJob(): Promise<void> {
    if (this.jobCancelling || !this.snapshot?.job.running) {
      return;
    }
    this.jobCancelling = true;
    try {
      cancelJob();
      await this.refreshSnapshotNow();
    } catch (err) {
      this.jobCancelling = false;
      this.showToast(`取消失败: ${String(err)}`);
    }
  }

  private async onUpdateRuntime(): Promise<void> {
    try {
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      startUpdateRuntime();
      await this.refreshSnapshotNow();
    } catch (err) {
      this.showToast(String(err));
    }
  }

  private async onUpdateSingleComponent(comp: UpdateComponentKind): Promise<void> {
    if (!this.snapshot || !this.snapshot.device.connected || !this.snapshot.signingReady || this.snapshot.job.running) {
      return;
    }
    try {
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      startUpdateComponent(comp, '');
      await this.refreshSnapshotNow();
    } catch (err) {
      this.showToast(`更新失败: ${String(err)}`);
    }
  }

  private async onPickIpswAndUpdateComponent(comp: UpdateComponentKind): Promise<void> {
    if (!this.snapshot || !this.snapshot.device.connected || !this.snapshot.signingReady || this.snapshot.job.running) {
      return;
    }
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.fileSuffixFilters = ['iOS Firmware|.ipsw'];
      options.maxSelectNumber = 1;
      const uris = await new picker.DocumentViewPicker(context).select(options);
      if (uris.length === 0) {
        return;
      }
      this.closeActiveIpswFd();
      const opened = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      this.activeIpswFile = opened;
      const fdPath = `/proc/self/fd/${opened.fd}`;
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      startUpdateComponent(comp, fdPath);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`更新 ${comp} 失败: ${String(err)}`);
    }
  }

  private rootfsDirHint(path: string): string {
    switch (path) {
      case 'Applications': return '系统应用';
      case 'System': return 'iOS 核心系统目录';
      case 'System/Library': return '系统库与资源';
      case 'System/Library/Fonts': return '系统字体';
      case 'System/Library/CoreServices': return '核心服务与 SpringBoard';
      case 'System/Library/Frameworks': return '系统框架';
      case 'System/Library/PrivateFrameworks': return '私有框架';
      case 'System/Library/ExtensionKit': return '动态壁纸与系统扩展';
      case 'System/Library/PreferenceBundles': return '系统设置面板';
      case 'System/Library/Audio': return '系统音频资源';
      case 'System/Library/TextInput': return '输入法与词典';
      case 'usr': return '系统工具与动态库';
      case 'usr/lib': return '系统动态库';
      case 'usr/libexec': return '后台守护进程';
      case 'usr/share': return '时区与共享数据';
      case 'private': return '系统配置与可变数据';
      case 'private/etc': return '系统配置文件';
      case 'private/var': return '运行时数据目录';
      case 'Library': return '扩展资源目录';
      case 'bin':
      case 'sbin': return '基础系统命令';
      default: return '';
    }
  }

  private isPathCoveredBySelected(target: string, selected: string[]): boolean {
    for (let i = 0; i < selected.length; i++) {
      const s = selected[i];
      if (target === s || target.startsWith(`${s}/`)) {
        return true;
      }
    }
    return false;
  }

  private getRootfsNodeCheckState(path: string): RootfsCheckState {
    if (this.isPathCoveredBySelected(path, this.rootfsSelectedPaths)) {
      return 'checked';
    }
    const prefix = `${path}/`;
    for (let i = 0; i < this.rootfsSelectedPaths.length; i++) {
      if (this.rootfsSelectedPaths[i].startsWith(prefix)) {
        return 'partial';
      }
    }
    return 'unchecked';
  }

  private isAllTopLevelRootfsSelected(): boolean {
    const roots = this.rootfsChildrenCache.get('');
    if (!roots || roots.length === 0) {
      return false;
    }
    for (let i = 0; i < roots.length; i++) {
      if (!this.isPathCoveredBySelected(roots[i].path, this.rootfsSelectedPaths)) {
        return false;
      }
    }
    return true;
  }

  private rebuildRootfsVisibleNodes(): void {
    const out: RootfsVisibleNode[] = [];
    const appendLevel = (parentPath: string, depth: number): void => {
      const list = this.rootfsChildrenCache.get(parentPath);
      if (!list) {
        return;
      }
      for (let i = 0; i < list.length; i++) {
        const item = list[i];
        const expanded = this.rootfsExpandedSet.has(item.path);
        const loading = this.rootfsLoadingSet.has(item.path);
        out.push({
          path: item.path,
          name: item.name,
          depth,
          hasChildren: item.hasChildren,
          expanded,
          loading,
          checkState: this.getRootfsNodeCheckState(item.path),
          hint: this.rootfsDirHint(item.path)
        });
        if (expanded && !loading) {
          appendLevel(item.path, depth + 1);
        }
      }
    };
    appendLevel('', 0);
    this.rootfsTreeNodes = out;
  }

  private toggleRootfsNodeSelection(path: string): void {
    const state = this.getRootfsNodeCheckState(path);
    if (state !== 'checked') {
      const prefix = `${path}/`;
      const next: string[] = [];
      for (let i = 0; i < this.rootfsSelectedPaths.length; i++) {
        const s = this.rootfsSelectedPaths[i];
        if (s !== path && !s.startsWith(prefix)) {
          next.push(s);
        }
      }
      next.push(path);
      next.sort();
      this.rootfsSelectedPaths = next;
      this.rebuildRootfsVisibleNodes();
      return;
    }

    if (this.rootfsSelectedPaths.includes(path)) {
      this.rootfsSelectedPaths = this.rootfsSelectedPaths.filter((s: string) => s !== path);
      this.rebuildRootfsVisibleNodes();
      return;
    }

    let ancestor = '';
    for (let i = 0; i < this.rootfsSelectedPaths.length; i++) {
      const s = this.rootfsSelectedPaths[i];
      if (path.startsWith(`${s}/`)) {
        ancestor = s;
        break;
      }
    }
    if (!ancestor) {
      return;
    }

    const next: string[] = this.rootfsSelectedPaths.filter((s: string) => s !== ancestor);
    const ancParts = ancestor.split('/');
    const targetParts = path.split('/');
    let cur = ancestor;
    for (let idx = ancParts.length; idx < targetParts.length; idx++) {
      const nextStep = `${cur}/${targetParts[idx]}`;
      const children = this.rootfsChildrenCache.get(cur) ?? [];
      for (let j = 0; j < children.length; j++) {
        if (children[j].path !== nextStep) {
          next.push(children[j].path);
        }
      }
      cur = nextStep;
    }
    next.sort();
    this.rootfsSelectedPaths = next;
    this.rebuildRootfsVisibleNodes();
  }

  private async onToggleExpandRootfsNode(node: RootfsVisibleNode): Promise<void> {
    if (!node.hasChildren || this.rootfsLoadingSet.has(node.path)) {
      return;
    }
    if (this.rootfsExpandedSet.has(node.path)) {
      this.rootfsExpandedSet.delete(node.path);
      this.rebuildRootfsVisibleNodes();
      return;
    }
    this.rootfsExpandedSet.add(node.path);
    if (this.rootfsChildrenCache.has(node.path)) {
      this.rebuildRootfsVisibleNodes();
      return;
    }
    this.rootfsLoadingSet.add(node.path);
    this.rebuildRootfsVisibleNodes();
    try {
      const entries = await listRootfsDirs(this.rootfsTreeIpswFdPath, node.path);
      this.rootfsChildrenCache.set(node.path, entries);
    } catch (err) {
      this.rootfsExpandedSet.delete(node.path);
      this.showToast(`读取目录失败: ${String(err)}`);
    } finally {
      this.rootfsLoadingSet.delete(node.path);
      this.rebuildRootfsVisibleNodes();
    }
  }

  private onSelectAllRootfsTopLevel(): void {
    const roots = this.rootfsChildrenCache.get('') ?? [];
    this.rootfsSelectedPaths = roots.map((e: RootfsTreeEntry) => e.path);
    this.rebuildRootfsVisibleNodes();
  }

  private onClearRootfsSelection(): void {
    this.rootfsSelectedPaths = [];
    this.rebuildRootfsVisibleNodes();
  }

  private onDismissRootfsTreePicker(releaseIpswFd: boolean): void {
    this.rootfsTreeSheetVisible = false;
    this.rootfsTreeLoading = false;
    this.rootfsTreeError = '';
    this.rootfsTreeNodes = [];
    this.rootfsSelectedPaths = [];
    this.rootfsChildrenCache.clear();
    this.rootfsExpandedSet.clear();
    this.rootfsLoadingSet.clear();
    closeRootfsBrowser();
    if (releaseIpswFd) {
      this.rootfsTreeIpswFdPath = '';
      this.closeActiveIpswFd();
    }
  }

  private async onOpenRootfsTreePicker(): Promise<void> {
    if (!this.snapshot || !this.snapshot.device.connected || !this.snapshot.signingReady || this.snapshot.job.running) {
      return;
    }
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.fileSuffixFilters = ['iOS Firmware|.ipsw'];
      options.maxSelectNumber = 1;
      const uris = await new picker.DocumentViewPicker(context).select(options);
      if (uris.length === 0) {
        return;
      }
      closeRootfsBrowser();
      this.closeActiveIpswFd();
      const opened = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      this.activeIpswFile = opened;
      const fdPath = `/proc/self/fd/${opened.fd}`;
      this.rootfsTreeIpswFdPath = fdPath;
      this.rootfsTreeIpswName = this.extractDisplayName(uris[0]);
      this.rootfsChildrenCache.clear();
      this.rootfsExpandedSet.clear();
      this.rootfsLoadingSet.clear();
      this.rootfsTreeNodes = [];
      this.rootfsSelectedPaths = [];
      this.rootfsTreeError = '';
      this.rootfsTreeLoading = true;
      this.rootfsTreeSheetVisible = true;

      const entries = await listRootfsDirs(fdPath, '');
      this.rootfsChildrenCache.set('', entries);
      this.rebuildRootfsVisibleNodes();
      this.rootfsTreeLoading = false;
    } catch (err) {
      this.rootfsTreeLoading = false;
      this.rootfsTreeError = `读取 IPSW 目录树失败: ${String(err)}`;
    }
  }

  private async onConfirmRootfsTreeRebuild(): Promise<void> {
    if (this.rootfsSelectedPaths.length === 0 || !this.rootfsTreeIpswFdPath) {
      this.showToast('请至少选择一个目录');
      return;
    }
    const fdPath = this.rootfsTreeIpswFdPath;
    const isFull = this.isAllTopLevelRootfsSelected();
    const pathsToRun: string[] = isFull ? [] : this.rootfsSelectedPaths.slice();
    this.onDismissRootfsTreePicker(false);
    try {
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      startUpdateComponent('rootfs', fdPath, pathsToRun);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`重建 RootFS 失败: ${String(err)}`);
    }
  }

  private onConfirmFactoryReset(): void {
    if (!this.snapshot || !this.snapshot.device.connected) {
      this.showToast('请先连接无线调试');
      return;
    }
    if (this.snapshot.job.running) {
      this.showToast('当前有任务正在执行，请稍后再试');
      return;
    }
    this.getUIContext().showAlertDialog({
      title: '恢复出厂设置',
      message: '将清空 iOS 用户数据、已安装的用户应用、系统偏好与缓存（保留已导入的系统固件与共享缓存）。下次打开果易通时将重新初始化 iOS 环境，确定继续吗？',
      autoCancel: true,
      alignment: DialogAlignment.Center,
      primaryButton: {
        value: '取消',
        action: () => {}
      },
      secondaryButton: {
        value: '恢复出厂设置',
        fontColor: $r('app.color.status_danger'),
        action: () => {
          this.onFactoryReset();
        }
      }
    });
  }

  private async onFactoryReset(): Promise<void> {
    try {
      this.taskDockDismissed = false;
      startFactoryReset();
      await this.refreshSnapshotNow();
      this.showToast('正在恢复出厂设置...');
    } catch (err) {
      this.showToast(`恢复出厂设置失败: ${String(err)}`);
    }
  }

  private onRequestSileoToggle(wantOn: boolean): void {
    const jb = this.snapshot?.jailbreak;
    const currentOn = jb?.sileoEnabled ?? false;
    if (wantOn === currentOn) {
      return;
    }
    if (!this.snapshot || !this.snapshot.device.connected) {
      this.showToast('请先连接无线调试');
      return;
    }
    if (this.snapshot.job.running) {
      this.showToast('当前有任务正在执行，请稍后再试');
      return;
    }
    if (!wantOn) {
      this.applySileoEnabled(false);
      return;
    }
    const alreadyThere = (jb?.bootstrapInstalled ?? false) || (jb?.downloadsReady ?? false);
    const msg = alreadyThere
      ? '将重新启用已存在的 /var/jb Rootless 越狱环境并同步 LaunchDaemons（不会恢复此前已删除的软件包）。插件注入默认保持关闭，需单独开启。'
      : '仅用于学习与研究。Sileo 与 Procursus Rootless 引导不包含在安装器内：开启后将从各自上游项目（apt.procurs.us 与 github.com/Sileo）下载约 23 MB 压缩包，经 SHA-256 校验后部署到 /var/jb，并编译签名 Sileo.app。\n\n仅安装可信软件源的包。关闭此开关时已安装的包与图标会保留在 /var/jb。';
    this.getUIContext().showAlertDialog({
      title: '启用 Sileo 与 Rootless 引导？',
      message: msg,
      autoCancel: true,
      alignment: DialogAlignment.Center,
      primaryButton: {
        value: '取消',
        action: () => {}
      },
      secondaryButton: {
        value: '启用',
        fontColor: $r('sys.color.ohos_id_color_emphasize'),
        action: () => {
          this.applySileoEnabled(true);
        }
      }
    });
  }

  private async applySileoEnabled(enabled: boolean): Promise<void> {
    try {
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      setSileoEnabled(enabled);
      await this.refreshSnapshotNow();
      this.showToast(enabled ? '正在配置 Sileo 与 Rootless 引导...' : '正在停用 Sileo 越狱环境...');
    } catch (err) {
      this.showToast(`操作失败: ${String(err)}`);
    }
  }

  private onRequestTweaksToggle(wantOn: boolean): void {
    const jb = this.snapshot?.jailbreak;
    const currentOn = jb?.tweaksEnabled ?? false;
    if (wantOn === currentOn) {
      return;
    }
    if (!this.snapshot || !this.snapshot.device.connected) {
      this.showToast('请先连接无线调试');
      return;
    }
    if (this.snapshot.job.running) {
      this.showToast('当前有任务正在执行，请稍后再试');
      return;
    }
    if (!wantOn) {
      this.applyTweaksEnabled(false);
      return;
    }
    this.getUIContext().showAlertDialog({
      title: '开启 Tweak 插件注入？',
      message: '默认关闭。开启后将在下次启动果易通时生效，并扫描 /var/jb/usr/lib/TweakInject 下的插件过滤规则写入受管名单。\n\n插件运行在 SpringBoard 及系统应用进程内，不兼容的插件可能导致崩溃或无法进入桌面。如遇异常，请回到此处关闭开关并重启果易通，再在 Sileo 中卸载问题插件。',
      autoCancel: true,
      alignment: DialogAlignment.Center,
      primaryButton: {
        value: '取消',
        action: () => {}
      },
      secondaryButton: {
        value: '开启',
        fontColor: $r('app.color.status_warning'),
        action: () => {
          this.applyTweaksEnabled(true);
        }
      }
    });
  }

  private async applyTweaksEnabled(enabled: boolean): Promise<void> {
    try {
      this.taskDockDismissed = false;
      setTweaksEnabled(enabled);
      await this.refreshSnapshotNow();
      this.showToast(enabled ? '正在开启 Tweak 插件注入...' : '正在关闭 Tweak 插件注入...');
    } catch (err) {
      this.showToast(`操作失败: ${String(err)}`);
    }
  }

  private async onPickLocalSileoDeb(): Promise<void> {
    if (!this.snapshot || this.snapshot.job.running) {
      return;
    }
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.fileSuffixFilters = ['Sileo 安装包|.deb'];
      options.maxSelectNumber = 1;
      const uris = await new picker.DocumentViewPicker(context).select(options);
      if (uris.length === 0) {
        return;
      }
      const workDir = `${context.getApplicationContext().filesDir}/work`;
      if (!fs.accessSync(workDir)) {
        fs.mkdirSync(workDir, true);
      }
      const localDeb = `${workDir}/sileo_picked_${Date.now()}.deb`;
      const src = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      try {
        await fs.copyFile(src.fd, localDeb);
      } finally {
        fs.closeSync(src);
      }
      this.jobCancelling = false;
      this.taskDockDismissed = false;
      importSileoDeb(localDeb);
      await this.refreshSnapshotNow();
      this.showToast('正在导入本地 Sileo.deb...');
    } catch (err) {
      this.showToast(`选择 Sileo.deb 失败: ${String(err)}`);
    }
  }

  private findSileoApp(): InstalledGuestItem | undefined {
    return this.userApps.find((a: InstalledGuestItem) => a.bundleId === 'org.coolstar.SileoStore');
  }

  private hasActiveInstallQueue(): boolean {
    return this.installQueue.some((item: QueuedInstallItem) =>
      item.status === 'pending' || item.status === 'copying' || item.status === 'installing');
  }

  private hasPendingInstallQueue(): boolean {
    return this.installQueue.some((item: QueuedInstallItem) => item.status === 'pending');
  }

  private isNonIpaJobRunning(): boolean {
    return this.snapshot !== undefined && this.snapshot.job.running && this.snapshot.job.kind !== 'install-ipa';
  }

  private extractDisplayName(uri: string): string {
    const slash = uri.lastIndexOf('/');
    const rawName = slash >= 0 ? uri.substring(slash + 1) : uri;
    try {
      return decodeURIComponent(rawName);
    } catch (_) {
      return rawName;
    }
  }

  private updateQueueItem(
    id: number,
    status: QueueItemStatus,
    error: string = '',
    localPath?: string
  ): void {
    this.installQueue = this.installQueue.map((item: QueuedInstallItem): QueuedInstallItem => {
      if (item.id !== id) {
        return item;
      }
      return {
        id: item.id,
        name: item.name,
        sourceUri: item.sourceUri,
        localPath: localPath !== undefined ? localPath : item.localPath,
        status,
        error
      };
    });
  }

  private cleanupLocalPkg(path: string): void {
    if (!path || path.length === 0) {
      return;
    }
    try {
      if (fs.accessSync(path)) {
        if (fs.statSync(path).isDirectory()) {
          fs.rmdirSync(path);
        } else {
          fs.unlinkSync(path);
        }
      }
    } catch (_) {}
  }

  private onActiveQueueItemFinished(ok: boolean, error: string): void {
    const finishedId = this.activeQueueItemId;
    const finishedItem = this.installQueue.find((item: QueuedInstallItem) => item.id === finishedId);
    this.activeQueueItemId = 0;
    this.activeQueueJobSubmitted = false;
    if (finishedItem) {
      this.cleanupLocalPkg(finishedItem.localPath);
      this.updateQueueItem(finishedId, ok ? 'done' : 'failed', ok ? '' : (error || '安装失败'), '');
    }
    setTimeout(() => {
      this.advanceInstallQueue();
    }, 0);
  }

  private onRemoveQueuedItem(id: number): void {
    this.installQueue = this.installQueue.filter((item: QueuedInstallItem) =>
      !(item.id === id && item.status === 'pending'));
  }

  private onClearInstallQueue(): void {
    if (this.hasActiveInstallQueue()) {
      this.installQueue = this.installQueue.filter((item: QueuedInstallItem) => item.status !== 'pending');
    } else {
      this.installQueue = [];
    }
  }

  private async advanceInstallQueue(): Promise<void> {
    if (this.queueAdvancing || this.activeQueueItemId > 0) {
      return;
    }
    if (this.snapshot?.job.running) {
      return;
    }
    const nextItem = this.installQueue.find((item: QueuedInstallItem) => item.status === 'pending');
    if (!nextItem) {
      if (this.installQueue.length > 1) {
        const doneCount = this.installQueue.filter((item: QueuedInstallItem) => item.status === 'done').length;
        const failCount = this.installQueue.filter((item: QueuedInstallItem) => item.status === 'failed').length;
        if (failCount === 0) {
          this.showToast(`排队安装完成：成功 ${doneCount} 个`);
        } else {
          this.showToast(`排队安装完成：成功 ${doneCount} 个，失败 ${failCount} 个`);
        }
      }
      return;
    }

    this.queueAdvancing = true;
    this.activeQueueItemId = nextItem.id;
    let localPkg = '';
    try {
      this.updateQueueItem(nextItem.id, 'copying');
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const workDir = `${context.getApplicationContext().filesDir}/work`;
      if (!fs.accessSync(workDir)) {
        fs.mkdirSync(workDir, true);
      }
      const lowerUri = decodeURIComponent(nextItem.sourceUri).toLowerCase();
      let ext = '.ipa';
      if (lowerUri.endsWith('.deb')) {
        ext = '.deb';
      } else if (lowerUri.endsWith('.tipa')) {
        ext = '.tipa';
      } else if (lowerUri.endsWith('.app')) {
        ext = '.app';
      }
      localPkg = `${workDir}/queue_${nextItem.id}${ext}`;
      const src = fs.openSync(nextItem.sourceUri, fs.OpenMode.READ_ONLY);
      try {
        await fs.copyFile(src.fd, localPkg);
      } finally {
        fs.closeSync(src);
      }
      this.updateQueueItem(nextItem.id, 'installing', '', localPkg);
      this.taskDockDismissed = false;
      startInstallIpa(localPkg, false);
      this.activeQueueJobSubmitted = true;
      this.queueAdvancing = false;
      await this.refreshSnapshotNow();
    } catch (err) {
      this.cleanupLocalPkg(localPkg);
      this.activeQueueItemId = 0;
      this.activeQueueJobSubmitted = false;
      this.queueAdvancing = false;
      this.updateQueueItem(nextItem.id, 'failed', String(err), '');
      setTimeout(() => {
        this.advanceInstallQueue();
      }, 0);
    }
  }

  private async onPickAndInstallIpa(): Promise<void> {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.fileSuffixFilters = ['iOS 安装包|.ipa,.tipa,.app,.deb'];
      options.maxSelectNumber = 50;
      const uris = await new picker.DocumentViewPicker(context).select(options);
      if (uris.length === 0) {
        return;
      }
      const baseQueue: QueuedInstallItem[] = this.hasActiveInstallQueue() ? this.installQueue.slice() : [];
      for (const uri of uris) {
        this.nextQueueId += 1;
        baseQueue.push({
          id: this.nextQueueId,
          name: this.extractDisplayName(uri),
          sourceUri: uri,
          localPath: '',
          status: 'pending',
          error: ''
        });
      }
      this.installQueue = baseQueue;
      this.taskDockDismissed = false;
      if (uris.length > 1) {
        this.showToast(`已添加 ${uris.length} 个安装包到队列`);
      } else if (this.activeQueueItemId > 0 || this.snapshot?.job.running) {
        this.showToast('已加入安装队列');
      }
      await this.advanceInstallQueue();
    } catch (err) {
      this.showToast(`选择安装包失败: ${String(err)}`);
    }
  }

  private async onLaunchGuest(app: InstalledGuestItem): Promise<void> {
    try {
      await launchApp(app.moduleName, app.abilityName, app.bundleId);
    } catch (err) {
      this.showToast(`启动失败: ${String(err)}`);
    }
  }

  private onConfirmUninstallGuest(app: InstalledGuestItem): void {
    if (!this.isAppRemovable(app)) {
      this.showToast('系统应用不可卸载');
      return;
    }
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
        fontColor: $r('app.color.status_danger'),
        action: () => {
          this.performUninstallGuest(app);
        }
      }
    });
  }

  private async performUninstallGuest(app: InstalledGuestItem): Promise<void> {
    try {
      await uninstallApp(app.moduleName, app.bundleId, app.containerUuid ?? '');
      await this.refreshSnapshotNow();
      this.showToast(`已卸载 ${app.name}`);
    } catch (err) {
      this.showToast(`卸载失败: ${String(err)}`);
    }
  }

  private async onOpenHarmonios(): Promise<void> {
    try {
      await launchApp('harmonios', 'HarmoniosAbility');
    } catch (err) {
      this.showToast(`启动果易通失败: ${String(err)}`);
    }
  }

  private shortcutIdFor(app: InstalledGuestItem): string {
    const key = app.bundleId || app.moduleName;
    let hash = 2166136261;
    for (let i = 0; i < key.length; ++i) {
      hash = Math.imul(hash ^ key.charCodeAt(i), 16777619);
    }
    return `guest_${(hash >>> 0).toString(16)}`;
  }

  private async resolveShortcutIcon(app: InstalledGuestItem, context: common.UIAbilityContext): Promise<string> {
    const directory = `${context.filesDir}/shortcut-icons`;
    const fallbackPath = `${directory}/default.png`;
    try {
      if (app.iconPath && app.iconPath.length > 0) {
        const lowerPath = app.iconPath.toLowerCase();
        const supported = lowerPath.endsWith('.png') || lowerPath.endsWith('.webp');
        if (supported && fs.accessSync(app.iconPath) && fs.statSync(app.iconPath).size <= 100 * 1024) {
          return app.iconPath;
        }
      }
      if (!fs.accessSync(directory)) {
        fs.mkdirSync(directory, true);
      }
      if (!fs.accessSync(fallbackPath)) {
        const bytes = await context.resourceManager.getMediaContent($r('app.media.startIcon').id);
        const file = fs.openSync(fallbackPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
        try {
          fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
        } finally {
          fs.closeSync(file);
        }
      }
    } catch (_) {}
    return fallbackPath;
  }

  private shortcutErrorMessage(appName: string, code: number): string {
    if (code === 1006620003) {
      return `「${appName}」已在主屏幕上`;
    }
    if (code === 1006620004) {
      return '主屏幕快捷方式数量已达上限';
    }
    if (code === 1006620007) {
      return '已取消添加到主屏幕';
    }
    return `无法添加「${appName}」到主屏幕 (${code})`;
  }

  private appKey(app: InstalledGuestItem): string {
    return `${app.category ?? 'user'}:${app.bundleId || app.moduleName}:${app.containerUuid ?? ''}`;
  }

  private async addAppToHomeScreen(app: InstalledGuestItem): Promise<void> {
    if (this.shortcutBusyId.length > 0) {
      return;
    }
    this.shortcutBusyId = this.appKey(app);
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const iconPath = await this.resolveShortcutIcon(app, context);
      const shortcutId = this.shortcutIdFor(app);
      const targetBundle = this.snapshot?.targetBundle || 'fun.oboard.harmonios';
      const launchModule = app.moduleName.length > 0 ? app.moduleName : 'harmonios';
      const launchAbility = app.abilityName.length > 0 ? app.abilityName : 'HarmoniosAbility';
      const directWant: Want = {
        bundleName: targetBundle,
        moduleName: launchModule,
        abilityName: launchAbility,
        parameters: {
          'bundleId': app.bundleId,
          'targetBundleId': app.bundleId,
          'appName': app.name
        }
      };
      const trampolineWant: Want = {
        bundleName: context.abilityInfo.bundleName,
        moduleName: 'entry',
        abilityName: 'InstallerAbility',
        parameters: {
          'shortcutLaunch': true,
          'targetBundle': targetBundle,
          'launchModule': launchModule,
          'launchAbility': launchAbility,
          'bundleId': app.bundleId,
          'appName': app.name
        }
      };

      let tid: string = '';
      let lastCode: number = -1;
      try {
        const directRes = await productViewManager.checkPinShortcutPermitted(
          context, shortcutId, directWant, app.name, iconPath, '');
        lastCode = directRes.code;
        if (directRes.code === 0 && directRes.tid) {
          tid = directRes.tid;
        }
      } catch (directErr) {
        const derr = directErr as BusinessError;
        lastCode = derr.code || -1;
      }

      if (!tid && lastCode !== 1006620003 && lastCode !== 1006620004 && lastCode !== 1006620007) {
        const fallbackRes = await productViewManager.checkPinShortcutPermitted(
          context, shortcutId, trampolineWant, app.name, iconPath, '');
        lastCode = fallbackRes.code;
        if (fallbackRes.code === 0 && fallbackRes.tid) {
          tid = fallbackRes.tid;
        }
      }

      if (!tid) {
        this.showToast(this.shortcutErrorMessage(app.name, lastCode));
        return;
      }

      await productViewManager.requestNewPinShortcut(context, tid);
      this.showToast(`已将「${app.name}」添加到主屏幕`);
    } catch (error) {
      const err = error as BusinessError;
      const code = err.code || -1;
      this.showToast(this.shortcutErrorMessage(app.name, code));
    } finally {
      this.shortcutBusyId = '';
    }
  }

  private async onExportAndShareLogs(): Promise<void> {
    if (this.exportingLogs) {
      return;
    }
    this.exportingLogs = true;
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext | undefined;
      if (!context) {
        this.showToast('无法获取应用上下文');
        return;
      }
      const outDir = `${context.cacheDir}/exported-logs`;
      const snapDev = this.snapshot?.device;
      if (snapDev && !snapDev.connected && snapDev.addr && snapDev.addr.length > 0 && !this.connecting) {
        this.showToast('无线调试未连接，正在尝试自动重连...');
        this.connecting = true;
        try {
          await connectHdc(snapDev.addr);
          await this.refreshSnapshotNow();
        } catch (_) {
        } finally {
          this.connecting = false;
        }
      }
      this.showToast('正在采集最近日志...');
      const info = await exportRecentLogs(outDir);
      if (!info.hdcConnected) {
        await this.refreshSnapshotNow();
        this.showToast('无线调试未连接，已导出本地日志；获取完整崩溃日志请先重连无线调试');
      }

      const logUtd = utd.getUniformDataTypeByFilenameExtension('.log', utd.UniformDataType.PLAIN_TEXT)
        || utd.UniformDataType.PLAIN_TEXT;
      const uri = fileUri.getUriFromPath(info.path);
      const desc = info.hdcConnected
        ? `果易通诊断日志（${info.lineCount} 行 · ${formatBytes(info.sizeBytes)}）`
        : `安装器本地日志（未连无线调试 · ${info.lineCount} 行 · ${formatBytes(info.sizeBytes)}）`;

      try {
        const shareData = new systemShare.SharedData({
          utd: logUtd,
          uri: uri,
          title: info.fileName,
          description: desc,
          label: 'FILE'
        });
        const controller = new systemShare.ShareController(shareData);
        await controller.show(context, {
          selectionMode: systemShare.SelectionMode.SINGLE,
          previewMode: systemShare.SharePreviewMode.DETAIL
        });
      } catch (_) {
        const savePicker = new picker.DocumentViewPicker(context);
        const saveOpts = new picker.DocumentSaveOptions();
        saveOpts.newFileNames = [info.fileName];
        const savedUris = await savePicker.save(saveOpts);
        if (savedUris && savedUris.length > 0) {
          const srcFile = fs.openSync(info.path, fs.OpenMode.READ_ONLY);
          const dstFile = fs.openSync(savedUris[0], fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            const st = fs.statSync(srcFile.fd);
            const buf = new ArrayBuffer(st.size);
            fs.readSync(srcFile.fd, buf);
            fs.writeSync(dstFile.fd, buf);
          } finally {
            fs.closeSync(srcFile);
            fs.closeSync(dstFile);
          }
          this.showToast(`日志已保存：${info.fileName}`);
        }
      }
    } catch (err) {
      const msg = (err as Error)?.message || String(err);
      this.showToast(`导出日志失败: ${msg}`);
    } finally {
      this.exportingLogs = false;
    }
  }

  private isSystemApp(app: InstalledGuestItem): boolean {
    if (app.category === 'system') {
      return true;
    }
    if (app.category === 'user') {
      return false;
    }
    const bid = (app.bundleId || '').toLowerCase();
    return bid.startsWith('com.apple.') || bid === 'fun.oboard.harmonios.home';
  }

  private isAppRemovable(app: InstalledGuestItem): boolean {
    if (app.removable !== undefined) {
      return app.removable;
    }
    return !this.isSystemApp(app);
  }

  private syncAppLists(snap: InstallerSnapshot): void {
    const users: InstalledGuestItem[] = [];
    const sys: InstalledGuestItem[] = [];
    for (const app of snap.device.installedApps) {
      if (this.isSystemApp(app)) {
        sys.push(app);
      } else {
        users.push(app);
      }
    }
    users.sort((a: InstalledGuestItem, b: InstalledGuestItem) => a.name.localeCompare(b.name));
    sys.sort((a: InstalledGuestItem, b: InstalledGuestItem) => a.name.localeCompare(b.name));
    this.userApps = users;
    this.systemApps = sys;
  }

  private filteredApps(list: InstalledGuestItem[]): InstalledGuestItem[] {
    const q = this.appSearchQuery.trim().toLowerCase();
    if (q.length === 0) {
      return list;
    }
    return list.filter((a: InstalledGuestItem) =>
      a.name.toLowerCase().includes(q) || a.bundleId.toLowerCase().includes(q));
  }

  private appInitial(name: string): string {
    const trimmed = (name || '').trim();
    return trimmed.length > 0 ? trimmed.substring(0, 1).toUpperCase() : '?';
  }

  private queueStatusLabel(item: QueuedInstallItem): string {
    if (item.status === 'copying') return '正在读取安装包...';
    if (item.status === 'installing') return '正在转换并安装...';
    if (item.status === 'done') return '已完成';
    if (item.status === 'failed') return item.error.length > 0 ? `失败：${item.error}` : '安装失败';
    return '排队等待中';
  }

  private queueDoneCount(): number {
    return this.installQueue.filter((item: QueuedInstallItem) =>
      item.status === 'done' || item.status === 'failed').length;
  }

  private currentJobTitle(): string {
    if (!this.snapshot) {
      return '正在处理';
    }
    const job = this.snapshot.job;
    if (this.jobCancelling) {
      return '正在取消';
    }
    if (!job.running) {
      if (job.cancelled) return '已取消';
      return job.ok ? '已完成' : '执行失败';
    }
    switch (job.kind) {
      case 'huawei-sign': return '正在配置华为签名';
      case 'ipsw-env': return '正在安装完整运行环境';
      case 'update-app': return '正在更新果易通';
      case 'update-runtime': return '正在更新运行库';
      case 'update-ioscache': return '正在重建共享缓存';
      case 'update-iossystm': return '正在重建系统守护';
      case 'update-sysapps': return '正在重建系统软件';
      case 'update-fonts': return '正在重建字体资源';
      case 'update-rootfs': return '正在重建系统镜像';
      case 'install-ipa': return '正在安装应用';
      case 'jailbreak-sileo': return '正在配置 Sileo 越狱环境';
      case 'jailbreak-tweaks': return '正在同步 Tweak 插件名单';
      case 'factory-reset': return '正在恢复出厂设置';
      default: return '正在处理';
    }
  }

  private shouldShowTaskDock(): boolean {
    if (this.hasActiveInstallQueue()) {
      return true;
    }
    if (!this.snapshot) {
      return false;
    }
    const job = this.snapshot.job;
    if (job.running) {
      return true;
    }
    if (job.done && !job.ok && !job.cancelled && !this.taskDockDismissed) {
      return true;
    }
    return false;
  }

  // =========================================================================
  // Shared Builders & Sheets
  // =========================================================================

  @Builder
  private appActionMenu(app: InstalledGuestItem) {
    Menu() {
      MenuItem({
        symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.play_circle'))
          .fontSize(18)
          .fontColor([$r('app.color.text_primary')]),
        content: '打开'
      })
        .onClick(() => this.onLaunchGuest(app))

      MenuItem({
        symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.house'))
          .fontSize(18)
          .fontColor([$r('app.color.text_primary')]),
        content: '添加到主屏幕'
      })
        .enabled(this.shortcutBusyId.length === 0)
        .onClick(() => this.addAppToHomeScreen(app))

      if (this.isAppRemovable(app)) {
        MenuItem({
          symbolStartIcon: new SymbolGlyphModifier($r('sys.symbol.trash'))
            .fontSize(18)
            .fontColor([$r('app.color.status_danger')]),
          content: '卸载'
        })
          .contentFontColor($r('app.color.status_danger'))
          .onClick(() => this.onConfirmUninstallGuest(app))
      }
    }
  }

  @Builder
  private installedAppRow(app: InstalledGuestItem) {
    Row({ space: 10 }) {
      Row({ space: 12 }) {
        if (app.iconPath && app.iconPath.length > 0) {
          Image(`file://${app.iconPath}`)
            .width(42)
            .height(42)
            .borderRadius(11)
            .objectFit(ImageFit.Cover)
            .backgroundColor($r('app.color.inset_background'))
        } else {
          Column() {
            Text(this.appInitial(app.name))
              .fontSize(17)
              .fontWeight(FontWeight.Bold)
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
          }
          .width(42)
          .height(42)
          .borderRadius(11)
          .justifyContent(FlexAlign.Center)
          .alignItems(HorizontalAlign.Center)
          .backgroundColor($r('app.color.inset_background'))
        }

        Column({ space: 2 }) {
          Text(app.name)
            .fontSize(15)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_primary'))
            .maxLines(1)
            .textOverflow({ overflow: TextOverflow.Ellipsis })
          Text(`${app.version} · ${app.bundleId}`)
            .fontSize(11.5)
            .fontColor($r('app.color.text_secondary'))
            .maxLines(1)
            .wordBreak(WordBreak.BREAK_ALL)
            .textOverflow({ overflow: TextOverflow.Ellipsis })
        }
        .alignItems(HorizontalAlign.Start)
        .layoutWeight(1)
      }
      .layoutWeight(1)
      .alignItems(VerticalAlign.Center)
      .onClick(() => this.onLaunchGuest(app))

      Button({ type: ButtonType.Circle, stateEffect: true }) {
        if (this.shortcutBusyId.length > 0 && this.shortcutBusyId === this.appKey(app)) {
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
    .padding({ top: 10, bottom: 10 })
  }

  @Builder
  private envGridCell(
    title: string,
    detail: string,
    ok: boolean,
    actionLabel: string,
    canUpdate: boolean,
    onUpdate: () => void
  ) {
    Column({ space: 6 }) {
      Row({ space: 6 }) {
        SymbolGlyph(ok ? $r('sys.symbol.checkmark_circle_fill') : $r('sys.symbol.exclamationmark_circle'))
          .fontSize(16)
          .fontColor([ok ? $r('app.color.status_success') : $r('app.color.status_warning')])
        Text(title)
          .fontSize(14)
          .fontWeight(FontWeight.Medium)
          .fontColor($r('app.color.text_primary'))
          .maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
          .layoutWeight(1)
      }
      .width('100%')
      .alignItems(VerticalAlign.Center)

      Text(detail)
        .fontSize(11.5)
        .fontColor($r('app.color.text_secondary'))
        .maxLines(1)
        .textOverflow({ overflow: TextOverflow.Ellipsis })
        .width('100%')

      Button(actionLabel)
        .width('100%')
        .height(30)
        .fontSize(12)
        .fontWeight(FontWeight.Medium)
        .fontColor(canUpdate ? $r('sys.color.ohos_id_color_emphasize') : $r('app.color.text_secondary'))
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(9)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
        .enabled(canUpdate)
        .opacity(canUpdate ? 1 : 0.45)
        .margin({ top: 2 })
        .onClick(() => onUpdate())
    }
    .alignItems(HorizontalAlign.Start)
    .layoutWeight(1)
    .padding({ left: 12, right: 12, top: 11, bottom: 11 })
    .backgroundColor($r('app.color.inset_background'))
    .borderRadius(14)
  }

  @Builder
  private huaweiAuthSheet() {
    Column({ space: 12 }) {
      Row() {
        Text('登录华为开发者账号')
          .fontSize(18)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
        Blank()
        Button('取消')
          .fontSize(13)
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => {
            cancelHuaweiSign();
            this.authSheetVisible = false;
            this.authUrl = '';
          })
      }
      .width('100%')
      .padding({ left: 16, right: 16, top: 12 })

      if (this.authUrl.length > 0) {
        Web({ src: this.authUrl, controller: this.webController })
          .javaScriptAccess(true)
          .domStorageAccess(true)
          .darkMode(WebDarkMode.Auto)
          .width('100%')
          .layoutWeight(1)
      }
    }
    .width('100%')
    .height('100%')
  }

  @Builder
  private taskDetailSheet() {
    Column({ space: 14 }) {
      Row({ space: 10 }) {
        Column({ space: 2 }) {
          Text(this.currentJobTitle())
            .fontSize(18)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('app.color.text_primary'))
          if (this.snapshot && this.snapshot.job.stage.length > 0) {
            Text(this.snapshot.job.stage)
              .fontSize(12.5)
              .fontColor($r('app.color.text_secondary'))
              .maxLines(2)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
          }
        }
        .alignItems(HorizontalAlign.Start)
        .layoutWeight(1)

        if (this.snapshot?.job.running) {
          Button(this.jobCancelling ? '取消中' : '取消任务')
            .height(32)
            .fontSize(12.5)
            .borderRadius(16)
            .backgroundColor($r('app.color.danger_soft'))
            .fontColor($r('app.color.status_danger'))
            .enabled(!this.jobCancelling)
            .onClick(() => this.onCancelCurrentJob())
        } else {
          Button('关闭')
            .height(32)
            .fontSize(12.5)
            .borderRadius(16)
            .backgroundColor($r('app.color.inset_background'))
            .fontColor($r('app.color.text_primary'))
            .onClick(() => {
              this.taskSheetVisible = false;
            })
        }
      }
      .width('100%')

      if (this.snapshot) {
        Row({ space: 10 }) {
          Progress({ value: this.snapshot.job.progress, total: 100, type: ProgressType.Linear })
            .layoutWeight(1)
            .color(this.snapshot.job.running || this.snapshot.job.ok
              ? $r('sys.color.ohos_id_color_emphasize')
              : $r('app.color.status_danger'))
          Text(`${this.snapshot.job.progress}%`)
            .fontSize(13)
            .fontWeight(FontWeight.Medium)
            .fontFamily('monospace')
            .fontColor($r('app.color.text_secondary'))
        }
        .width('100%')
        .alignItems(VerticalAlign.Center)
      }

      if (this.installQueue.length > 0) {
        Column({ space: 8 }) {
          Row() {
            Text(`安装队列 (${this.queueDoneCount()}/${this.installQueue.length})`)
              .fontSize(13.5)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('app.color.text_primary'))
            Blank()
            Text(this.hasActiveInstallQueue() ? '清空待装' : '清空')
              .fontSize(12)
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
              .onClick(() => this.onClearInstallQueue())
          }
          .width('100%')

          Column({ space: 6 }) {
            ForEach(this.installQueue, (item: QueuedInstallItem) => {
              Row({ space: 10 }) {
                if (item.status === 'copying' || item.status === 'installing') {
                  LoadingProgress()
                    .width(15)
                    .height(15)
                    .color($r('sys.color.ohos_id_color_emphasize'))
                } else {
                  SymbolGlyph(item.status === 'done'
                    ? $r('sys.symbol.checkmark_circle_fill')
                    : (item.status === 'failed'
                      ? $r('sys.symbol.xmark_circle_fill')
                      : $r('sys.symbol.clock')))
                    .fontSize(16)
                    .fontColor([item.status === 'done'
                      ? $r('app.color.status_success')
                      : (item.status === 'failed'
                        ? $r('app.color.status_danger')
                        : $r('app.color.text_secondary'))])
                }
                Column({ space: 2 }) {
                  Text(item.name)
                    .fontSize(13)
                    .fontWeight(FontWeight.Medium)
                    .fontColor($r('app.color.text_primary'))
                    .maxLines(1)
                    .textOverflow({ overflow: TextOverflow.Ellipsis })
                  Text(this.queueStatusLabel(item))
                    .fontSize(11)
                    .fontColor(item.status === 'failed'
                      ? $r('app.color.status_danger')
                      : $r('app.color.text_secondary'))
                    .maxLines(1)
                    .textOverflow({ overflow: TextOverflow.Ellipsis })
                }
                .alignItems(HorizontalAlign.Start)
                .layoutWeight(1)

                if (item.status === 'pending') {
                  Text('移除')
                    .fontSize(12)
                    .fontColor($r('app.color.text_secondary'))
                    .onClick(() => this.onRemoveQueuedItem(item.id))
                }
              }
              .width('100%')
              .padding({ left: 10, right: 10, top: 8, bottom: 8 })
              .backgroundColor($r('app.color.inset_background'))
              .borderRadius(10)
            }, (item: QueuedInstallItem) => `${item.id}_${item.status}_${item.error}`)
          }
          .width('100%')
        }
        .width('100%')
      }

      if (this.snapshot && this.snapshot.job.logs.length > 0) {
        Column({ space: 6 }) {
          Text('实时执行日志')
            .fontSize(13)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_secondary'))
            .width('100%')
          Scroll() {
            Column({ space: 2 }) {
              ForEach(this.snapshot.job.logs.slice(-40), (line: string) => {
                Text(line)
                  .fontSize(10.5)
                  .fontFamily('monospace')
                  .fontColor($r('app.color.log_text'))
                  .width('100%')
              })
            }
            .width('100%')
            .padding(10)
          }
          .width('100%')
          .layoutWeight(1)
          .backgroundColor($r('app.color.log_background'))
          .borderRadius(12)
        }
        .width('100%')
        .layoutWeight(1)
      }
    }
    .width('100%')
    .height('100%')
    .padding({ left: 18, right: 18, top: 18, bottom: Math.max(20, this.safeBottom + 12) })
    .backgroundColor($r('app.color.page_background'))
  }

  @Builder
  private rootfsTreePickerSheet() {
    Column({ space: 12 }) {
      Row({ space: 10 }) {
        Column({ space: 2 }) {
          Text('选择要重建的 RootFS 目录')
            .fontSize(17)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('app.color.text_primary'))
          Text(this.rootfsTreeIpswName ? `固件：${this.rootfsTreeIpswName}` : '按需增量覆盖，不清空未选目录与用户数据')
            .fontSize(11.5)
            .fontColor($r('app.color.text_secondary'))
            .maxLines(1)
            .textOverflow({ overflow: TextOverflow.Ellipsis })
        }
        .alignItems(HorizontalAlign.Start)
        .layoutWeight(1)

        Button('取消')
          .height(32)
          .fontSize(13)
          .borderRadius(16)
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => this.onDismissRootfsTreePicker(true))
      }
      .width('100%')

      Row({ space: 8 }) {
        Text(this.rootfsSelectedPaths.length === 0
          ? '未选择目录'
          : (this.isAllTopLevelRootfsSelected()
            ? '已全选 RootFS'
            : `已选 ${this.rootfsSelectedPaths.length} 个目录`))
          .fontSize(12.5)
          .fontWeight(FontWeight.Medium)
          .fontColor(this.rootfsSelectedPaths.length > 0
            ? $r('sys.color.ohos_id_color_emphasize')
            : $r('app.color.text_secondary'))
        Blank()
        Button('全选')
          .height(28)
          .fontSize(12)
          .borderRadius(14)
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .enabled(!this.rootfsTreeLoading && this.rootfsTreeNodes.length > 0)
          .onClick(() => this.onSelectAllRootfsTopLevel())
        Button('清空')
          .height(28)
          .fontSize(12)
          .borderRadius(14)
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .enabled(this.rootfsSelectedPaths.length > 0)
          .onClick(() => this.onClearRootfsSelection())
      }
      .width('100%')

      if (this.rootfsTreeLoading) {
        Column({ space: 10 }) {
          LoadingProgress()
            .width(32)
            .height(32)
            .color($r('sys.color.ohos_id_color_emphasize'))
          Text('正在直连挂载 IPSW 读取目录结构...')
            .fontSize(13)
            .fontColor($r('app.color.text_secondary'))
        }
        .width('100%')
        .layoutWeight(1)
        .justifyContent(FlexAlign.Center)
      } else if (this.rootfsTreeError.length > 0) {
        Column({ space: 10 }) {
          SymbolGlyph($r('sys.symbol.exclamationmark_circle'))
            .fontSize(28)
            .fontColor([$r('app.color.status_danger')])
          Text(this.rootfsTreeError)
            .fontSize(13)
            .fontColor($r('app.color.status_danger'))
            .textAlign(TextAlign.Center)
        }
        .width('100%')
        .layoutWeight(1)
        .justifyContent(FlexAlign.Center)
        .padding(16)
      } else {
        List({ space: 2 }) {
          ForEach(this.rootfsTreeNodes, (node: RootfsVisibleNode) => {
            ListItem() {
              Row({ space: 6 }) {
                if (node.hasChildren) {
                  Row() {
                    if (node.loading) {
                      LoadingProgress()
                        .width(14)
                        .height(14)
                        .color($r('app.color.text_secondary'))
                    } else {
                      SymbolGlyph(node.expanded ? $r('sys.symbol.chevron_down') : $r('sys.symbol.chevron_right'))
                        .fontSize(14)
                        .fontColor([$r('app.color.text_secondary')])
                    }
                  }
                  .width(26)
                  .height(36)
                  .justifyContent(FlexAlign.Center)
                  .onClick(() => this.onToggleExpandRootfsNode(node))
                } else {
                  Blank().width(26)
                }

                Row({ space: 8 }) {
                  SymbolGlyph(
                    node.checkState === 'checked'
                      ? $r('sys.symbol.checkmark_square_fill')
                      : (node.checkState === 'partial'
                        ? $r('sys.symbol.minus_square_fill')
                        : $r('sys.symbol.square'))
                  )
                    .fontSize(19)
                    .fontColor([
                      node.checkState === 'unchecked'
                        ? $r('app.color.text_secondary')
                        : $r('sys.color.ohos_id_color_emphasize')
                    ])

                  Column({ space: 1 }) {
                    Text(node.name)
                      .fontSize(14)
                      .fontWeight(node.depth === 0 ? FontWeight.Medium : FontWeight.Normal)
                      .fontColor($r('app.color.text_primary'))
                      .maxLines(1)
                      .textOverflow({ overflow: TextOverflow.Ellipsis })
                    if (node.hint.length > 0) {
                      Text(node.hint)
                        .fontSize(11)
                        .fontColor($r('app.color.text_secondary'))
                        .maxLines(1)
                    }
                  }
                  .alignItems(HorizontalAlign.Start)
                  .layoutWeight(1)
                }
                .layoutWeight(1)
                .height(42)
                .alignItems(VerticalAlign.Center)
                .onClick(() => this.toggleRootfsNodeSelection(node.path))
              }
              .width('100%')
              .padding({ left: 6 + node.depth * 18, right: 10 })
              .backgroundColor(node.checkState === 'checked'
                ? $r('app.color.inset_background')
                : Color.Transparent)
              .borderRadius(10)
            }
          }, (node: RootfsVisibleNode) => `${node.path}:${node.expanded ? 1 : 0}:${node.loading ? 1 : 0}:${node.checkState}`)
        }
        .width('100%')
        .layoutWeight(1)
        .scrollBar(BarState.Auto)
        .padding({ top: 4, bottom: 4 })
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(14)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }

      Button(this.rootfsSelectedPaths.length === 0
        ? '请先勾选要重建的目录'
        : (this.isAllTopLevelRootfsSelected()
          ? '全量重建 RootFS'
          : `开始重建已选 ${this.rootfsSelectedPaths.length} 个目录`))
        .width('100%')
        .height(44)
        .fontSize(14.5)
        .fontWeight(FontWeight.Medium)
        .borderRadius(12)
        .enabled(!this.rootfsTreeLoading && this.rootfsSelectedPaths.length > 0)
        .opacity((!this.rootfsTreeLoading && this.rootfsSelectedPaths.length > 0) ? 1 : 0.45)
        .onClick(() => this.onConfirmRootfsTreeRebuild())
    }
    .width('100%')
    .height('100%')
    .padding({ left: 18, right: 18, top: 18, bottom: Math.max(18, this.safeBottom + 12) })
    .backgroundColor($r('app.color.page_background'))
  }

  // =========================================================================
  // Global Sticky Bottom Task Dock
  // =========================================================================

  @Builder
  private globalTaskDock() {
    if (this.snapshot && this.shouldShowTaskDock()) {
      Column({ space: 6 }) {
        Row({ space: 10 }) {
          if (this.snapshot.job.running || this.hasActiveInstallQueue()) {
            LoadingProgress()
              .width(18)
              .height(18)
              .color($r('sys.color.ohos_id_color_emphasize'))
          } else {
            SymbolGlyph(this.snapshot.job.ok
              ? $r('sys.symbol.checkmark_circle_fill')
              : $r('sys.symbol.xmark_circle_fill'))
              .fontSize(18)
              .fontColor([this.snapshot.job.ok ? $r('app.color.status_success') : $r('app.color.status_danger')])
          }

          Column({ space: 2 }) {
            Row({ space: 6 }) {
              Text(this.currentJobTitle())
                .fontSize(13.5)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_primary'))
                .maxLines(1)
                .textOverflow({ overflow: TextOverflow.Ellipsis })
              if (this.installQueue.length > 1) {
                Text(`${this.queueDoneCount()}/${this.installQueue.length}`)
                  .fontSize(11)
                  .fontFamily('monospace')
                  .fontColor($r('sys.color.ohos_id_color_emphasize'))
                  .padding({ left: 6, right: 6, top: 1, bottom: 1 })
                  .backgroundColor($r('app.color.inset_background'))
                  .borderRadius(6)
              }
            }
            Text(this.snapshot.job.stage || (this.snapshot.job.error || '点击查看队列与日志'))
              .fontSize(11.5)
              .fontColor(this.snapshot.job.running || this.snapshot.job.ok
                ? $r('app.color.text_secondary')
                : $r('app.color.status_danger'))
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
          }
          .alignItems(HorizontalAlign.Start)
          .layoutWeight(1)
          .onClick(() => {
            this.taskSheetVisible = true;
          })

          if (this.snapshot.job.running) {
            Text(`${this.snapshot.job.progress}%`)
              .fontSize(12)
              .fontWeight(FontWeight.Medium)
              .fontFamily('monospace')
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
            Button(this.jobCancelling ? '...' : '取消')
              .height(28)
              .fontSize(11.5)
              .borderRadius(14)
              .padding({ left: 10, right: 10 })
              .backgroundColor($r('app.color.danger_soft'))
              .fontColor($r('app.color.status_danger'))
              .enabled(!this.jobCancelling)
              .onClick(() => this.onCancelCurrentJob())
          } else {
            Button('详情')
              .height(28)
              .fontSize(11.5)
              .borderRadius(14)
              .padding({ left: 10, right: 10 })
              .backgroundColor($r('app.color.inset_background'))
              .fontColor($r('app.color.text_primary'))
              .onClick(() => {
                this.taskSheetVisible = true;
              })
            SymbolGlyph($r('sys.symbol.xmark_circle'))
              .fontSize(18)
              .fontColor([$r('app.color.text_secondary')])
              .onClick(() => {
                this.taskDockDismissed = true;
              })
          }
        }
        .width('100%')
        .alignItems(VerticalAlign.Center)

        if (this.snapshot.job.running) {
          Progress({ value: this.snapshot.job.progress, total: 100, type: ProgressType.Linear })
            .width('100%')
            .height(3)
            .color($r('sys.color.ohos_id_color_emphasize'))
        }
      }
      .width('100%')
      .padding({ left: 16, right: 16, top: 11, bottom: 11 })
      .backgroundEffect({
        radius: 36,
        saturation: 1.25,
        brightness: 1.02,
        color: $r('app.color.float_bar_blur')
      })
      .borderRadius(24)
      .border({ width: 0.75, color: $r('app.color.glass_rim') })
      .shadow({ radius: 18, offsetY: 6, color: $r('app.color.float_shadow') })
    }
  }

  // =========================================================================
  // Mode A: First-Time Setup Wizard (3 focused steps)
  // =========================================================================

  @Builder
  private wizardConnectStep() {
    Column({ space: 14 }) {
      Column({ space: 6 }) {
        Text('连接无线调试')
          .fontSize(24)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
          .width('100%')
        Text('在「设置 → 系统 → 开发者选项 → 无线调试」打开开关，填入端口后点击连接（本机 IP 将自动转为 127.0.0.1）。首次连接请在弹窗选择「始终信任」。')
          .fontSize(13)
          .lineHeight(20)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')
      }
      .width('100%')

      Column({ space: 10 }) {
        Text('调试地址')
          .fontSize(13)
          .fontWeight(FontWeight.Medium)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')

        TextInput({ placeholder: '例如 127.0.0.1:37269', text: this.hdcAddrInput })
          .width('100%')
          .height(44)
          .fontColor($r('app.color.text_primary'))
          .placeholderColor($r('app.color.text_secondary'))
          .backgroundColor($r('app.color.inset_background'))
          .borderRadius(12)
          .onChange((val: string) => {
            this.hdcAddrInput = val;
          })

        Button() {
          Row({ space: 6 }) {
            SymbolGlyph($r('sys.symbol.wifi'))
              .fontSize(16)
              .fontColor(['#FFFFFF'])
            Text(this.connecting ? '正在连接...' : (this.snapshot?.device.connected ? '重新连接' : '连接无线调试'))
              .fontSize(15)
              .fontWeight(FontWeight.Medium)
              .fontColor('#FFFFFF')
          }
        }
          .width('100%')
          .height(44)
          .borderRadius(12)
          .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
          .enabled(!this.connecting)
          .onClick(() => this.onConnectHdc())
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(20)

      if (this.snapshot) {
        Column({ space: 4 }) {
          CheckItemRow({
            title: '无线调试',
            detail: this.snapshot.device.connected
              ? `${this.snapshot.device.model} · ${this.snapshot.device.addr}`
              : (this.snapshot.device.lastError || '尚未连接'),
            ok: this.snapshot.device.connected
          })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({
            title: '设备标识 (UDID)',
            detail: this.snapshot.device.udid || '连接后自动获取',
            ok: this.snapshot.device.udid.length > 0
          })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({
            title: '可用空间',
            detail: `${formatBytes(this.snapshot.device.freeBytes)}（建议 ≥ 8 GB）`,
            ok: this.snapshot.device.freeBytes >= 8 * 1024 * 1024 * 1024
          })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({
            title: '内置运行环境模板',
            detail: this.snapshot.templatesReady ? '已就绪' : '缺少部分组件',
            ok: this.snapshot.templatesReady
          })
        }
        .width('100%')
        .padding(16)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(18)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
  }

  @Builder
  private wizardSignStep() {
    Column({ space: 14 }) {
      Column({ space: 6 }) {
        Text('登录开发者账号')
          .fontSize(24)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
          .width('100%')
        Text('登录华为开发者账号以自动生成本机签名证书，用于统一签名运行环境与 iOS 应用。')
          .fontSize(13)
          .lineHeight(20)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')
      }
      .width('100%')

      if (this.snapshot) {
        Column({ space: 12 }) {
          CheckItemRow({
            title: '签名证书',
            detail: this.snapshot.signingSummary,
            ok: this.snapshot.signingReady
          })
          if (this.snapshot.huaweiAuth.authenticated) {
            Divider().color($r('app.color.border_subtle'))
            CheckItemRow({
              title: '华为账号',
              detail: `${this.snapshot.huaweiAuth.userName}（${this.snapshot.huaweiAuth.realName ? '已实名 · 180 天' : '未实名 · 14 天'}）`,
              ok: true
            })
          }
          Button() {
            Row({ space: 6 }) {
              SymbolGlyph($r('sys.symbol.person'))
                .fontSize(16)
                .fontColor(['#FFFFFF'])
              Text(this.snapshot.signingReady ? '刷新签名证书' : '登录华为账号')
                .fontSize(15)
                .fontWeight(FontWeight.Medium)
                .fontColor('#FFFFFF')
            }
          }
            .width('100%')
            .height(44)
            .borderRadius(12)
            .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
            .enabled(this.snapshot.device.connected && !this.snapshot.job.running)
            .onClick(() => this.onStartHuaweiSign())
        }
        .width('100%')
        .padding(16)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(18)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
  }

  @Builder
  private wizardFirmwareStep() {
    Column({ space: 14 }) {
      Column({ space: 6 }) {
        Text('安装完整运行环境')
          .fontSize(24)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
          .width('100%')
        Text('选择 iOS 27 固件 (.ipsw)，一次性完成系统缓存、模拟器与全部系统应用部署。')
          .fontSize(13)
          .lineHeight(20)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')
      }
      .width('100%')

      if (this.snapshot && this.snapshot.device.hasIoscache && !this.snapshot.ioscacheSoReady) {
        Column({ space: 10 }) {
          Row({ space: 8 }) {
            SymbolGlyph($r('sys.symbol.exclamationmark_triangle_fill'))
              .fontSize(18)
              .fontColor([$r('app.color.status_warning')])
            Text('共享缓存需要更新')
              .fontSize(15)
              .fontWeight(FontWeight.Bold)
              .fontColor($r('app.color.text_primary'))
              .layoutWeight(1)
            Text('必选')
              .fontSize(11)
              .fontWeight(FontWeight.Medium)
              .fontColor($r('app.color.status_warning'))
              .padding({ left: 7, right: 7, top: 2, bottom: 2 })
              .backgroundColor($r('app.color.inset_background'))
              .borderRadius(6)
          }
          .width('100%')

          Text('检测到当前共享缓存为旧版，请选择 iOS 27 固件 (.ipsw) 快速重建共享缓存。')
            .fontSize(12.5)
            .fontColor($r('app.color.text_secondary'))
            .lineHeight(18)
            .width('100%')

          Button('选择 .ipsw 立即更新共享缓存 (ioscache)')
            .width('100%')
            .height(42)
            .fontSize(14)
            .fontWeight(FontWeight.Medium)
            .borderRadius(12)
            .backgroundColor($r('app.color.status_warning'))
            .fontColor('#FFFFFF')
            .enabled(this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
            .onClick(() => this.onPickIpswAndUpdateComponent('ioscache'))
        }
        .width('100%')
        .padding(16)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(18)
        .border({ width: 1.2, color: $r('app.color.status_warning') })
      }

      this.ipswImportCard()

      this.componentGridCard()
    }
    .width('100%')
  }

  // =========================================================================
  // Mode B: Daily 3-Tab Console (Tab 0: 应用, Tab 1: 环境, Tab 2: 设置)
  // =========================================================================

  @Builder
  private appsTab() {
    if (this.snapshot) {
      Column({ space: 14 }) {
        // Optional runtime update banner
        if (this.snapshot.runtimeUpdateAvailable) {
          Column({ space: 10 }) {
            Row({ space: 8 }) {
              SymbolGlyph($r('sys.symbol.arrow_up_circle_fill'))
                .fontSize(18)
                .fontColor([$r('app.color.status_success')])
              Text('发现新版运行环境')
                .fontSize(14.5)
                .fontWeight(FontWeight.Bold)
                .fontColor($r('app.color.update_card_title'))
                .layoutWeight(1)
              Text(`${this.snapshot.device.versionCode} → ${this.snapshot.bundledVersionCode}`)
                .fontSize(11)
                .fontWeight(FontWeight.Medium)
                .fontFamily('monospace')
                .fontColor($r('app.color.update_badge_text'))
                .padding({ left: 7, right: 7, top: 2, bottom: 2 })
                .backgroundColor($r('app.color.update_badge_bg'))
                .borderRadius(6)
            }
            .width('100%')

            Button('立即更新果易通与运行库')
              .width('100%')
              .height(38)
              .fontSize(14)
              .fontWeight(FontWeight.Medium)
              .borderRadius(11)
              .backgroundColor($r('app.color.update_button_bg'))
              .fontColor('#FFFFFF')
              .enabled(this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
              .onClick(() => this.onUpdateRuntime())
          }
          .width('100%')
          .padding(14)
          .backgroundColor($r('app.color.update_card_bg'))
          .borderRadius(18)
          .border({ width: 1, color: $r('app.color.update_card_border') })
        }

        // ClashBox-inspired 2-column Bento Overview Row
        Row({ space: 12 }) {
          // Left Bento Card: Harmonios Runtime Status
          Column({ space: 6 }) {
            Row({ space: 6 }) {
              Text('果易通环境')
                .fontSize(13)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_secondary'))
              Blank()
              Row()
                .width(7)
                .height(7)
                .borderRadius(4)
                .backgroundColor($r('app.color.status_success'))
            }
            .width('100%')

            Text(this.snapshot.device.versionCode > 0 ? `v${this.snapshot.device.versionCode}` : '已就绪')
              .fontSize(20)
              .fontWeight(FontWeight.Bold)
              .fontFamily('monospace')
              .fontColor($r('app.color.text_primary'))
              .maxLines(1)
              .width('100%')

            Blank()

            Row() {
              Blank()
              Button('打开果易通')
                .height(30)
                .fontSize(12)
                .fontWeight(FontWeight.Medium)
                .borderRadius(15)
                .padding({ left: 12, right: 12 })
                .backgroundColor($r('app.color.inset_background'))
                .fontColor($r('sys.color.ohos_id_color_emphasize'))
                .onClick(() => this.onOpenHarmonios())
            }
            .width('100%')
          }
          .alignItems(HorizontalAlign.Start)
          .layoutWeight(1)
          .height(124)
          .padding(14)
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(20)
          .border({ width: 0.6, color: $r('app.color.card_rim') })

          // Right Bento Card: Apps & Quick Install
          Column({ space: 6 }) {
            Row({ space: 6 }) {
              Text('已装应用')
                .fontSize(13)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_secondary'))
              Blank()
              Text(this.snapshot.jailbreak?.sileoEnabled ? 'JB' : 'iOS')
                .fontSize(10.5)
                .fontWeight(FontWeight.Bold)
                .fontColor(this.snapshot.jailbreak?.sileoEnabled
                  ? $r('app.color.status_success')
                  : $r('sys.color.ohos_id_color_emphasize'))
                .padding({ left: 6, right: 6, top: 1, bottom: 1 })
                .backgroundColor($r('app.color.inset_background'))
                .borderRadius(6)
            }
            .width('100%')

            Text(`${this.userApps.length} 用户 · ${this.systemApps.length} 系统`)
              .fontSize(15.5)
              .fontWeight(FontWeight.Bold)
              .fontColor($r('app.color.text_primary'))
              .maxLines(1)
              .width('100%')

            Blank()

            Row() {
              Blank()
              Button(this.hasActiveInstallQueue() ? '继续添加' : '+ 安装应用')
                .height(30)
                .fontSize(12)
                .fontWeight(FontWeight.Medium)
                .borderRadius(15)
                .padding({ left: 12, right: 12 })
                .backgroundColor($r('app.color.inset_background'))
                .fontColor($r('sys.color.ohos_id_color_emphasize'))
                .enabled(this.snapshot.device.connected && this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.isNonIpaJobRunning())
                .opacity((this.snapshot.device.connected && this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.isNonIpaJobRunning()) ? 1 : 0.45)
                .onClick(() => this.onPickAndInstallIpa())
            }
            .width('100%')
          }
          .alignItems(HorizontalAlign.Start)
          .layoutWeight(1)
          .height(124)
          .padding(14)
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(20)
          .border({ width: 0.6, color: $r('app.color.card_rim') })
        }
        .width('100%')

        // Search bar when there are plenty of apps
        if (this.snapshot.device.installedApps.length >= 6) {
          Row({ space: 8 }) {
            TextInput({ placeholder: '搜索已安装应用名称或 Bundle ID...', text: this.appSearchQuery })
              .layoutWeight(1)
              .height(38)
              .fontSize(13.5)
              .backgroundColor(Color.Transparent)
              .fontColor($r('app.color.text_primary'))
              .placeholderColor($r('app.color.text_secondary'))
              .onChange((val: string) => {
                this.appSearchQuery = val;
              })
            if (this.appSearchQuery.length > 0) {
              SymbolGlyph($r('sys.symbol.xmark_circle_fill'))
                .fontSize(16)
                .fontColor([$r('app.color.text_secondary')])
                .onClick(() => {
                  this.appSearchQuery = '';
                })
            }
          }
          .width('100%')
          .padding({ left: 12, right: 12 })
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(14)
          .border({ width: 0.5, color: $r('app.color.border_subtle') })
        }

        // User Apps Section
        Column({ space: 6 }) {
          SectionHeader({
            title: `用户应用 (${this.filteredApps(this.userApps).length})`
          })

          if (this.filteredApps(this.userApps).length === 0) {
            Text(this.appSearchQuery.trim().length > 0
              ? '未找到匹配的用户应用'
              : '暂无用户安装的应用，点击上方按钮可多选 .ipa / .tipa / .app / .deb 排队安装。')
              .fontSize(13)
              .fontColor($r('app.color.text_secondary'))
              .textAlign(TextAlign.Center)
              .width('100%')
              .padding({ top: 22, bottom: 22, left: 16, right: 16 })
              .backgroundColor($r('app.color.card_background'))
              .borderRadius(18)
              .border({ width: 0.5, color: $r('app.color.border_subtle') })
          } else {
            Column() {
              ForEach(this.filteredApps(this.userApps), (app: InstalledGuestItem, idx: number) => {
                if (idx > 0) {
                  Divider().color($r('app.color.border_subtle'))
                }
                this.installedAppRow(app)
              }, (app: InstalledGuestItem) => `${app.category ?? 'user'}_${app.bundleId}_${app.containerUuid ?? ''}_${app.moduleName}_${app.iconPath ?? ''}`)
            }
            .width('100%')
            .padding({ left: 14, right: 14 })
            .backgroundColor($r('app.color.card_background'))
            .borderRadius(18)
            .border({ width: 0.5, color: $r('app.color.border_subtle') })
          }
        }
        .width('100%')

        // System Apps Section (collapsed by default, auto-expands on search)
        if (this.systemApps.length > 0) {
          Column({ space: 6 }) {
            Row() {
              Text(`系统应用 (${this.filteredApps(this.systemApps).length})`)
                .fontSize(13)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_secondary'))
              Blank()
              Text(this.showSystemApps || this.appSearchQuery.trim().length > 0 ? '收起' : '展开')
                .fontSize(12.5)
                .fontColor($r('sys.color.ohos_id_color_emphasize'))
                .padding({ left: 8, top: 2, bottom: 2 })
                .onClick(() => {
                  this.showSystemApps = !this.showSystemApps;
                })
            }
            .padding({ left: 4, right: 4 })
            .width('100%')

            if (this.showSystemApps || this.appSearchQuery.trim().length > 0) {
              if (this.filteredApps(this.systemApps).length === 0) {
                Text('未找到匹配的系统应用')
                  .fontSize(13)
                  .fontColor($r('app.color.text_secondary'))
                  .textAlign(TextAlign.Center)
                  .width('100%')
                  .padding({ top: 16, bottom: 16 })
                  .backgroundColor($r('app.color.card_background'))
                  .borderRadius(18)
                  .border({ width: 0.5, color: $r('app.color.border_subtle') })
              } else {
                Column() {
                  ForEach(this.filteredApps(this.systemApps), (app: InstalledGuestItem, idx: number) => {
                    if (idx > 0) {
                      Divider().color($r('app.color.border_subtle'))
                    }
                    this.installedAppRow(app)
                  }, (app: InstalledGuestItem) => `${app.category ?? 'system'}_${app.bundleId}_${app.containerUuid ?? ''}_${app.moduleName}_${app.iconPath ?? ''}`)
                }
                .width('100%')
                .padding({ left: 14, right: 14 })
                .backgroundColor($r('app.color.card_background'))
                .borderRadius(18)
                .border({ width: 0.5, color: $r('app.color.border_subtle') })
              }
            }
          }
          .width('100%')
        }
      }
      .width('100%')
    }
  }

  @Builder
  private jailbreakCard() {
    if (this.snapshot) {
      Column({ space: 6 }) {
        SectionHeader({
          title: '越狱环境（Rootless / Sileo）',
          trailing: this.snapshot.jailbreak?.sileoEnabled
            ? '已启用'
            : (this.snapshot.jailbreak?.bootstrapInstalled ? '已安装 /var/jb' : '未启用')
        })

        Column({ space: 12 }) {
          Row({ space: 12 }) {
            Column({ space: 2 }) {
              Text('Sileo 与 Rootless 引导')
                .fontSize(14.5)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_primary'))
              Text('在 /var/jb 部署 Procursus CLI、dpkg/apt 与 Sileo')
                .fontSize(12)
                .fontColor($r('app.color.text_secondary'))
                .maxLines(2)
            }
            .alignItems(HorizontalAlign.Start)
            .layoutWeight(1)

            Button(this.snapshot.jailbreak?.sileoEnabled ? '停用' : '启用')
              .height(32)
              .fontSize(12.5)
              .fontWeight(FontWeight.Medium)
              .borderRadius(16)
              .padding({ left: 15, right: 15 })
              .backgroundColor(this.snapshot.jailbreak?.sileoEnabled
                ? $r('app.color.inset_background')
                : $r('sys.color.ohos_id_color_emphasize'))
              .fontColor(this.snapshot.jailbreak?.sileoEnabled
                ? $r('app.color.text_primary')
                : '#FFFFFF')
              .enabled(this.snapshot.device.connected && !this.snapshot.job.running)
              .opacity((this.snapshot.device.connected && !this.snapshot.job.running) ? 1 : 0.45)
              .onClick(() => {
                const cur = this.snapshot?.jailbreak?.sileoEnabled ?? false;
                this.onRequestSileoToggle(!cur);
              })
          }
          .width('100%')
          .alignItems(VerticalAlign.Center)

          if (this.snapshot.jailbreak?.sileoEnabled) {
            Divider().color($r('app.color.border_subtle'))

            Row({ space: 12 }) {
              Column({ space: 2 }) {
                Text('Tweak 插件注入')
                  .fontSize(14.5)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.text_primary'))
                Text('同步 /var/jb/usr/lib/TweakInject 过滤名单并在重启后生效')
                  .fontSize(12)
                  .fontColor($r('app.color.text_secondary'))
                  .maxLines(2)
              }
              .alignItems(HorizontalAlign.Start)
              .layoutWeight(1)

              Button(this.snapshot.jailbreak?.tweaksEnabled ? '关闭' : '开启')
                .height(32)
                .fontSize(12.5)
                .fontWeight(FontWeight.Medium)
                .borderRadius(16)
                .padding({ left: 15, right: 15 })
                .backgroundColor(this.snapshot.jailbreak?.tweaksEnabled
                  ? $r('app.color.inset_background')
                  : $r('app.color.status_warning'))
                .fontColor(this.snapshot.jailbreak?.tweaksEnabled
                  ? $r('app.color.text_primary')
                  : '#FFFFFF')
                .enabled(this.snapshot.device.connected && !this.snapshot.job.running)
                .opacity((this.snapshot.device.connected && !this.snapshot.job.running) ? 1 : 0.45)
                .onClick(() => {
                  const cur = this.snapshot?.jailbreak?.tweaksEnabled ?? false;
                  this.onRequestTweaksToggle(!cur);
                })
            }
            .width('100%')
            .alignItems(VerticalAlign.Center)

            if (this.findSileoApp() !== undefined) {
              Row({ space: 10 }) {
                Button('打开 Sileo')
                  .layoutWeight(1)
                  .height(38)
                  .fontSize(13.5)
                  .fontWeight(FontWeight.Medium)
                  .borderRadius(11)
                  .backgroundColor($r('app.color.inset_background'))
                  .fontColor($r('sys.color.ohos_id_color_emphasize'))
                  .onClick(() => {
                    const sileo = this.findSileoApp();
                    if (sileo) {
                      this.onLaunchGuest(sileo);
                    }
                  })
                Button('重装 Sileo.deb')
                  .layoutWeight(1)
                  .height(38)
                  .fontSize(13.5)
                  .fontWeight(FontWeight.Medium)
                  .borderRadius(11)
                  .backgroundColor($r('app.color.inset_background'))
                  .fontColor($r('app.color.text_primary'))
                  .enabled(!this.snapshot.job.running)
                  .onClick(() => this.onPickLocalSileoDeb())
              }
              .width('100%')
            } else {
              Button('手动选择本地 Sileo.deb 安装')
                .width('100%')
                .height(38)
                .fontSize(13.5)
                .fontWeight(FontWeight.Medium)
                .borderRadius(11)
                .backgroundColor($r('app.color.inset_background'))
                .fontColor($r('sys.color.ohos_id_color_emphasize'))
                .enabled(!this.snapshot.job.running)
                .onClick(() => this.onPickLocalSileoDeb())
            }
          } else {
            Button(this.snapshot.jailbreak?.localSileoDebReady
              ? '已导入本地 Sileo.deb（点击更换）'
              : '手动选择本地 Sileo.deb（免访问 GitHub）')
              .width('100%')
              .height(36)
              .fontSize(12.5)
              .fontWeight(FontWeight.Medium)
              .borderRadius(11)
              .backgroundColor($r('app.color.inset_background'))
              .fontColor(this.snapshot.jailbreak?.localSileoDebReady
                ? $r('app.color.status_success')
                : $r('app.color.text_secondary'))
              .enabled(!this.snapshot.job.running)
              .onClick(() => this.onPickLocalSileoDeb())
          }
        }
        .width('100%')
        .padding(16)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(18)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
      .width('100%')
    }
  }

  @Builder
  private componentGridCard() {
    if (this.snapshot) {
      Column({ space: 6 }) {
        SectionHeader({
          title: '运行环境组件与按需重建',
          trailing: this.snapshot.bundledVersionCode > 0 ? `模板 v${this.snapshot.bundledVersionCode}` : ''
        })

        Column({ space: 10 }) {
          Row({ space: 10 }) {
            this.envGridCell(
              '果易通',
              this.snapshot.device.hasLauncher ? `app · v${this.snapshot.device.versionCode}` : 'app · 未安装',
              this.snapshot.device.hasLauncher,
              '更新 app',
              this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running,
              () => this.onUpdateSingleComponent('app')
            )
            this.envGridCell(
              '运行库',
              this.snapshot.device.hasRuntime ? `runtime · v${this.snapshot.device.versionCode}` : 'runtime · 未安装',
              this.snapshot.device.hasRuntime,
              '更新 runtime',
              this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running,
              () => this.onUpdateSingleComponent('runtime')
            )
          }
          .width('100%')

          Row({ space: 10 }) {
            this.envGridCell(
              '共享缓存',
              (this.snapshot.device.hasIoscache && this.snapshot.ioscacheSoReady)
                ? `ioscache · v${this.snapshot.device.versionCode}`
                : (this.snapshot.device.hasIoscache ? 'ioscache · 待同步' : 'ioscache · 未安装'),
              this.snapshot.device.hasIoscache && this.snapshot.ioscacheSoReady,
              '重建 ioscache',
              this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running,
              () => this.onPickIpswAndUpdateComponent('ioscache')
            )
            this.envGridCell(
              '系统守护',
              this.snapshot.device.hasIossystm ? 'iossystm · 已安装' : 'iossystm · 未安装',
              this.snapshot.device.hasIossystm === true,
              '重建 system',
              this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running,
              () => this.onPickIpswAndUpdateComponent('iossystm')
            )
          }
          .width('100%')

          Row({ space: 10 }) {
            this.envGridCell(
              '系统软件',
              'sysapps · /Applications',
              this.snapshot.device.hasIossystm === true,
              '重建系统软件',
              this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running,
              () => this.onPickIpswAndUpdateComponent('sysapps')
            )
            this.envGridCell(
              '字体资源',
              'fonts · 字体与着色器',
              this.snapshot.ioscacheSoReady,
              '重建字体资源',
              this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running,
              () => this.onPickIpswAndUpdateComponent('fonts')
            )
          }
          .width('100%')

          Column({ space: 8 }) {
            Row({ space: 8 }) {
              SymbolGlyph(this.snapshot.device.hasIossystm ? $r('sys.symbol.checkmark_circle_fill') : $r('sys.symbol.exclamationmark_circle'))
                .fontSize(15)
                .fontColor([this.snapshot.device.hasIossystm ? $r('app.color.status_success') : $r('app.color.status_warning')])
              Column({ space: 2 }) {
                Text('系统镜像（RootFS 按目录树重建）')
                  .fontSize(13.5)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.text_primary'))
                Text('勾选需要重建的目录，跳过其余目录大幅提速')
                  .fontSize(11.5)
                  .fontColor($r('app.color.text_secondary'))
              }
              .alignItems(HorizontalAlign.Start)
              .layoutWeight(1)
            }
            .width('100%')

            Button('选择目录树重建 RootFS…')
              .width('100%')
              .height(34)
              .fontSize(12.5)
              .fontWeight(FontWeight.Medium)
              .borderRadius(10)
              .backgroundColor($r('app.color.card_background'))
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
              .enabled(this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
              .opacity((this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running) ? 1 : 0.45)
              .onClick(() => this.onOpenRootfsTreePicker())
          }
          .width('100%')
          .padding(12)
          .backgroundColor($r('app.color.inset_background'))
          .borderRadius(14)
        }
        .width('100%')
        .padding(14)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(18)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
      .width('100%')
    }
  }

  @Builder
  private ipswImportCard() {
    Column({ space: 6 }) {
      SectionHeader({ title: 'iOS 系统固件 (.ipsw)' })

      Column({ space: 12 }) {
        Column({ space: 3 }) {
          Text(RECOMMENDED_IPSW_TITLE)
            .fontSize(15)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_primary'))
            .width('100%')
          Text(`${RECOMMENDED_IPSW_FILENAME} · 约 11.2 GB`)
            .fontSize(12)
            .fontColor($r('app.color.text_secondary'))
            .width('100%')
        }
        .width('100%')

        Row({ space: 10 }) {
          Button() {
            Row({ space: 6 }) {
              SymbolGlyph($r('sys.symbol.arrow_down_circle'))
                .fontSize(15)
                .fontColor([$r('app.color.text_primary')])
              Text('下载固件')
                .fontSize(13.5)
                .fontColor($r('app.color.text_primary'))
            }
          }
            .layoutWeight(1)
            .height(38)
            .borderRadius(11)
            .backgroundColor($r('app.color.inset_background'))
            .enabled(!this.isCriticalJobLocked())
            .onClick(() => this.onOpenIpswDownload())

          Button() {
            Row({ space: 6 }) {
              SymbolGlyph($r('sys.symbol.link'))
                .fontSize(15)
                .fontColor([$r('app.color.text_primary')])
              Text('复制链接')
                .fontSize(13.5)
                .fontColor($r('app.color.text_primary'))
            }
          }
            .layoutWeight(1)
            .height(38)
            .borderRadius(11)
            .backgroundColor($r('app.color.inset_background'))
            .enabled(!this.isCriticalJobLocked())
            .onClick(() => this.onCopyIpswUrl())
        }
        .width('100%')

        Button() {
          Row({ space: 7 }) {
            SymbolGlyph($r('sys.symbol.folder_fill'))
              .fontSize(16)
              .fontColor(['#FFFFFF'])
            Text(this.isCriticalJobLocked() ? '正在安装运行环境...' : '选择 .ipsw 安装 / 重装完整环境')
              .fontSize(14.5)
              .fontWeight(FontWeight.Medium)
              .fontColor('#FFFFFF')
          }
        }
          .width('100%')
          .height(44)
          .borderRadius(12)
          .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
          .enabled(this.snapshot !== undefined && this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
          .onClick(() => this.onPickAndImportIpsw())
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(20)
    }
    .width('100%')
  }

  @Builder
  private envTab() {
    Column({ space: 16 }) {
      this.jailbreakCard()
      this.componentGridCard()
      this.ipswImportCard()
    }
    .width('100%')
  }

  @Builder
  private settingsTab() {
    if (this.snapshot) {
      Column({ space: 16 }) {
        // 1. Wireless debugging connection
        Column({ space: 6 }) {
          SectionHeader({ title: '无线调试连接' })

          Column({ space: 10 }) {
            Row({ space: 8 }) {
              TextInput({ placeholder: '127.0.0.1:端口', text: this.hdcAddrInput })
                .layoutWeight(1)
                .height(40)
                .fontSize(14)
                .fontColor($r('app.color.text_primary'))
                .placeholderColor($r('app.color.text_secondary'))
                .backgroundColor($r('app.color.inset_background'))
                .borderRadius(11)
                .onChange((val: string) => {
                  this.hdcAddrInput = val;
                })
              Button(this.connecting ? '连接中' : '重连')
                .height(40)
                .fontSize(13.5)
                .fontWeight(FontWeight.Medium)
                .borderRadius(11)
                .padding({ left: 16, right: 16 })
                .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
                .fontColor('#FFFFFF')
                .enabled(!this.connecting)
                .onClick(() => this.onConnectHdc())
            }
            .width('100%')

            Divider().color($r('app.color.border_subtle'))

            CheckItemRow({
              title: '当前设备',
              detail: `${this.snapshot.device.model || '未知设备'} · 可用空间 ${formatBytes(this.snapshot.device.freeBytes)}`,
              ok: this.snapshot.device.connected
            })
            Divider().color($r('app.color.border_subtle'))
            CheckItemRow({
              title: '设备标识 (UDID)',
              detail: this.snapshot.device.udid || '未获取',
              ok: this.snapshot.device.udid.length > 0
            })
          }
          .width('100%')
          .padding(16)
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(18)
          .border({ width: 0.5, color: $r('app.color.border_subtle') })
        }
        .width('100%')

        // 2. Developer signing
        Column({ space: 6 }) {
          SectionHeader({ title: '签名与开发者账号' })

          Column({ space: 10 }) {
            CheckItemRow({
              title: '签名证书',
              detail: this.snapshot.signingSummary,
              ok: this.snapshot.signingReady
            })
            if (this.snapshot.huaweiAuth.authenticated) {
              Divider().color($r('app.color.border_subtle'))
              CheckItemRow({
                title: '华为账号',
                detail: `${this.snapshot.huaweiAuth.userName}（${this.snapshot.huaweiAuth.realName ? '已实名 · 180 天' : '未实名 · 14 天'}）`,
                ok: true
              })
            }
            Button(this.snapshot.signingReady ? '刷新签名证书' : '登录华为账号')
              .width('100%')
              .height(40)
              .fontSize(14)
              .fontWeight(FontWeight.Medium)
              .borderRadius(11)
              .backgroundColor($r('app.color.inset_background'))
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
              .enabled(this.snapshot.device.connected && !this.snapshot.job.running)
              .onClick(() => this.onStartHuaweiSign())
          }
          .width('100%')
          .padding(16)
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(18)
          .border({ width: 0.5, color: $r('app.color.border_subtle') })
        }
        .width('100%')

        // 3. Diagnostics & About
        Column({ space: 6 }) {
          SectionHeader({ title: '诊断与关于' })

          Column({ space: 0 }) {
            Row() {
              Text('安装器版本')
                .fontSize(14)
                .fontColor($r('app.color.text_primary'))
              Blank()
              Text(this.installerVersionCode > 0
                ? `v${this.installerVersionName} (${this.installerVersionCode})`
                : `v${this.installerVersionName}`)
                .fontSize(13.5)
                .fontColor($r('app.color.text_secondary'))
            }
            .width('100%')
            .padding({ top: 12, bottom: 12 })

            Divider().color($r('app.color.border_subtle'))

            Row() {
              Text('运行环境 versionCode')
                .fontSize(14)
                .fontColor($r('app.color.text_primary'))
              Blank()
              Text(`设备 ${this.snapshot.device.versionCode || '-'} / 模板 ${this.snapshot.bundledVersionCode || '-'}`)
                .fontSize(13)
                .fontFamily('monospace')
                .fontColor($r('app.color.text_secondary'))
            }
            .width('100%')
            .padding({ top: 12, bottom: 12 })

            Divider().color($r('app.color.border_subtle'))

            Row() {
              Text('GitHub')
                .fontSize(14)
                .fontColor($r('app.color.text_primary'))
              Blank()
              Row({ space: 4 }) {
                Text(AUTHOR_GITHUB_HANDLE)
                  .fontSize(14)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.link_accent'))
                SymbolGlyph($r('sys.symbol.chevron_right'))
                  .fontSize(12)
                  .fontColor([$r('app.color.text_secondary')])
              }
            }
            .width('100%')
            .padding({ top: 12, bottom: 12 })
            .onClick(() => this.onOpenUrl(AUTHOR_GITHUB_URL))

            Divider().color($r('app.color.border_subtle'))

            Button() {
              Row({ space: 8 }) {
                if (this.exportingLogs) {
                  LoadingProgress()
                    .width(15)
                    .height(15)
                    .color($r('sys.color.ohos_id_color_emphasize'))
                } else {
                  SymbolGlyph($r('sys.symbol.share'))
                    .fontSize(15)
                    .fontColor([$r('sys.color.ohos_id_color_emphasize')])
                }
                Text(this.exportingLogs ? '正在采集诊断日志...' : '导出并分享最近诊断日志 (.log)')
                  .fontSize(14)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('sys.color.ohos_id_color_emphasize'))
              }
            }
              .width('100%')
              .height(40)
              .margin({ top: 12, bottom: 6 })
              .borderRadius(11)
              .backgroundColor($r('app.color.inset_background'))
              .enabled(!this.exportingLogs)
              .onClick(() => this.onExportAndShareLogs())
          }
          .width('100%')
          .padding({ left: 16, right: 16, top: 4, bottom: 10 })
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(18)
          .border({ width: 0.5, color: $r('app.color.border_subtle') })
        }
        .width('100%')

        // 4. Isolated Danger Zone
        Column({ space: 6 }) {
          SectionHeader({ title: '危险操作' })

          Column({ space: 10 }) {
            Text('清空 iOS 用户数据、已安装的用户应用、系统偏好与缓存（保留已导入的系统固件与共享缓存）。')
              .fontSize(12.5)
              .lineHeight(18)
              .fontColor($r('app.color.text_secondary'))
              .width('100%')

            Button() {
              Row({ space: 6 }) {
                SymbolGlyph($r('sys.symbol.arrow_counterclockwise'))
                  .fontSize(15)
                  .fontColor([$r('app.color.status_danger')])
                Text('恢复出厂设置')
                  .fontSize(14)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.status_danger'))
              }
            }
              .width('100%')
              .height(42)
              .borderRadius(12)
              .backgroundColor($r('app.color.danger_soft'))
              .enabled(this.snapshot.device.connected && !this.snapshot.job.running)
              .opacity((this.snapshot.device.connected && !this.snapshot.job.running) ? 1 : 0.45)
              .onClick(() => this.onConfirmFactoryReset())
          }
          .width('100%')
          .padding(16)
          .backgroundColor($r('app.color.card_background'))
          .borderRadius(18)
          .border({ width: 0.8, color: $r('app.color.danger_soft') })
        }
        .width('100%')
      }
      .width('100%')
    }
  }

  @Builder
  private bottomTabItem(idx: number, label: string, icon: Resource, activeIcon: Resource) {
    Column({ space: 2 }) {
      SymbolGlyph(this.activeTab === idx ? activeIcon : icon)
        .fontSize(this.activeTab === idx ? 23 : 21)
        .fontColor([this.activeTab === idx
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.text_secondary')])
        .renderingStrategy(SymbolRenderingStrategy.MULTIPLE_OPACITY)
        .translate({ y: this.activeTab === idx ? -2 : 0 })
        .animation({ curve: curves.springMotion(0.32, 0.85) })
      Text(label)
        .fontSize(10.5)
        .fontWeight(this.activeTab === idx ? FontWeight.Bold : FontWeight.Normal)
        .fontColor(this.activeTab === idx
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.text_secondary'))
      Column()
        .width(this.activeTab === idx ? 12 : 0)
        .height(2.5)
        .borderRadius(2)
        .backgroundColor(this.activeTab === idx
          ? $r('sys.color.ohos_id_color_emphasize')
          : Color.Transparent)
        .animation({ curve: curves.springMotion(0.32, 0.85) })
    }
    .layoutWeight(1)
    .height(60)
    .justifyContent(FlexAlign.Center)
    .alignItems(HorizontalAlign.Center)
    .onClick(() => {
      if (!this.isCriticalJobLocked()) {
        this.activeTab = idx;
      } else {
        this.showToast('当前环境安装进行中，请等待或取消');
      }
    })
  }

  private dailyTabTitle(): string {
    if (this.activeTab === 1) return '环境';
    if (this.activeTab === 2) return '设置';
    return '应用';
  }

  build() {
    Stack({ alignContent: Alignment.TopStart }) {
      // Layer 1: Full-bleed Scrollable Canvas (scrolls cleanly behind frosted top & bottom bars)
      Scroll() {
        Column({ space: 14 }) {
          if (this.isDailyMode()) {
            if (this.activeTab === 0) {
              this.appsTab()
            } else if (this.activeTab === 1) {
              this.envTab()
            } else {
              this.settingsTab()
            }
          } else {
            if (this.setupStep === 0) {
              this.wizardConnectStep()
            } else if (this.setupStep === 1) {
              this.wizardSignStep()
            } else {
              this.wizardFirmwareStep()
            }
          }
        }
        .width('100%')
        .padding({
          left: 16,
          right: 16,
          top: this.isDailyMode()
            ? Math.max(66, this.safeTop + 62)
            : Math.max(108, this.safeTop + 104),
          bottom: this.isDailyMode()
            ? Math.max(112, this.safeBottom + (this.shouldShowTaskDock() ? 164 : 100))
            : Math.max(40, this.safeBottom + (this.shouldShowTaskDock() ? 96 : 28))
        })
      }
      .width('100%')
      .height('100%')
      .scrollBar(BarState.Off)
      .align(Alignment.Top)
      .bindSheet(this.rootfsTreeSheetVisible, this.rootfsTreePickerSheet(), {
        height: SheetSize.LARGE,
        showClose: false,
        dragBar: true,
        blurStyle: BlurStyle.COMPONENT_ULTRA_THICK,
        onDisappear: () => {
          if (this.rootfsTreeSheetVisible) {
            this.onDismissRootfsTreePicker(true);
          }
        }
      })

      // Layer 2: HarmonyOS 6 Feathered Progressive-Blur Top Bar
      Stack({ alignContent: Alignment.TopStart }) {
        FeatheredHeaderBackdrop({
          backdropHeight: this.isDailyMode()
            ? Math.max(76, this.safeTop + 70)
            : Math.max(118, this.safeTop + 112)
        })

        Column({ space: 10 }) {
          Row({ space: 10 }) {
            Text(this.isDailyMode() ? this.dailyTabTitle() : '果易通安装器')
              .fontSize(26)
              .fontWeight(FontWeight.Bold)
              .fontColor($r('app.color.text_primary'))
            Blank()

            if (this.isDailyMode() && this.activeTab === 0) {
              Button({ type: ButtonType.Circle, stateEffect: true }) {
                SymbolGlyph($r('sys.symbol.plus'))
                  .fontSize(20)
                  .fontColor([$r('app.color.text_primary')])
              }
                .width(38)
                .height(38)
                .backgroundColor($r('app.color.inset_background'))
                .border({ width: 0.6, color: $r('app.color.glass_rim') })
                .enabled(this.snapshot !== undefined && this.snapshot.device.connected && this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.isNonIpaJobRunning())
                .onClick(() => this.onPickAndInstallIpa())
            }

            if (!this.isDailyMode()) {
              Row({ space: 4 }) {
                if (this.exportingLogs) {
                  LoadingProgress()
                    .width(12)
                    .height(12)
                    .color($r('app.color.text_secondary'))
                }
                Text(this.exportingLogs ? '采集中' : '日志')
                  .fontSize(12)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.text_secondary'))
              }
              .padding({ left: 12, right: 12, top: 7, bottom: 7 })
              .backgroundColor($r('app.color.inset_background'))
              .borderRadius(16)
              .border({ width: 0.6, color: $r('app.color.glass_rim') })
              .enabled(!this.exportingLogs)
              .onClick(() => this.onExportAndShareLogs())
            }

            Row({ space: 6 }) {
              Row()
                .width(7)
                .height(7)
                .borderRadius(4)
                .backgroundColor(this.isConnected() ? $r('app.color.status_success') : $r('app.color.status_warning'))
              Text(this.connecting
                ? '连接中'
                : (this.isConnected()
                  ? (this.snapshot?.device.model || '已连接')
                  : '未连接'))
                .fontSize(12)
                .fontWeight(FontWeight.Medium)
                .fontColor(this.isConnected() ? $r('app.color.status_success') : $r('app.color.status_warning'))
                .maxLines(1)
                .textOverflow({ overflow: TextOverflow.Ellipsis })
            }
            .padding({ left: 11, right: 11, top: 7, bottom: 7 })
            .backgroundColor($r('app.color.inset_background'))
            .borderRadius(16)
            .border({ width: 0.6, color: $r('app.color.glass_rim') })
            .onClick(() => {
              if (this.isDailyMode()) {
                this.activeTab = 2;
              } else {
                this.tryNavigateSetupStep(0);
              }
            })
          }
          .width('100%')
          .alignItems(VerticalAlign.Center)

          if (!this.isDailyMode()) {
            Row({ space: 8 }) {
              ForEach(['1 连接', '2 签名', '3 环境'], (label: string, idx: number) => {
                Text(label)
                  .fontSize(12.5)
                  .fontWeight(this.setupStep === idx ? FontWeight.Medium : FontWeight.Normal)
                  .fontColor(this.setupStep === idx
                    ? $r('sys.color.ohos_id_color_text_primary_contrary')
                    : $r('app.color.text_secondary'))
                  .textAlign(TextAlign.Center)
                  .layoutWeight(1)
                  .height(32)
                  .backgroundColor(this.setupStep === idx
                    ? $r('sys.color.ohos_id_color_emphasize')
                    : $r('app.color.inset_background'))
                  .borderRadius(16)
                  .onClick(() => this.tryNavigateSetupStep(idx))
              })
            }
            .width('100%')
          }
        }
        .width('100%')
        .padding({ left: 18, right: 18, top: Math.max(12, this.safeTop + 8), bottom: 12 })
      }
      .width('100%')
      .bindSheet(this.taskSheetVisible, this.taskDetailSheet(), {
        height: SheetSize.MEDIUM,
        showClose: false,
        dragBar: true,
        blurStyle: BlurStyle.COMPONENT_ULTRA_THICK,
        onDisappear: () => {
          this.taskSheetVisible = false;
        }
      })

      // Layer 3: HarmonyOS 6 Liquid Glass Floating Dock + Companion Circular Launch Button
      Column({ space: 10 }) {
        if (this.shouldShowTaskDock()) {
          this.globalTaskDock()
        }

        if (this.isDailyMode()) {
          Row({ space: 12 }) {
            // Floating Liquid Glass Tab Pill
            Row() {
              this.bottomTabItem(0, '应用', $r('sys.symbol.house'), $r('sys.symbol.house_fill'))
              this.bottomTabItem(1, '环境', $r('sys.symbol.square_grid_2x2'), $r('sys.symbol.square_grid_2x2'))
              this.bottomTabItem(2, '设置', $r('sys.symbol.gearshape'), $r('sys.symbol.gearshape_fill'))
            }
            .layoutWeight(1)
            .height(62)
            .padding({ left: 10, right: 10 })
            .borderRadius(31)
            .backgroundEffect({
              radius: 38,
              saturation: 1.3,
              brightness: 1.02,
              color: $r('app.color.float_bar_blur')
            })
            .border({ width: 0.75, color: $r('app.color.glass_rim') })
            .shadow({ radius: 18, offsetY: 6, color: $r('app.color.float_shadow') })

            // Companion Circular Floating Launch Button
            Row() {
              SymbolGlyph($r('sys.symbol.play_fill'))
                .fontSize(25)
                .fontColor([Color.White])
            }
            .width(62)
            .height(62)
            .borderRadius(31)
            .justifyContent(FlexAlign.Center)
            .alignItems(VerticalAlign.Center)
            .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
            .border({ width: 0.75, color: $r('app.color.glass_rim') })
            .shadow({ radius: 18, offsetY: 6, color: $r('app.color.accent_shadow') })
            .onClick(() => this.onOpenHarmonios())
          }
          .width('100%')
          .alignItems(VerticalAlign.Center)
        }
      }
      .width('100%')
      .padding({
        left: 16,
        right: 16,
        bottom: Math.max(14, this.safeBottom + 6)
      })
      .position({ bottom: 0 })
    }
    .width('100%')
    .height('100%')
    .backgroundColor($r('app.color.page_background'))
    .bindSheet(this.authSheetVisible, this.huaweiAuthSheet(), {
      height: SheetSize.LARGE,
      showClose: false,
      onDisappear: () => {
        if (this.authSheetVisible) {
          cancelHuaweiSign();
          this.authSheetVisible = false;
          this.authUrl = '';
        }
      }
    })
  }
}
