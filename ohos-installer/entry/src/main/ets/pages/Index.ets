import { common, Want } from '@kit.AbilityKit';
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
  initEngine,
  InstalledGuestItem,
  InstallerSnapshot,
  launchApp,
  RECOMMENDED_IPSW_FILENAME,
  RECOMMENDED_IPSW_TITLE,
  RECOMMENDED_IPSW_URL,
  startHuaweiSign,
  startImportIpsw,
  startInstallEnv,
  startInstallIpa,
  uninstallApp
} from '../model/InstallerBridge';

const DOMAIN = 0x484d;
const AUTHOR_GITHUB_HANDLE = '@oboard';
const AUTHOR_GITHUB_URL = 'https://github.com/oboard';

@Component
struct CheckItemRow {
  @Prop title: string = '';
  @Prop detail: string = '';
  @Prop ok: boolean = false;

  build() {
    Row({ space: 12 }) {
      SymbolGlyph(this.ok ? $r('sys.symbol.checkmark_circle_fill') : $r('sys.symbol.exclamationmark_circle'))
        .fontSize(20)
        .fontColor([this.ok ? '#16A34A' : '#D97706'])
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

  @State step: number = 0;
  @State snapshot?: InstallerSnapshot = undefined;
  @State hdcAddrInput: string = '127.0.0.1:';
  @State connecting: boolean = false;
  @State statusMessage: string = '正在初始化纯 Rust 安装引擎...';
  @State authSheetVisible: boolean = false;
  @State authUrl: string = '';
  @State aboutSheetVisible: boolean = false;

  private pollTimer: number = -1;
  private webController: webview.WebviewController = new webview.WebviewController();
  private activeIpswFile?: fs.File = undefined;

  aboutToAppear(): void {
    this.bootstrap();
  }

  aboutToDisappear(): void {
    if (this.pollTimer >= 0) {
      clearInterval(this.pollTimer);
      this.pollTimer = -1;
    }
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

  private async bootstrap(): Promise<void> {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const baseFilesDir = context.getApplicationContext().filesDir;
      const templatesDir = await ensureTemplatesExtracted(context);
      const snap = initEngine(baseFilesDir, templatesDir);
      this.snapshot = snap;
      if (snap.device.addr && snap.device.addr.length > 0) {
        this.hdcAddrInput = snap.device.addr;
      }
      this.statusMessage = '已就绪';
      // Auto-advance step if already partially configured
      if (snap.device.connected && snap.signingReady && snap.device.hasLauncher && snap.device.hasRuntime && snap.device.hasIoscache) {
        this.step = 3;
      }
      this.startPolling();
      const autoIpa = AppStorage.get<string>('autoInstallIpa');
      if (autoIpa && autoIpa.length > 0 && snap.device.addr && snap.device.addr.length > 0) {
        AppStorage.setOrCreate('autoInstallIpa', '');
        this.step = 3;
        await connectHdc(snap.device.addr);
        startInstallIpa(autoIpa, true);
        this.snapshot = getSnapshot();
      }
    } catch (err) {
      this.statusMessage = `初始化失败: ${String(err)}`;
      hilog.error(DOMAIN, 'HmInstaller', 'Bootstrap error: %{public}s', String(err));
    }
  }

  private startPolling(): void {
    if (this.pollTimer >= 0) {
      return;
    }
    this.pollTimer = setInterval(() => {
      try {
        const snap = getSnapshot();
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
      } catch (_) {}
    }, 350);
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
      this.snapshot = getSnapshot();
      this.statusMessage = `已连接 ${dev.model} (${dev.addr})`;
      this.showToast(`连接成功: ${dev.model}`);
    } catch (err) {
      this.statusMessage = String(err);
      this.showToast(String(err));
    } finally {
      this.connecting = false;
    }
  }

  private onStartHuaweiSign(): void {
    try {
      startHuaweiSign();
      this.snapshot = getSnapshot();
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
      this.snapshot = getSnapshot();
    } catch (err) {
      this.closeActiveIpswFd();
      this.showToast(`导入 IPSW 失败: ${String(err)}`);
    }
  }

  private onInstallEnvOnly(): void {
    try {
      startInstallEnv();
      this.snapshot = getSnapshot();
    } catch (err) {
      this.showToast(String(err));
    }
  }

  private async onPickAndInstallIpa(): Promise<void> {
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.fileSuffixFilters = ['iOS 安装包|.ipa,.tipa,.deb'];
      options.maxSelectNumber = 1;
      const uris = await new picker.DocumentViewPicker(context).select(options);
      if (uris.length === 0) {
        return;
      }
      const workDir = `${context.getApplicationContext().filesDir}/work`;
      if (!fs.accessSync(workDir)) {
        fs.mkdirSync(workDir, true);
      }
      const lowerUri = uris[0].toLowerCase();
      const ext = lowerUri.endsWith('.deb') ? '.deb' : (lowerUri.endsWith('.tipa') ? '.tipa' : '.ipa');
      const localPkg = `${workDir}/selected${ext}`;
      const src = fs.openSync(uris[0], fs.OpenMode.READ_ONLY);
      try {
        fs.copyFileSync(src.fd, localPkg);
      } finally {
        fs.closeSync(src);
      }
      startInstallIpa(localPkg, true);
      this.snapshot = getSnapshot();
    } catch (err) {
      this.showToast(`安装失败: ${String(err)}`);
    }
  }

