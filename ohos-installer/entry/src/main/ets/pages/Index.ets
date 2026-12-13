import { bundleManager, common, Want } from '@kit.AbilityKit';
import { fileIo as fs, picker } from '@kit.CoreFileKit';
import { pasteboard } from '@kit.BasicServicesKit';
import { webview } from '@kit.ArkWeb';
import { hilog } from '@kit.PerformanceAnalysisKit';
import {
  cancelHuaweiSign,
  connectHdc,
  ensureTemplatesExtracted,
  formatBytes,
  getSnapshot,
  getSnapshotRaw,
  initEngine,
  InstalledGuestItem,
  InstallerSnapshot,
  launchApp,
  parseSnapshot,
  RECOMMENDED_IPSW_FILENAME,
  RECOMMENDED_IPSW_TITLE,
  RECOMMENDED_IPSW_URL,
  startHuaweiSign,
  startImportIpsw,
  startInstallEnv,
  startInstallIpa,
  startExtractSystemApps,
  startInstallSystemApps,
  startPrepareSimulator,
  startUpdateRuntime,
  SystemAppEntry,
  uninstallApp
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

@Component
struct CheckItemRow {
  @Prop title: string = '';
  @Prop detail: string = '';
  @Prop ok: boolean = false;

  build() {
    Row({ space: 12 }) {
      SymbolGlyph(this.ok ? $r('sys.symbol.checkmark_circle_fill') : $r('sys.symbol.exclamationmark_circle'))
        .fontSize(20)
        .fontColor([this.ok ? $r('app.color.status_success') : $r('app.color.status_warning')])
      Column({ space: 3 }) {
        Text(this.title)
          .fontSize(15)
          .fontWeight(FontWeight.Medium)
          .fontColor($r('app.color.text_primary'))
        Text(this.detail)
          .fontSize(12)
          .fontColor($r('app.color.text_secondary'))
          .maxLines(2)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
      }
      .alignItems(HorizontalAlign.Start)
      .layoutWeight(1)
    }
    .width('100%')
    .padding({ top: 6, bottom: 6 })
  }
}

@Entry
@Component
struct Index {
  @StorageLink('safeTop') safeTop: number = 0;
  @StorageLink('safeBottom') safeBottom: number = 0;
  @StorageLink('incomingPkgSeq') @Watch('onIncomingPkgChanged') incomingPkgSeq: number = 0;

  @State step: number = 0;
  @State snapshot?: InstallerSnapshot = undefined;
  @State hdcAddrInput: string = '127.0.0.1:';
  @State connecting: boolean = false;
  @State statusMessage: string = '正在初始化...';
  @State authSheetVisible: boolean = false;
  @State authUrl: string = '';
  @State aboutSheetVisible: boolean = false;
  @State systemAppsSheetVisible: boolean = false;
  @State selectedSysAppIds: string[] = [];
  @State forceReinstallSysApps: boolean = false;
  @State showJobLogs: boolean = false;
  @State showSystemApps: boolean = true;
  @State installerVersionName: string = '1.0.0';
  @State installerVersionCode: number = 0;
  @State installQueue: QueuedInstallItem[] = [];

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

  aboutToAppear(): void {
    this.pageVisible = true;
    this.bootstrap();
  }

  onPageShow(): void {
    this.pageVisible = true;
    if (this.engineReady) {
      this.refreshSnapshotNow();
    }
  }

  onPageHide(): void {
    this.pageVisible = false;
    this.stopPolling();
  }

  aboutToDisappear(): void {
    this.pageVisible = false;
    this.stopPolling();
    this.closeActiveIpswFd();
  }

  private closeActiveIpswFd(): void {
    if (this.activeIpswFile) {
      try {
        fs.closeSync(this.activeIpswFile);
      } catch (_) {}
      this.activeIpswFile = undefined;
    }
  }

  private recommendedStep(snap: InstallerSnapshot): number {
    if (!snap.device.connected) {
      return 0;
    }
    if (!snap.signingReady) {
      return 1;
    }
    if (!snap.device.hasLauncher || !snap.device.hasRuntime || !snap.device.hasIoscache || !snap.ioscacheSoReady) {
      return 2;
    }
    return 3;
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
      if (snap.device.addr && snap.device.addr.length > 0) {
        this.hdcAddrInput = snap.device.addr;
      }
      this.statusMessage = '已就绪';
      // Returning user with signing + sysroot already prepared: land on step 4 immediately
      // while auto-reconnecting wireless debugging in the background.
      if (snap.signingReady && snap.ioscacheSoReady && snap.device.addr && snap.device.addr.length > 0) {
        this.step = 3;
      }
      this.scheduleNextPoll();

      if (snap.device.addr && snap.device.addr.length > 0 && !snap.device.connected) {
        this.connecting = true;
        try {
          await connectHdc(snap.device.addr);
          const updated = await this.refreshSnapshotNow();
          if (updated) {
            this.step = this.recommendedStep(updated);
          }
        } catch (_) {
          // Port may have changed after reboot; guide user to step 1 to update port.
          await this.refreshSnapshotNow();
          this.step = 0;
        } finally {
          this.connecting = false;
        }
      }

      // Process any file received via Open-With or System Share during cold start
      await this.consumePendingIncomingPackage();
    } catch (err) {
      this.statusMessage = `初始化失败: ${String(err)}`;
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
    if (seq === 0 || seq === this.handledIncomingSeq || (pkgPath.length === 0 && cliAction !== 'updateRuntime' && cliAction !== 'installEnv' && cliAction !== 'prepareSimulator')) {
      return;
    }
    this.handledIncomingSeq = seq;
    AppStorage.setOrCreate('incomingPkgPath', '');
    AppStorage.setOrCreate('incomingCliJobId', '');
    AppStorage.setOrCreate('incomingCliAction', '');
    AppStorage.setOrCreate('incomingPkgLaunch', false);
    AppStorage.setOrCreate('incomingUninstallAppName', '');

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
      this.step = 0;
      const msg = '已收到任务，请先连接本机无线调试';
      this.writeCliPreconditionError(cliJobId, cliAction, msg);
      this.showToast(msg);
      return;
    }
    if (cliAction === 'uninstall') {
      this.step = 3;
      const label = uninstallAppName.length > 0 ? uninstallAppName : pkgPath;
      try {
        await uninstallApp(pkgPath);
        await this.refreshSnapshotNow();
        this.showToast(`已卸载 ${label}`);
      } catch (err) {
        const msg = `卸载失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'uninstall', msg);
        this.showToast(msg);
      }
      return;
    }
    if (!snap.signingReady) {
      this.step = 1;
      const msg = '已收到任务，请先登录华为开发者账号';
      this.writeCliPreconditionError(cliJobId, cliAction, msg);
      this.showToast(msg);
      return;
    }
    if (snap.job.running) {
      this.step = 3;
      const msg = '当前有任务正在执行，请稍后再试';
      this.writeCliPreconditionError(cliJobId, cliAction, msg);
      this.showToast(msg);
      return;
    }

    if (cliAction === 'updateRuntime') {
      this.step = 3;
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

    if (cliAction === 'importIpsw') {
      this.step = 2;
      try {
        this.stageCliJobId(cliJobId);
        startImportIpsw(pkgPath);
        await this.refreshSnapshotNow();
        this.showToast('正在解析 IPSW 并重建系统缓存与数据包...');
      } catch (err) {
        const msg = `导入 IPSW 失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'ipsw-env', msg);
        this.showToast(msg);
      }
      return;
    }

    if (cliAction === 'installEnv') {
      this.step = 2;
      try {
        this.stageCliJobId(cliJobId);
        startInstallEnv();
        await this.refreshSnapshotNow();
        this.showToast('正在重新安装运行环境与系统资源...');
      } catch (err) {
        const msg = `安装运行环境失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'install-env', msg);
        this.showToast(msg);
      }
      return;
    }

    if (cliAction === 'prepareSimulator') {
      this.step = 3;
      try {
        this.stageCliJobId(cliJobId);
        startPrepareSimulator(pkgPath, autoLaunch);
        await this.refreshSnapshotNow();
        this.showToast('正在准备完整 iOS 27 模拟器系统 (SpringBoard)...');
      } catch (err) {
        const msg = `准备完整模拟器失败: ${String(err)}`;
        this.writeCliPreconditionError(cliJobId, 'prepare-simulator', msg);
        this.showToast(msg);
      }
      return;
    }

    if (!snap.ioscacheSoReady) {
      this.step = 2;
      const msg = '已收到安装包，请先导入 iOS 固件并安装运行环境';
      this.writeCliPreconditionError(cliJobId, 'install-ipa', msg);
      this.showToast(msg);
      return;
    }

    this.step = 3;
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
    if (snap.pendingAuthUrl && snap.pendingAuthUrl.length > 0 && snap.pendingAuthUrl !== this.authUrl) {
      this.authUrl = snap.pendingAuthUrl;
      this.authSheetVisible = true;
    } else if (!snap.pendingAuthUrl && this.authSheetVisible) {
      this.authSheetVisible = false;
      this.authUrl = '';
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
    this.statusMessage = `正在连接 ${addr}...`;
    try {
      const dev = await connectHdc(addr);
      const updated = await this.refreshSnapshotNow();
      this.statusMessage = `已连接 ${dev.model} (${dev.addr})`;
      this.showToast(`连接成功: ${dev.model}`);
      if (updated) {
        const next = this.recommendedStep(updated);
        if (next > this.step) {
          this.step = next;
        }
      }
    } catch (err) {
      this.statusMessage = String(err);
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
      // Open read-only FD and pass /proc/self/fd/<fd> directly to pure-Rust importer (zero 8GB copy!)
      const opened = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      this.activeIpswFile = opened;
      const fdPath = `/proc/self/fd/${opened.fd}`;
      startImportIpsw(fdPath);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`导入 IPSW 失败: ${String(err)}`);
    }
  }

  private async onInstallEnvOnly(): Promise<void> {
    try {
      startInstallEnv();
      await this.refreshSnapshotNow();
    } catch (err) {
      this.showToast(String(err));
    }
  }

  private async onUpdateRuntime(): Promise<void> {
    try {
      startUpdateRuntime();
      await this.refreshSnapshotNow();
    } catch (err) {
      this.showToast(String(err));
    }
  }

  private openSystemAppsSheet(): void {
    const list = this.snapshot?.systemApps ?? [];
    const preselected: string[] = [];
    for (let i = 0; i < list.length; i++) {
      const item = list[i];
      if (item.available && item.recommended && !item.installed) {
        preselected.push(item.id);
      }
    }
    if (preselected.length === 0) {
      for (let i = 0; i < list.length; i++) {
        if (list[i].available && list[i].id === 'ios_home') {
          preselected.push('ios_home');
          break;
        }
      }
    }
    this.selectedSysAppIds = preselected;
    this.forceReinstallSysApps = false;
    this.systemAppsSheetVisible = true;
  }

  private toggleSysAppSelection(id: string): void {
    const idx = this.selectedSysAppIds.indexOf(id);
    if (idx >= 0) {
      this.selectedSysAppIds = this.selectedSysAppIds.filter((v: string) => v !== id);
    } else {
      this.selectedSysAppIds = [...this.selectedSysAppIds, id];
    }
  }

  private selectSysAppsPreset(preset: 'recommended' | 'uninstalled' | 'all' | 'none'): void {
    if (preset === 'none') {
      this.selectedSysAppIds = [];
      return;
    }
    const list = this.snapshot?.systemApps ?? [];
    const next: string[] = [];
    for (let i = 0; i < list.length; i++) {
      const item = list[i];
      if (!item.available) continue;
      if (preset === 'all') {
        next.push(item.id);
      } else if (preset === 'uninstalled' && !item.installed) {
        next.push(item.id);
      } else if (preset === 'recommended' && item.recommended) {
        next.push(item.id);
      }
    }
    this.selectedSysAppIds = next;
  }

  private async onInstallSelectedSystemApps(): Promise<void> {
    if (this.selectedSysAppIds.length === 0) {
      this.showToast('请至少选择一个要安装的应用');
      return;
    }
    try {
      const csv = this.selectedSysAppIds.join(',');
      const launchHome = this.selectedSysAppIds.indexOf('ios_home') >= 0;
      this.systemAppsSheetVisible = false;
      startInstallSystemApps(csv, this.forceReinstallSysApps, launchHome);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.showToast(String(err));
    }
  }

  private async onPickIpswForSystemApps(): Promise<void> {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const docPicker = new picker.DocumentViewPicker(context);
      const opts = new picker.DocumentSelectOptions();
      opts.maxSelectNumber = 1;
      opts.fileSuffixFilters = ['iOS Firmware|.ipsw'];
      const uris = await docPicker.select(opts);
      if (uris.length === 0) {
        return;
      }
      this.closeActiveIpswFd();
      const opened = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      this.activeIpswFile = opened;
      const fdPath = `/proc/self/fd/${opened.fd}`;
      this.systemAppsSheetVisible = false;
      startExtractSystemApps(fdPath);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`提取系统应用失败: ${String(err)}`);
    }
  }

  private async onPickIpswForSimulator(): Promise<void> {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const docPicker = new picker.DocumentViewPicker(context);
      const opts = new picker.DocumentSelectOptions();
      opts.maxSelectNumber = 1;
      opts.fileSuffixFilters = ['iOS Firmware|.ipsw'];
      const uris = await docPicker.select(opts);
      if (uris.length === 0) {
        return;
      }
      this.closeActiveIpswFd();
      const opened = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      this.activeIpswFile = opened;
      const fdPath = `/proc/self/fd/${opened.fd}`;
      startPrepareSimulator(fdPath, true);
      await this.refreshSnapshotNow();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`准备完整 iOS 模拟器失败: ${String(err)}`);
    }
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
        fs.unlinkSync(path);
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
      const lowerUri = nextItem.sourceUri.toLowerCase();
      const ext = lowerUri.endsWith('.deb') ? '.deb' : (lowerUri.endsWith('.tipa') ? '.tipa' : '.ipa');
      localPkg = `${workDir}/queue_${nextItem.id}${ext}`;
      const src = fs.openSync(nextItem.sourceUri, fs.OpenMode.READ_ONLY);
      try {
        await fs.copyFile(src.fd, localPkg);
      } finally {
        fs.closeSync(src);
      }
      this.updateQueueItem(nextItem.id, 'installing', '', localPkg);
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
      options.fileSuffixFilters = ['iOS 安装包|.ipa,.tipa,.deb'];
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
      await launchApp(app.moduleName, app.abilityName);
    } catch (err) {
      this.showToast(`启动失败: ${String(err)}`);
    }
  }

  private onConfirmUninstallGuest(app: InstalledGuestItem): void {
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
      await uninstallApp(app.moduleName);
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

  private async onOpenSimulator(): Promise<void> {
    try {
      await launchApp('harmonios', 'HarmoniosSimulatorAbility');
    } catch (err) {
      this.showToast(`启动 iOS 模拟器失败: ${String(err)}`);
    }
  }

  @Builder
  private aboutSheet() {
    Column({ space: 16 }) {
      Row() {
        Text('关于果易通安装器')
          .fontSize(18)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
        Blank()
      }
      .width('100%')

      Column() {
        Row() {
          Text('安装器版本')
            .fontSize(14)
            .fontColor($r('app.color.text_primary'))
          Blank()
          Text(this.installerVersionCode > 0
            ? `v${this.installerVersionName} (${this.installerVersionCode})`
            : `v${this.installerVersionName}`)
            .fontSize(14)
            .fontColor($r('app.color.text_secondary'))
        }
        .width('100%')
        .padding({ top: 12, bottom: 12 })

        Divider().color($r('app.color.border_subtle'))

        Row() {
          Text('内置运行环境 versionCode')
            .fontSize(14)
            .fontColor($r('app.color.text_primary'))
          Blank()
          Text(this.snapshot && this.snapshot.bundledVersionCode > 0 ? `${this.snapshot.bundledVersionCode}` : '-')
            .fontSize(14)
            .fontFamily('monospace')
            .fontColor($r('app.color.text_secondary'))
        }
        .width('100%')
        .padding({ top: 12, bottom: 12 })

        Divider().color($r('app.color.border_subtle'))

        Row() {
          Text('设备已装 versionCode')
            .fontSize(14)
            .fontColor($r('app.color.text_primary'))
          Blank()
          Text(this.snapshot && this.snapshot.device.versionCode > 0 ? `${this.snapshot.device.versionCode}` : '未安装')
            .fontSize(14)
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
      }
      .width('100%')
      .padding({ left: 16, right: 16, top: 4, bottom: 4 })
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })
    }
    .width('100%')
    .padding({ left: 20, right: 20, top: 16, bottom: Math.max(24, this.safeBottom + 16) })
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

  private jobMatchesCurrentStep(): boolean {
    if (!this.snapshot) {
      return false;
    }
    const kind = this.snapshot.job.kind;
    if (this.snapshot.job.running) {
      return true;
    }
    if (!this.snapshot.job.done) {
      return false;
    }
    if (this.step === 1) {
      return kind === 'huawei-sign';
    }
    if (this.step === 2) {
      return kind === 'ipsw-env' || kind === 'install-env' || kind === 'update-runtime';
    }
    if (this.step === 3) {
      return kind === 'install-ipa' || kind === 'update-runtime' ||
        kind === 'install-sysapps' || kind === 'extract-sysapps';
    }
    return false;
  }

  private queueStatusLabel(item: QueuedInstallItem): string {
    if (item.status === 'copying') {
      return '正在读取安装包...';
    }
    if (item.status === 'installing') {
      return '正在转换并安装...';
    }
    if (item.status === 'done') {
      return '已完成';
    }
    if (item.status === 'failed') {
      return item.error.length > 0 ? `失败：${item.error}` : '安装失败';
    }
    return '排队等待中';
  }

  private queueDoneCount(): number {
    return this.installQueue.filter((item: QueuedInstallItem) =>
      item.status === 'done' || item.status === 'failed').length;
  }

  @Builder
  private installQueueCard() {
    if (this.installQueue.length > 1) {
      Column({ space: 10 }) {
        Row({ space: 8 }) {
          Text(`安装队列 (${this.queueDoneCount()}/${this.installQueue.length})`)
            .fontSize(14)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_primary'))
          Blank()
          if (this.hasPendingInstallQueue() || !this.hasActiveInstallQueue()) {
            Text(this.hasActiveInstallQueue() ? '清空待装' : '清空')
              .fontSize(12)
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
              .onClick(() => this.onClearInstallQueue())
          }
        }
        .width('100%')

        Column({ space: 6 }) {
          ForEach(this.installQueue, (item: QueuedInstallItem) => {
            Row({ space: 10 }) {
              if (item.status === 'copying' || item.status === 'installing') {
                LoadingProgress()
                  .width(16)
                  .height(16)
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
                  .fontSize(13.5)
                  .fontWeight(item.status === 'installing' || item.status === 'copying'
                    ? FontWeight.Medium : FontWeight.Regular)
                  .fontColor($r('app.color.text_primary'))
                  .maxLines(1)
                  .textOverflow({ overflow: TextOverflow.Ellipsis })
                Text(this.queueStatusLabel(item))
                  .fontSize(11.5)
                  .fontColor(item.status === 'failed'
                    ? $r('app.color.status_danger')
                    : (item.status === 'installing' || item.status === 'copying'
                      ? $r('sys.color.ohos_id_color_emphasize')
                      : $r('app.color.text_secondary')))
                  .maxLines(1)
                  .textOverflow({ overflow: TextOverflow.Ellipsis })
              }
              .alignItems(HorizontalAlign.Start)
              .layoutWeight(1)

              if (item.status === 'pending') {
                Text('移除')
                  .fontSize(12)
                  .fontColor($r('app.color.text_secondary'))
                  .padding({ left: 6, right: 2, top: 4, bottom: 4 })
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
      .padding(14)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })
    }
  }

  @Builder
  private jobProgressCard() {
    if (this.snapshot && this.jobMatchesCurrentStep()) {
      Column({ space: 10 }) {
        Row({ space: 8 }) {
          Text(this.snapshot.job.running ? '正在处理' : (this.snapshot.job.ok ? '已完成' : '执行失败'))
            .fontSize(14)
            .fontWeight(FontWeight.Medium)
            .fontColor(this.snapshot.job.running
              ? $r('sys.color.ohos_id_color_emphasize')
              : (this.snapshot.job.ok ? $r('app.color.status_success') : $r('app.color.status_danger')))
          Blank()
          Text(`${this.snapshot.job.progress}%`)
            .fontSize(13)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_secondary'))
          if (this.snapshot.job.logs.length > 0) {
            Text(this.showJobLogs || (!this.snapshot.job.running && !this.snapshot.job.ok) ? '收起日志' : '查看日志')
              .fontSize(12)
              .fontColor($r('sys.color.ohos_id_color_emphasize'))
              .onClick(() => {
                this.showJobLogs = !this.showJobLogs;
              })
          }
        }
        .width('100%')

        Progress({ value: this.snapshot.job.progress, total: 100, type: ProgressType.Linear })
          .width('100%')
          .color(this.snapshot.job.ok || this.snapshot.job.running
            ? $r('sys.color.ohos_id_color_emphasize')
            : $r('app.color.status_danger'))

        Text(this.snapshot.job.stage)
          .fontSize(12.5)
          .lineHeight(18)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')

        if (this.snapshot.job.logs.length > 0 && (this.showJobLogs || (!this.snapshot.job.running && !this.snapshot.job.ok))) {
          Scroll() {
            Column({ space: 2 }) {
              ForEach(this.snapshot.job.logs.slice(-15), (line: string) => {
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
          .height(104)
          .backgroundColor($r('app.color.log_background'))
          .borderRadius(10)
        }
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })
    }
  }

  @Builder
  private step1WirelessHdc() {
    Column({ space: 14 }) {
      Column({ space: 6 }) {
        Text('连接无线调试')
          .fontSize(24)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
          .width('100%')
        Text('在「设置 → 系统 → 开发者选项 → 无线调试」打开开关，填入端口后点击连接。首次连接请在弹窗选择「始终信任」。')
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
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      if (this.snapshot) {
        Column({ space: 6 }) {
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
            title: '运行环境组件',
            detail: this.snapshot.templatesReady ? '已就绪' : '缺少部分组件',
            ok: this.snapshot.templatesReady
          })
        }
        .width('100%')
        .padding(16)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(16)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
  }

  @Builder
  private step2Signing() {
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
        .borderRadius(16)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
  }

  @Builder
  private step3ImportIpsw() {
    Column({ space: 14 }) {
      Column({ space: 6 }) {
        Text('导入 iOS 固件')
          .fontSize(24)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
          .width('100%')
        Text('选择下载好的 iOS 固件 (.ipsw)，自动提取系统组件并安装果易通运行环境。')
          .fontSize(13)
          .lineHeight(20)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')
      }
      .width('100%')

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
                .fontSize(14)
                .fontColor($r('app.color.text_primary'))
            }
          }
            .layoutWeight(1)
            .height(40)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .onClick(() => this.onOpenIpswDownload())
          Button() {
            Row({ space: 6 }) {
              SymbolGlyph($r('sys.symbol.link'))
                .fontSize(15)
                .fontColor([$r('app.color.text_primary')])
              Text('复制链接')
                .fontSize(14)
                .fontColor($r('app.color.text_primary'))
            }
          }
            .layoutWeight(1)
            .height(40)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .onClick(() => this.onCopyIpswUrl())
        }
        .width('100%')

        Button() {
          Row({ space: 7 }) {
            SymbolGlyph($r('sys.symbol.folder_fill'))
              .fontSize(16)
              .fontColor(['#FFFFFF'])
            Text('选择 .ipsw 文件')
              .fontSize(15)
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
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      if (this.snapshot) {
        Column({ space: 8 }) {
          CheckItemRow({
            title: '果易通',
            detail: this.snapshot.device.hasLauncher
              ? `已安装 · versionCode ${this.snapshot.device.versionCode}`
              : '未安装',
            ok: this.snapshot.device.hasLauncher
          })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({
            title: '运行环境',
            detail: this.snapshot.device.hasRuntime
              ? `已安装 · versionCode ${this.snapshot.device.versionCode}`
              : '未安装',
            ok: this.snapshot.device.hasRuntime
          })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({
            title: '系统缓存',
            detail: this.snapshot.device.hasIoscache
              ? `已安装 · versionCode ${this.snapshot.device.versionCode}`
              : '未安装',
            ok: this.snapshot.device.hasIoscache
          })
          if (this.snapshot.bundledVersionCode > 0) {
            Divider().color($r('app.color.border_subtle'))
            Row() {
              Text('内置模板 versionCode')
                .fontSize(12.5)
                .fontColor($r('app.color.text_secondary'))
              Blank()
              Text(`${this.snapshot.bundledVersionCode}`)
                .fontSize(12.5)
                .fontFamily('monospace')
                .fontColor($r('app.color.text_primary'))
            }
            .width('100%')
            .padding({ top: 4, bottom: 2 })
          }

          if (this.snapshot.ioscacheSoReady) {
            Button('重新安装运行环境')
              .width('100%')
              .height(40)
              .borderRadius(12)
              .margin({ top: 6 })
              .backgroundColor($r('app.color.inset_background'))
              .fontColor($r('app.color.text_primary'))
              .enabled(this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
              .onClick(() => this.onInstallEnvOnly())
          }
        }
        .width('100%')
        .padding(16)
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(16)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
  }

  private isSystemApp(app: InstalledGuestItem): boolean {
    const bid = (app.bundleId || '').toLowerCase();
    return bid.startsWith('com.apple.') || bid === 'fun.oboard.harmonios.home';
  }

  private userInstalledApps(): InstalledGuestItem[] {
    const all = this.snapshot?.device.installedApps ?? [];
    return all
      .filter((app: InstalledGuestItem) => !this.isSystemApp(app))
      .sort((a: InstalledGuestItem, b: InstalledGuestItem) => a.name.localeCompare(b.name));
  }

  private systemInstalledApps(): InstalledGuestItem[] {
    const all = this.snapshot?.device.installedApps ?? [];
    return all
      .filter((app: InstalledGuestItem) => this.isSystemApp(app))
      .sort((a: InstalledGuestItem, b: InstalledGuestItem) => a.name.localeCompare(b.name));
  }

  private appInitial(name: string): string {
    const trimmed = (name || '').trim();
    return trimmed.length > 0 ? trimmed.substring(0, 1).toUpperCase() : '?';
  }

  @Builder
  private installedAppRow(app: InstalledGuestItem) {
    Row({ space: 12 }) {
      if (app.iconPath && app.iconPath.length > 0) {
        Image(`file://${app.iconPath}`)
          .width(40)
          .height(40)
          .borderRadius(10)
          .objectFit(ImageFit.Cover)
          .backgroundColor($r('app.color.inset_background'))
      } else {
        Column() {
          Text(this.appInitial(app.name))
            .fontSize(17)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('sys.color.ohos_id_color_emphasize'))
        }
        .width(40)
        .height(40)
        .borderRadius(10)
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

      Button() {
        SymbolGlyph($r('sys.symbol.trash'))
          .fontSize(14)
          .fontColor([$r('app.color.status_danger')])
      }
        .width(30)
        .height(30)
        .borderRadius(15)
        .backgroundColor($r('app.color.danger_soft'))
        .onClick(() => this.onConfirmUninstallGuest(app))

      Button('打开')
        .fontSize(12.5)
        .height(30)
        .padding({ left: 13, right: 13 })
        .borderRadius(15)
        .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
        .onClick(() => this.onLaunchGuest(app))
    }
    .width('100%')
    .padding({ top: 10, bottom: 10 })
  }

  @Builder
  private step4InstallIpa() {
    Column({ space: 12 }) {
      if (this.snapshot && this.snapshot.runtimeUpdateAvailable) {
        Column({ space: 10 }) {
          Row({ space: 8 }) {
            SymbolGlyph($r('sys.symbol.arrow_up_circle_fill'))
              .fontSize(17)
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
          .alignItems(VerticalAlign.Center)

          Button('更新果易通与运行环境')
            .width('100%')
            .height(38)
            .fontSize(14)
            .borderRadius(10)
            .backgroundColor($r('app.color.update_button_bg'))
            .fontColor('#FFFFFF')
            .enabled(this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
            .onClick(() => this.onUpdateRuntime())
        }
        .width('100%')
        .padding(14)
        .backgroundColor($r('app.color.update_card_bg'))
        .borderRadius(16)
        .border({ width: 1, color: $r('app.color.update_card_border') })
      }

      // Primary action card: single prominent blue CTA + compact quick-launch row
      Column({ space: 10 }) {
        Button() {
          Row({ space: 8 }) {
            SymbolGlyph(this.hasActiveInstallQueue() ? $r('sys.symbol.plus') : $r('sys.symbol.folder_fill'))
              .fontSize(17)
              .fontColor(['#FFFFFF'])
            Text(this.hasActiveInstallQueue() ? '继续添加安装包' : '选择安装包')
              .fontSize(15.5)
              .fontWeight(FontWeight.Medium)
              .fontColor('#FFFFFF')
          }
        }
          .width('100%')
          .height(46)
          .borderRadius(12)
          .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
          .enabled(this.snapshot !== undefined && this.snapshot.device.connected && this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.isNonIpaJobRunning())
          .onClick(() => this.onPickAndInstallIpa())

        Row({ space: 10 }) {
          if (this.snapshot && this.snapshot.device.hasLauncher) {
            Button() {
              Row({ space: 6 }) {
                SymbolGlyph($r('sys.symbol.play_circle'))
                  .fontSize(15)
                  .fontColor([$r('app.color.text_primary')])
                Text('打开果易通')
                  .fontSize(13.5)
                  .fontColor($r('app.color.text_primary'))
              }
            }
              .layoutWeight(1)
              .height(38)
              .borderRadius(10)
              .backgroundColor($r('app.color.inset_background'))
              .onClick(() => this.onOpenHarmonios())
          }

          if (this.snapshot && this.snapshot.device.hasIossystm) {
            Button() {
              Row({ space: 6 }) {
                SymbolGlyph($r('sys.symbol.square_grid_2x2'))
                  .fontSize(15)
                  .fontColor([$r('app.color.text_primary')])
                Text('进入 iOS 模拟器')
                  .fontSize(13.5)
                  .fontColor($r('app.color.text_primary'))
              }
            }
              .layoutWeight(1)
              .height(38)
              .borderRadius(10)
              .backgroundColor($r('app.color.inset_background'))
              .onClick(() => this.onOpenSimulator())
          } else {
            Button() {
              Row({ space: 6 }) {
                SymbolGlyph($r('sys.symbol.square_grid_2x2'))
                  .fontSize(15)
                  .fontColor([$r('sys.color.ohos_id_color_emphasize')])
                Text('部署完整模拟器')
                  .fontSize(13.5)
                  .fontColor($r('sys.color.ohos_id_color_emphasize'))
              }
            }
              .layoutWeight(1)
              .height(38)
              .borderRadius(10)
              .backgroundColor($r('app.color.inset_background'))
              .enabled(this.snapshot !== undefined && this.snapshot.device.connected &&
                this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.snapshot.job.running)
              .onClick(() => this.onPickIpswForSimulator())
          }
        }
        .width('100%')
      }
      .width('100%')
      .padding(14)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      // Compact Settings-style entries with icon badges
      Column() {
        Row({ space: 12 }) {
          Column() {
            SymbolGlyph($r('sys.symbol.square_grid_2x2'))
              .fontSize(16)
              .fontColor([$r('sys.color.ohos_id_color_emphasize')])
          }
          .width(30)
          .height(30)
          .borderRadius(8)
          .justifyContent(FlexAlign.Center)
          .alignItems(HorizontalAlign.Center)
          .backgroundColor($r('app.color.inset_background'))

          Text('iOS 系统应用')
            .fontSize(14.5)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_primary'))
            .layoutWeight(1)
          Text(this.snapshot && this.snapshot.systemAppsReadyCount > 0
            ? `已就绪 ${this.snapshot.systemAppsReadyCount} 个`
            : '管理 / 提取')
            .fontSize(12.5)
            .fontColor($r('app.color.text_secondary'))
          SymbolGlyph($r('sys.symbol.chevron_right'))
            .fontSize(13)
            .fontColor([$r('app.color.text_secondary')])
        }
        .width('100%')
        .padding({ top: 11, bottom: 11 })
        .enabled(this.snapshot !== undefined && this.snapshot.device.connected &&
          this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.snapshot.job.running)
        .opacity(this.snapshot !== undefined && this.snapshot.device.connected &&
          this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.snapshot.job.running ? 1 : 0.45)
        .onClick(() => this.openSystemAppsSheet())

        if (this.snapshot && this.snapshot.device.hasIossystm) {
          Divider().color($r('app.color.border_subtle'))
          Row({ space: 12 }) {
            Column() {
              SymbolGlyph($r('sys.symbol.house_fill'))
                .fontSize(16)
                .fontColor([$r('app.color.status_success')])
            }
            .width(30)
            .height(30)
            .borderRadius(8)
            .justifyContent(FlexAlign.Center)
            .alignItems(HorizontalAlign.Center)
            .backgroundColor($r('app.color.inset_background'))

            Column({ space: 1 }) {
              Text('iOS 27 完整模拟器系统 (SpringBoard)')
                .fontSize(14.5)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_primary'))
              Text('已安装（launchd + backboardd + SpringBoard）')
                .fontSize(11.5)
                .fontColor($r('app.color.status_success'))
            }
            .alignItems(HorizontalAlign.Start)
            .layoutWeight(1)

            Button() {
              Row({ space: 4 }) {
                SymbolGlyph($r('sys.symbol.arrow_up_circle_fill'))
                  .fontSize(13)
                  .fontColor([$r('app.color.text_primary')])
                Text('重建')
                  .fontSize(12)
                  .fontColor($r('app.color.text_primary'))
              }
            }
              .height(28)
              .padding({ left: 10, right: 11 })
              .borderRadius(14)
              .backgroundColor($r('app.color.inset_background'))
              .enabled(this.snapshot !== undefined && this.snapshot.device.connected &&
                this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.snapshot.job.running)
              .onClick(() => this.onPickIpswForSimulator())
          }
          .width('100%')
          .padding({ top: 10, bottom: 10 })
        }
      }
      .width('100%')
      .padding({ left: 14, right: 14 })
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(16)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })
      .bindSheet(this.systemAppsSheetVisible, this.systemAppsSheet(), {
        height: SheetSize.LARGE,
        dragBar: true,
        showClose: false,
        backgroundColor: $r('app.color.page_background'),
        onDisappear: () => {
          this.systemAppsSheetVisible = false;
        }
      })

      this.installQueueCard()

      this.jobProgressCard()

      if (this.snapshot) {
        Column({ space: 12 }) {
          if (this.snapshot.device.installedApps.length === 0) {
            Row() {
              Text('已安装应用')
                .fontSize(12.5)
                .fontWeight(FontWeight.Medium)
                .fontColor($r('app.color.text_secondary'))
              Blank()
              if (this.snapshot.device.versionCode > 0) {
                Text(`vCode ${this.snapshot.device.versionCode}`)
                  .fontSize(11.5)
                  .fontFamily('monospace')
                  .fontColor($r('app.color.text_secondary'))
              }
            }
            .padding({ left: 4, right: 4 })
            .width('100%')

            Text('暂无已安装的应用，支持多选 .ipa / .tipa / .deb 排队安装。')
              .fontSize(13)
              .fontColor($r('app.color.text_secondary'))
              .textAlign(TextAlign.Center)
              .width('100%')
              .padding({ top: 22, bottom: 22, left: 16, right: 16 })
              .backgroundColor($r('app.color.card_background'))
              .borderRadius(16)
              .border({ width: 0.5, color: $r('app.color.border_subtle') })
          } else {
            // User-installed apps grouped in one clean card
            Column({ space: 6 }) {
              Row() {
                Text(`用户应用 (${this.userInstalledApps().length})`)
                  .fontSize(12.5)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.text_secondary'))
                Blank()
                if (this.snapshot.device.versionCode > 0) {
                  Text(`vCode ${this.snapshot.device.versionCode}`)
                    .fontSize(11.5)
                    .fontFamily('monospace')
                    .fontColor($r('app.color.text_secondary'))
                }
              }
              .padding({ left: 4, right: 4 })
              .width('100%')

              if (this.userInstalledApps().length === 0) {
                Text('暂无用户安装的应用，支持多选 .ipa / .tipa / .deb 排队安装。')
                  .fontSize(13)
                  .fontColor($r('app.color.text_secondary'))
                  .textAlign(TextAlign.Center)
                  .width('100%')
                  .padding({ top: 18, bottom: 18, left: 16, right: 16 })
                  .backgroundColor($r('app.color.card_background'))
                  .borderRadius(16)
                  .border({ width: 0.5, color: $r('app.color.border_subtle') })
              } else {
                Column() {
                  ForEach(this.userInstalledApps(), (app: InstalledGuestItem, idx: number) => {
                    if (idx > 0) {
                      Divider().color($r('app.color.border_subtle'))
                    }
                    this.installedAppRow(app)
                  }, (app: InstalledGuestItem) => `${app.moduleName}_${app.iconPath ?? ''}`)
                }
                .width('100%')
                .padding({ left: 14, right: 14 })
                .backgroundColor($r('app.color.card_background'))
                .borderRadius(16)
                .border({ width: 0.5, color: $r('app.color.border_subtle') })
              }
            }
            .width('100%')

            // System apps cleanly separated in a collapsible grouped card
            if (this.systemInstalledApps().length > 0) {
              Column({ space: 6 }) {
                Row() {
                  Text(`系统应用 (${this.systemInstalledApps().length})`)
                    .fontSize(12.5)
                    .fontWeight(FontWeight.Medium)
                    .fontColor($r('app.color.text_secondary'))
                  Blank()
                  Text(this.showSystemApps ? '收起' : '展开')
                    .fontSize(12)
                    .fontColor($r('sys.color.ohos_id_color_emphasize'))
                    .padding({ left: 8, top: 2, bottom: 2 })
                    .onClick(() => {
                      this.showSystemApps = !this.showSystemApps;
                    })
                }
                .padding({ left: 4, right: 4, top: 2 })
                .width('100%')

                if (this.showSystemApps) {
                  Column() {
                    ForEach(this.systemInstalledApps(), (app: InstalledGuestItem, idx: number) => {
                      if (idx > 0) {
                        Divider().color($r('app.color.border_subtle'))
                      }
                      this.installedAppRow(app)
                    }, (app: InstalledGuestItem) => `${app.moduleName}_${app.iconPath ?? ''}`)
                  }
                  .width('100%')
                  .padding({ left: 14, right: 14 })
                  .backgroundColor($r('app.color.card_background'))
                  .borderRadius(16)
                  .border({ width: 0.5, color: $r('app.color.border_subtle') })
                }
              }
              .width('100%')
            }
          }
        }
        .width('100%')
      }
    }
    .width('100%')
  }

  @Builder
  private systemAppsSheet() {
    Column({ space: 12 }) {
      Row({ space: 8 }) {
        Column({ space: 2 }) {
          Text('iOS 桌面与系统应用')
            .fontSize(20)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('app.color.text_primary'))
          Text(`已选 ${this.selectedSysAppIds.length} 项 · 并行流水线转换安装`)
            .fontSize(12)
            .fontColor($r('app.color.text_secondary'))
        }
        .alignItems(HorizontalAlign.Start)
        .layoutWeight(1)

        Button('关闭')
          .fontSize(13)
          .height(32)
          .borderRadius(16)
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => {
            this.systemAppsSheetVisible = false;
          })
      }
      .width('100%')
      .padding({ left: 20, right: 20, top: 14 })

      if (this.snapshot && this.snapshot.systemAppsReadyCount === 0) {
        Column({ space: 8 }) {
          Text('尚未从 IPSW 固件提取系统应用包（设置、天气、备忘录、照片等）。iOS Home 已内置可直接安装，如需安装更多系统应用，请选择 .ipsw 快速提取。')
            .fontSize(12.5)
            .lineHeight(18)
            .fontColor($r('app.color.text_secondary'))
            .width('100%')
          Button('选择 .ipsw 提取系统应用（零拷贝）')
            .width('100%')
            .height(40)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .fontColor($r('sys.color.ohos_id_color_emphasize'))
            .onClick(() => this.onPickIpswForSystemApps())
        }
        .width('100%')
        .padding(14)
        .margin({ left: 20, right: 20 })
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(14)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }

      Row({ space: 8 }) {
        Button('推荐')
          .fontSize(12)
          .height(30)
          .padding({ left: 12, right: 12 })
          .borderRadius(15)
          .backgroundColor($r('app.color.card_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => this.selectSysAppsPreset('recommended'))
        Button('全部未装')
          .fontSize(12)
          .height(30)
          .padding({ left: 12, right: 12 })
          .borderRadius(15)
          .backgroundColor($r('app.color.card_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => this.selectSysAppsPreset('uninstalled'))
        Button('全选')
          .fontSize(12)
          .height(30)
          .padding({ left: 12, right: 12 })
          .borderRadius(15)
          .backgroundColor($r('app.color.card_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => this.selectSysAppsPreset('all'))
        Button('清空')
          .fontSize(12)
          .height(30)
          .padding({ left: 12, right: 12 })
          .borderRadius(15)
          .backgroundColor($r('app.color.card_background'))
          .fontColor($r('app.color.text_secondary'))
          .onClick(() => this.selectSysAppsPreset('none'))
        Blank()
        Row({ space: 4 }) {
          Text('覆盖')
            .fontSize(12)
            .fontColor($r('app.color.text_secondary'))
          Toggle({ type: ToggleType.Switch, isOn: this.forceReinstallSysApps })
            .selectedColor($r('sys.color.ohos_id_color_emphasize'))
            .onChange((v: boolean) => {
              this.forceReinstallSysApps = v;
            })
        }
      }
      .width('100%')
      .padding({ left: 20, right: 20 })

      Scroll() {
        Column({ space: 8 }) {
          ForEach(this.snapshot?.systemApps ?? [], (item: SystemAppEntry) => {
            Row({ space: 12 }) {
              Checkbox()
                .select(this.selectedSysAppIds.indexOf(item.id) >= 0)
                .enabled(item.available)
                .selectedColor($r('sys.color.ohos_id_color_emphasize'))
                .onChange((checked: boolean) => {
                  const has = this.selectedSysAppIds.indexOf(item.id) >= 0;
                  if (checked !== has) {
                    this.toggleSysAppSelection(item.id);
                  }
                })

              Column({ space: 2 }) {
                Row({ space: 6 }) {
                  Text(item.name)
                    .fontSize(15)
                    .fontWeight(FontWeight.Medium)
                    .fontColor(item.available ? $r('app.color.text_primary') : $r('app.color.text_secondary'))
                  Text(item.category)
                    .fontSize(10.5)
                    .fontColor($r('app.color.text_secondary'))
                    .padding({ left: 6, right: 6, top: 2, bottom: 2 })
                    .backgroundColor($r('app.color.inset_background'))
                    .borderRadius(6)
                }
                Text(item.bundleId)
                  .fontSize(11.5)
                  .fontColor($r('app.color.text_secondary'))
                  .maxLines(1)
                  .textOverflow({ overflow: TextOverflow.Ellipsis })
              }
              .alignItems(HorizontalAlign.Start)
              .layoutWeight(1)

              if (item.installed) {
                Text('已安装')
                  .fontSize(11.5)
                  .fontWeight(FontWeight.Medium)
                  .fontColor($r('app.color.status_success'))
                  .padding({ left: 8, right: 8, top: 3, bottom: 3 })
                  .backgroundColor($r('app.color.inset_background'))
                  .borderRadius(999)
              } else if (!item.available) {
                Text('待提取')
                  .fontSize(11.5)
                  .fontColor($r('app.color.text_secondary'))
                  .padding({ left: 8, right: 8, top: 3, bottom: 3 })
                  .backgroundColor($r('app.color.inset_background'))
                  .borderRadius(999)
              } else if (item.recommended) {
                Text('推荐')
                  .fontSize(11.5)
                  .fontColor($r('sys.color.ohos_id_color_emphasize'))
                  .padding({ left: 8, right: 8, top: 3, bottom: 3 })
                  .backgroundColor($r('app.color.inset_background'))
                  .borderRadius(999)
              }
            }
            .width('100%')
            .padding({ left: 12, right: 14, top: 10, bottom: 10 })
            .backgroundColor($r('app.color.card_background'))
            .borderRadius(14)
            .border({ width: 0.5, color: $r('app.color.border_subtle') })
            .opacity(item.available ? 1.0 : 0.55)
            .onClick(() => {
              if (item.available) {
                this.toggleSysAppSelection(item.id);
              }
            })
          }, (item: SystemAppEntry) => `${item.id}:${item.available}:${item.installed}`)
        }
        .width('100%')
        .padding({ left: 20, right: 20, bottom: 16 })
      }
      .width('100%')
      .layoutWeight(1)
      .scrollBar(BarState.Off)

      Row({ space: 10 }) {
        Button(`一键安装选中项 (${this.selectedSysAppIds.length})`)
          .width('100%')
          .height(46)
          .borderRadius(12)
          .backgroundColor($r('sys.color.ohos_id_color_emphasize'))
          .enabled(this.selectedSysAppIds.length > 0 && this.snapshot !== undefined && !this.snapshot.job.running)
          .onClick(() => this.onInstallSelectedSystemApps())
      }
      .width('100%')
      .padding({ left: 20, right: 20, top: 10, bottom: Math.max(18, this.safeBottom + 10) })
      .backgroundColor($r('app.color.card_background'))
      .border({ width: { top: 0.5 }, color: $r('app.color.border_subtle') })
    }
    .width('100%')
    .height('100%')
  }

  build() {
    Column() {
      // Top header + tappable 4-step navigator
      Column({ space: 12 }) {
        Row({ space: 8 }) {
          Text('果易通安装器')
            .fontSize(20)
            .fontWeight(FontWeight.Bold)
            .fontColor($r('app.color.text_primary'))
          Blank()
          Row({ space: 5 }) {
            Circle({ width: 7, height: 7 })
              .fill(this.snapshot?.device.connected ? $r('app.color.status_success') : $r('app.color.status_warning'))
            Text(this.connecting ? '连接中' : (this.snapshot?.device.connected ? '已连接' : '未连接'))
              .fontSize(12)
              .fontWeight(FontWeight.Medium)
              .fontColor(this.snapshot?.device.connected ? $r('app.color.status_success') : $r('app.color.status_warning'))
          }
          .padding({ left: 8, right: 8, top: 4, bottom: 4 })
          .backgroundColor($r('app.color.inset_background'))
          .borderRadius(10)
          .onClick(() => {
            this.step = 0;
          })

          Text('关于')
            .fontSize(12)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_secondary'))
            .padding({ left: 9, right: 9, top: 4, bottom: 4 })
            .backgroundColor($r('app.color.inset_background'))
            .borderRadius(10)
            .onClick(() => {
              this.aboutSheetVisible = true;
            })
        }
        .width('100%')

        Row({ space: 6 }) {
          ForEach(['1 连接', '2 签名', '3 固件', '4 应用'], (label: string, idx: number) => {
            Text(label)
              .fontSize(12.5)
              .fontWeight(this.step === idx ? FontWeight.Medium : FontWeight.Normal)
              .fontColor(this.step === idx
                ? $r('sys.color.ohos_id_color_text_primary_contrary')
                : $r('app.color.text_secondary'))
              .textAlign(TextAlign.Center)
              .layoutWeight(1)
              .height(32)
              .backgroundColor(this.step === idx
                ? $r('sys.color.ohos_id_color_emphasize')
                : $r('app.color.inset_background'))
              .borderRadius(16)
              .onClick(() => {
                this.step = idx;
              })
          }, (label: string) => label)
        }
        .width('100%')
      }
      .width('100%')
      .padding({ left: 20, right: 20, top: this.safeTop + 12, bottom: 10 })
      .bindSheet(this.aboutSheetVisible, this.aboutSheet(), {
        height: SheetSize.FIT_CONTENT,
        dragBar: true,
        backgroundColor: $r('app.color.page_background'),
        onDisappear: () => {
          this.aboutSheetVisible = false;
        }
      })

      Scroll() {
        Column({ space: 16 }) {
          if (this.step === 0) {
            this.step1WirelessHdc()
          } else if (this.step === 1) {
            this.step2Signing()
          } else if (this.step === 2) {
            this.step3ImportIpsw()
          } else {
            this.step4InstallIpa()
          }

          if (this.step !== 3) {
            this.jobProgressCard()
          }
        }
        .width('100%')
        .padding({ left: 20, right: 20, top: 8, bottom: this.step < 3 ? 20 : Math.max(24, this.safeBottom + 16) })
      }
      .width('100%')
      .layoutWeight(1)
      .align(Alignment.Top)
      .scrollBar(BarState.Off)

      // Bottom wizard navigation bar (hidden on Step 4 where top tabs suffice)
      if (this.step < 3) {
        Row({ space: 12 }) {
          if (this.step > 0) {
            Button('上一步')
              .layoutWeight(1)
              .height(44)
              .borderRadius(12)
              .backgroundColor($r('app.color.inset_background'))
              .fontColor($r('app.color.text_primary'))
              .onClick(() => {
                this.step = Math.max(0, this.step - 1);
              })
          }
          Button('下一步')
            .layoutWeight(1)
            .height(44)
            .borderRadius(12)
            .onClick(() => {
              this.step = Math.min(3, this.step + 1);
            })
        }
        .width('100%')
        .padding({ left: 20, right: 20, top: 10, bottom: Math.max(16, this.safeBottom + 10) })
        .backgroundColor($r('app.color.card_background'))
        .border({ width: { top: 0.5 }, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
    .height('100%')
    .backgroundColor($r('app.color.page_background'))
    .bindSheet(this.authSheetVisible, this.huaweiAuthSheet(), {
      height: SheetSize.LARGE,
      showClose: false,
      backgroundColor: $r('app.color.page_background')
    })
  }
}