  private onLaunchGuest(app: InstalledGuestItem): void {
    try {
      launchApp(app.moduleName, app.abilityName);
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
        fontColor: '#E84026',
        action: () => {
          try {
            uninstallApp(app.moduleName);
            this.snapshot = getSnapshot();
            this.showToast(`已卸载 ${app.name}`);
          } catch (err) {
            this.showToast(`卸载失败: ${String(err)}`);
          }
        }
      }
    });
  }

  private onOpenHarmonios(): void {
    try {
      launchApp('harmonios', 'HarmoniosAbility');
    } catch (err) {
      this.showToast(`启动果易通失败: ${String(err)}`);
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
        Button('关闭')
          .fontSize(13)
          .height(32)
          .backgroundColor($r('app.color.inset_background'))
          .fontColor($r('app.color.text_primary'))
          .onClick(() => {
            this.aboutSheetVisible = false;
          })
      }
      .width('100%')

      Column() {
        Row() {
          Text('版本')
            .fontSize(14)
            .fontColor($r('app.color.text_primary'))
          Blank()
          Text('v1.0.0')
            .fontSize(14)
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
              .fontColor('#2563EB')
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
          .width('100%')
          .layoutWeight(1)
      }
    }
    .width('100%')
    .height('100%')
  }

  @Builder
  private jobProgressCard() {
    if (this.snapshot && (this.snapshot.job.running || this.snapshot.job.done)) {
      Column({ space: 10 }) {
        Row() {
          Text(this.snapshot.job.running ? '正在执行...' : (this.snapshot.job.ok ? '执行完成' : '执行失败'))
            .fontSize(14)
            .fontWeight(FontWeight.Bold)
            .fontColor(this.snapshot.job.running ? '#2563EB' : (this.snapshot.job.ok ? '#16A34A' : '#DC2626'))
          Blank()
          Text(`${this.snapshot.job.progress}%`)
            .fontSize(13)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_secondary'))
        }
        .width('100%')

        Progress({ value: this.snapshot.job.progress, total: 100, type: ProgressType.Linear })
          .width('100%')
          .color(this.snapshot.job.ok || this.snapshot.job.running ? '#2563EB' : '#DC2626')

        Text(this.snapshot.job.stage)
          .fontSize(12.5)
          .fontColor($r('app.color.text_primary'))
          .width('100%')

        if (this.snapshot.job.logs.length > 0) {
          Scroll() {
            Column({ space: 2 }) {
              ForEach(this.snapshot.job.logs.slice(-12), (line: string) => {
                Text(line)
                  .fontSize(10.5)
                  .fontFamily('monospace')
                  .fontColor('#94A3B8')
                  .width('100%')
              })
            }
            .width('100%')
            .padding(10)
          }
          .width('100%')
          .height(110)
          .backgroundColor('#0F172A')
          .borderRadius(10)
        }
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(18)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })
    }
  }

  @Builder
  private step1WirelessHdc() {
    Column({ space: 14 }) {
      Text('1. 连接无线调试')
        .fontSize(22)
        .fontWeight(FontWeight.Bold)
        .fontColor($r('app.color.text_primary'))
        .width('100%')
      Text('在「设置 → 系统 → 开发者选项 → 无线调试」打开开关，填入端口后点击连接。首次连接请在弹窗选择「始终信任」。')
        .fontSize(13)
        .lineHeight(20)
        .fontColor($r('app.color.text_secondary'))
        .width('100%')

      Column({ space: 12 }) {
        TextInput({ placeholder: '例如 127.0.0.1:37269', text: this.hdcAddrInput })
          .width('100%')
          .height(44)
          .backgroundColor($r('app.color.inset_background'))
          .borderRadius(12)
          .onChange((val: string) => {
            this.hdcAddrInput = val;
          })

        Button(this.connecting ? '正在连接...' : '连接无线调试')
          .width('100%')
          .height(44)
          .borderRadius(12)
          .enabled(!this.connecting)
          .onClick(() => this.onConnectHdc())
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(18)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      if (this.snapshot) {
        Column({ space: 6 }) {
          CheckItemRow({
            title: '无线调试连接',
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
            title: '可用存储空间',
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
        .borderRadius(18)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
      }
    }
    .width('100%')
  }

  @Builder
  private step2Signing() {
    Column({ space: 14 }) {
      Text('2. 登录开发者账号')
        .fontSize(22)
        .fontWeight(FontWeight.Bold)
        .fontColor($r('app.color.text_primary'))
        .width('100%')
      Text('登录华为开发者账号以生成本地签名证书，用于安装运行环境与 iOS 应用。')
        .fontSize(13)
        .lineHeight(20)
        .fontColor($r('app.color.text_secondary'))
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
              detail: `${this.snapshot.huaweiAuth.userName} (${this.snapshot.huaweiAuth.realName ? '已实名 · 180天' : '未实名 · 14天'})`,
              ok: true
            })
          }
          Button(this.snapshot.signingReady ? '刷新签名证书' : '登录华为账号')
            .width('100%')
            .height(44)
            .borderRadius(12)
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
  private step3ImportIpsw() {
    Column({ space: 14 }) {
      Text('3. 导入 iOS 固件')
        .fontSize(22)
        .fontWeight(FontWeight.Bold)
        .fontColor($r('app.color.text_primary'))
        .width('100%')
      Text('选择下载好的 iOS 固件 (.ipsw)，自动提取系统组件并安装果易通运行环境。')
        .fontSize(13)
        .lineHeight(20)
        .fontColor($r('app.color.text_secondary'))
        .width('100%')

      Column({ space: 10 }) {
        Text(RECOMMENDED_IPSW_TITLE)
          .fontSize(15)
          .fontWeight(FontWeight.Bold)
          .fontColor($r('app.color.text_primary'))
          .width('100%')
        Text(`${RECOMMENDED_IPSW_FILENAME} (~7.8 GB)`)
          .fontSize(12)
          .fontColor($r('app.color.text_secondary'))
          .width('100%')

        Row({ space: 10 }) {
          Button('浏览器下载')
            .layoutWeight(1)
            .height(40)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .fontColor($r('app.color.text_primary'))
            .onClick(() => this.onOpenIpswDownload())
          Button('复制链接')
            .layoutWeight(1)
            .height(40)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .fontColor($r('app.color.text_primary'))
            .onClick(() => this.onCopyIpswUrl())
        }
        .width('100%')

        Button('选择 .ipsw 文件')
          .width('100%')
          .height(44)
          .borderRadius(12)
          .enabled(this.snapshot !== undefined && this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
          .onClick(() => this.onPickAndImportIpsw())

        if (this.snapshot && this.snapshot.ioscacheSoReady) {
          Button('重新安装运行环境')
            .width('100%')
            .height(42)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .fontColor($r('app.color.text_primary'))
            .enabled(this.snapshot.device.connected && this.snapshot.signingReady && !this.snapshot.job.running)
            .onClick(() => this.onInstallEnvOnly())
        }
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(18)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      if (this.snapshot) {
        Column({ space: 6 }) {
          CheckItemRow({ title: '果易通', detail: this.snapshot.device.hasLauncher ? '已安装' : '未安装', ok: this.snapshot.device.hasLauncher })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({ title: '运行环境', detail: this.snapshot.device.hasRuntime ? '已安装' : '未安装', ok: this.snapshot.device.hasRuntime })
          Divider().color($r('app.color.border_subtle'))
          CheckItemRow({ title: 'iOS 系统缓存', detail: this.snapshot.device.hasIoscache ? '已安装' : '未安装', ok: this.snapshot.device.hasIoscache })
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
  private step4InstallIpa() {
    Column({ space: 14 }) {
      Text('4. 安装应用')
        .fontSize(22)
        .fontWeight(FontWeight.Bold)
        .fontColor($r('app.color.text_primary'))
        .width('100%')
      Text('支持 .ipa、.tipa、.deb、.app 安装包，安装完成后可直接打开。')
        .fontSize(13)
        .lineHeight(20)
        .fontColor($r('app.color.text_secondary'))
        .width('100%')

      Column({ space: 10 }) {
        Button('选择安装包')
          .width('100%')
          .height(46)
          .borderRadius(12)
          .enabled(this.snapshot !== undefined && this.snapshot.device.connected && this.snapshot.signingReady && this.snapshot.ioscacheSoReady && !this.snapshot.job.running)
          .onClick(() => this.onPickAndInstallIpa())

        if (this.snapshot && this.snapshot.device.hasLauncher) {
          Button('打开果易通')
            .width('100%')
            .height(42)
            .borderRadius(12)
            .backgroundColor($r('app.color.inset_background'))
            .fontColor($r('app.color.text_primary'))
            .onClick(() => this.onOpenHarmonios())
        }
      }
      .width('100%')
      .padding(16)
      .backgroundColor($r('app.color.card_background'))
      .borderRadius(18)
      .border({ width: 0.5, color: $r('app.color.border_subtle') })

      this.jobProgressCard()

      if (this.snapshot && this.snapshot.device.installedApps.length > 0) {
        Column({ space: 8 }) {
          Text(`已安装应用 (${this.snapshot.device.installedApps.length})`)
            .fontSize(13)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_secondary'))
            .width('100%')

          ForEach(this.snapshot.device.installedApps, (app: InstalledGuestItem) => {
            Row({ space: 12 }) {
              Column({ space: 2 }) {
                Text(app.name)
                  .fontSize(15)
                  .fontWeight(FontWeight.Bold)
                  .fontColor($r('app.color.text_primary'))
                Text(`${app.version} · ${app.bundleId}`)
                  .fontSize(11)
                  .fontColor($r('app.color.text_secondary'))
                  .maxLines(1)
                  .textOverflow({ overflow: TextOverflow.Ellipsis })
              }
              .alignItems(HorizontalAlign.Start)
              .layoutWeight(1)

              Button('卸载')
                .fontSize(12)
                .height(32)
                .borderRadius(16)
                .backgroundColor('#1AE84026')
                .fontColor('#E84026')
                .onClick(() => this.onConfirmUninstallGuest(app))

              Button('打开')
                .fontSize(12)
                .height(32)
                .borderRadius(16)
                .onClick(() => this.onLaunchGuest(app))
            }
            .width('100%')
            .padding(12)
            .backgroundColor($r('app.color.card_background'))
            .borderRadius(14)
            .border({ width: 0.5, color: $r('app.color.border_subtle') })
          }, (app: InstalledGuestItem) => app.moduleName)
        }
        .width('100%')
      }
    }
    .width('100%')
  }

  build() {
    Column() {
      // Top step header + progress bar (matching Android SetupWizard)
      Column({ space: 8 }) {
        Row({ space: 10 }) {
          Text(`果易通安装器 · 步骤 ${this.step + 1} / 4`)
            .fontSize(15)
            .fontWeight(FontWeight.Bold)
            .fontColor('#2563EB')
          Blank()
          Text(this.snapshot?.device.connected ? 'HDC 已连接' : '未连接')
            .fontSize(12)
            .fontWeight(FontWeight.Medium)
            .fontColor(this.snapshot?.device.connected ? '#16A34A' : '#D97706')
          Text('关于')
            .fontSize(12)
            .fontWeight(FontWeight.Medium)
            .fontColor($r('app.color.text_secondary'))
            .padding({ left: 8, right: 8, top: 4, bottom: 4 })
            .backgroundColor($r('app.color.inset_background'))
            .borderRadius(10)
            .onClick(() => {
              this.aboutSheetVisible = true;
            })
        }
        .width('100%')

        Progress({ value: this.step + 1, total: 4, type: ProgressType.Linear })
          .width('100%')
          .color('#2563EB')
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

          Row({ space: 4 }) {
            Text('GitHub')
              .fontSize(12)
              .fontColor($r('app.color.text_secondary'))
            Text(AUTHOR_GITHUB_HANDLE)
              .fontSize(12)
              .fontWeight(FontWeight.Medium)
              .fontColor('#2563EB')
          }
          .padding({ top: 4, bottom: 4 })
          .onClick(() => this.onOpenUrl(AUTHOR_GITHUB_URL))
        }
        .width('100%')
        .padding({ left: 20, right: 20, top: 8, bottom: 20 })
      }
      .width('100%')
      .layoutWeight(1)
      .scrollBar(BarState.Off)

      // Bottom wizard navigation bar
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
        if (this.step < 3) {
          Button('下一步')
            .layoutWeight(1)
            .height(44)
            .borderRadius(12)
            .onClick(() => {
              this.step = Math.min(3, this.step + 1);
            })
        }
      }
      .width('100%')
      .padding({ left: 20, right: 20, top: 10, bottom: Math.max(16, this.safeBottom + 10) })
      .backgroundColor($r('app.color.card_background'))
      .border({ width: { top: 0.5 }, color: $r('app.color.border_subtle') })
    }
    .width('100%')
    .height('100%')
    .backgroundColor($r('app.color.page_background'))
    .bindSheet(this.authSheetVisible, this.huaweiAuthSheet(), {
      height: SheetSize.LARGE,
      showClose: false
    })
  }
}
