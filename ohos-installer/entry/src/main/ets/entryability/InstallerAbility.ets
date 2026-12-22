import { AbilityConstant, Configuration, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { systemShare } from '@kit.ShareKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';
import { LanguageManager } from '../utils/LanguageManager';

const DOMAIN = 0x484d;

export default class InstallerAbility extends UIAbility {
  private mainWindow: window.Window | undefined = undefined;
  private readonly avoidAreaListener = (): void => {
    this.updateAvoidArea();
  };
  private readonly windowSizeListener = (size: window.Size): void => {
    this.updateBreakpoint(size.width);
  };

  private updateBreakpoint(widthPx: number): void {
    const mainWindow = this.mainWindow;
    if (!mainWindow || widthPx <= 0) {
      return;
    }
    try {
      const uiCtx = mainWindow.getUIContext();
      const widthVp = uiCtx.px2vp(widthPx);
      const bp = widthVp >= 840 ? 'lg' : (widthVp >= 600 ? 'md' : 'sm');
      AppStorage.setOrCreate('windowWidthVp', widthVp);
      AppStorage.setOrCreate('currentBreakpoint', bp);
    } catch (_) {}
  }

  private updateAvoidArea(): void {
    const mainWindow = this.mainWindow;
    if (!mainWindow) {
      return;
    }
    try {
      const sys = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_SYSTEM);
      const nav = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_NAVIGATION_INDICATOR);
      const uiCtx = mainWindow.getUIContext();
      AppStorage.setOrCreate('safeTop', uiCtx.px2vp(sys.topRect.height));
      AppStorage.setOrCreate('safeBottom', uiCtx.px2vp(Math.max(sys.bottomRect.height, nav.bottomRect.height)));
    } catch (_) {}
  }

  private async updateSystemBars(colorMode?: number): Promise<void> {
    const mainWindow = this.mainWindow;
    if (!mainWindow) {
      return;
    }
    try {
      const mode = colorMode ?? this.context.resourceManager.getConfigurationSync().colorMode;
      const dark = mode === ConfigurationConstant.ColorMode.COLOR_MODE_DARK;
      const foreground = dark ? '#F1F5F9' : '#111827';
      await mainWindow.setWindowSystemBarProperties({
        statusBarColor: '#00000000',
        statusBarContentColor: foreground
      });
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'System bar update warning: %{public}s', String(err));
    }
  }

  onConfigurationUpdate(newConfig: Configuration): void {
    this.updateSystemBars(newConfig.colorMode);
    this.updateAvoidArea();
    if (newConfig.language !== undefined) {
      LanguageManager.bumpLangSeq();
    }
  }

  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET);
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
    LanguageManager.init(this.context);
    this.handleIncomingWant(want);
    hilog.info(DOMAIN, 'HmInstaller', 'InstallerAbility onCreate');
  }

  onNewWant(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    this.handleIncomingWant(want);
    hilog.info(DOMAIN, 'HmInstaller', 'InstallerAbility onNewWant');
  }

  private handleIncomingWant(want: Want): void {
    if (!want) {
      return;
    }
    const isShortcutLaunch = want.parameters?.['shortcutLaunch'] === true ||
      want.parameters?.['shortcutLaunch'] === 'true';
    if (isShortcutLaunch) {
      const isVmShortcut = want.parameters?.['vmShortcut'] === true ||
        want.parameters?.['vmShortcut'] === 'true';
      if (isVmShortcut) {
        const vmId = (want.parameters?.['vmId'] as string | undefined) ?? '';
        if (vmId.length > 0) {
          AppStorage.setOrCreate('incomingVmLaunchId', vmId);
          const seq = (AppStorage.get<number>('incomingVmLaunchSeq') ?? 0) + 1;
          AppStorage.setOrCreate('incomingVmLaunchSeq', seq);
          hilog.info(DOMAIN, 'HmInstaller', 'VM shortcut launch queued vmId=%{public}s', vmId);
          return;
        }
      }
      const targetBundle = (want.parameters?.['targetBundle'] as string | undefined) || 'fun.oboard.harmonios';
      const bundleId = (want.parameters?.['bundleId'] as string | undefined) ?? '';
      const appName = (want.parameters?.['appName'] as string | undefined) ?? '';
      const launchModule = bundleId.length > 0 ? 'harmonios' : ((want.parameters?.['launchModule'] as string | undefined) ?? '');
      const launchAbility = bundleId.length > 0
        ? 'HarmoniosSpecifiedAbility'
        : ((want.parameters?.['launchAbility'] as string | undefined) || 'HarmoniosAbility');
      const targetWant: Want = {
        bundleName: targetBundle,
        moduleName: launchModule.length > 0 ? launchModule : 'harmonios',
        abilityName: launchAbility,
        parameters: {
          'bundleId': bundleId,
          'targetBundleId': bundleId,
          'appName': appName,
          'simulatorProjectedApp': bundleId.length > 0
        }
      };
      this.context.startAbility(targetWant).then(() => {
        hilog.info(DOMAIN, 'HmInstaller', 'Shortcut launched %{public}s/%{public}s', launchModule, launchAbility);
      }).catch((err: Error) => {
        hilog.error(DOMAIN, 'HmInstaller', 'Shortcut launch failed: %{public}s', String(err));
      });
      return;
    }
    const cliJobId = (want.parameters?.['cliJobId'] as string | undefined) ?? '';
    const cliAction = (want.parameters?.['cliAction'] as string | undefined) ?? '';
    const launchRaw = want.parameters?.['autoInstallLaunch'];
    const autoLaunch = launchRaw === true || launchRaw === 'true' || launchRaw === '1';

    const autoExportRaw = want.parameters?.['autoExportLogs'];
    const autoExportLogs = autoExportRaw === true || autoExportRaw === 'true' || autoExportRaw === '1';
    if (autoExportLogs) {
      const stage = (want.parameters?.['bootTimeoutStage'] as string | undefined) ?? '';
      const elapsedMs = Number(want.parameters?.['bootTimeoutElapsedMs'] ?? 0);
      hilog.info(DOMAIN, 'HmInstaller',
        'Incoming autoExportLogs request stage=%{public}s elapsedMs=%{public}d', stage, elapsedMs);
      this.publishIncomingTask('', false, cliJobId, 'exportLogs');
      return;
    }

    if (cliAction.length > 0) {
      if (cliAction === 'uninstall') {
        const mod = (want.parameters?.['uninstallModule'] as string | undefined) ?? '';
        const bundleId = (want.parameters?.['uninstallBundleId'] as string | undefined) ?? '';
        const containerUuid = (want.parameters?.['uninstallContainerUuid'] as string | undefined) ?? '';
        const appName = (want.parameters?.['uninstallAppName'] as string | undefined) ?? '';
        AppStorage.setOrCreate('incomingUninstallAppName', appName);
        AppStorage.setOrCreate('incomingUninstallBundleId', bundleId);
        AppStorage.setOrCreate('incomingUninstallContainerUuid', containerUuid);
        this.publishIncomingTask(mod, false, cliJobId, cliAction);
        return;
      }
      const cliPkg = (want.parameters?.['autoInstallIpa'] as string | undefined) ?? '';
      this.publishIncomingTask(cliPkg, autoLaunch, cliJobId, cliAction);
      return;
    }

    const autoIpa = want.parameters?.['autoInstallIpa'] as string | undefined;
    if (autoIpa && autoIpa.length > 0) {
      this.publishIncomingTask(autoIpa, autoLaunch, cliJobId, 'install');
      return;
    }

    // 1. Direct file open (ohos.want.action.viewData) with want.uri
    if (want.uri && want.uri.length > 0) {
      this.stageIncomingUri(want.uri);
      return;
    }

    // 2. System Share (ohos.want.action.sendData) via ShareKit
    if (want.action === 'ohos.want.action.sendData' || want.action === 'ohos.want.action.viewData') {
      systemShare.getSharedData(want).then((sharedData: systemShare.SharedData) => {
        const records = sharedData.getRecords();
        for (const rec of records) {
          if (rec.uri && rec.uri.length > 0) {
            this.stageIncomingUri(rec.uri);
            return;
          }
        }
      }).catch((err: Error) => {
        hilog.warn(DOMAIN, 'HmInstaller', 'getSharedData failed: %{public}s', String(err));
        const streams = want.parameters?.['ability.params.stream'] as string[] | undefined;
        if (streams && streams.length > 0 && streams[0].length > 0) {
          this.stageIncomingUri(streams[0]);
        }
      });
      return;
    }

    // 3. Stream parameter fallback
    const streams = want.parameters?.['ability.params.stream'] as string[] | undefined;
    if (streams && streams.length > 0 && streams[0].length > 0) {
      this.stageIncomingUri(streams[0]);
    }
  }

  private stageIncomingUri(uri: string): void {
    try {
      const workDir = `${this.context.getApplicationContext().filesDir}/work`;
      if (!fs.accessSync(workDir)) {
        fs.mkdirSync(workDir, true);
      }
      const decoded = decodeURIComponent(uri);
      const lower = decoded.toLowerCase();
      let ext = '.ipa';
      if (lower.endsWith('.tipa')) {
        ext = '.tipa';
      } else if (lower.endsWith('.deb')) {
        ext = '.deb';
      } else if (lower.endsWith('.app')) {
        ext = '.app';
      } else if (!lower.endsWith('.ipa')) {
        hilog.warn(DOMAIN, 'HmInstaller', 'Unsupported incoming file extension: %{public}s', decoded);
        return;
      }

      const localPkg = `${workDir}/incoming-${Date.now()}${ext}`;
      const src = fs.openSync(uri, fs.OpenMode.READ_ONLY);
      try {
        fs.copyFileSync(src.fd, localPkg);
      } finally {
        fs.closeSync(src);
      }
      hilog.info(DOMAIN, 'HmInstaller', 'Staged incoming package %{public}s -> %{public}s', decoded, localPkg);
      this.publishIncomingPackage(localPkg);
    } catch (err) {
      hilog.error(DOMAIN, 'HmInstaller', 'Failed to stage incoming URI %{public}s: %{public}s', uri, String(err));
    }
  }

  private publishIncomingPackage(localPath: string): void {
    this.publishIncomingTask(localPath, false, '', 'install');
  }

  private publishIncomingTask(localPath: string, launch: boolean, cliJobId: string, cliAction: string): void {
    AppStorage.setOrCreate('incomingPkgPath', localPath);
    AppStorage.setOrCreate('incomingPkgLaunch', launch);
    AppStorage.setOrCreate('incomingCliJobId', cliJobId);
    AppStorage.setOrCreate('incomingCliAction', cliAction);
    const prev = AppStorage.get<number>('incomingPkgSeq') ?? 0;
    AppStorage.setOrCreate('incomingPkgSeq', prev + 1);
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.loadContent('pages/Index', (err) => {
      if (err.code) {
        hilog.error(DOMAIN, 'HmInstaller', 'Failed to load Index: %{public}s', JSON.stringify(err));
        return;
      }
      try {
        const mainWindow = windowStage.getMainWindowSync();
        this.mainWindow = mainWindow;
        mainWindow.setWindowLayoutFullScreen(true);
        this.updateSystemBars();
        this.updateAvoidArea();
        this.updateBreakpoint(mainWindow.getWindowProperties().windowRect.width);
        mainWindow.on('avoidAreaChange', this.avoidAreaListener);
        mainWindow.on('windowSizeChange', this.windowSizeListener);
      } catch (e) {
        hilog.warn(DOMAIN, 'HmInstaller', 'Window setup warning: %{public}s', String(e));
      }
    });
  }

  onWindowStageDestroy(): void {
    this.mainWindow?.off('avoidAreaChange', this.avoidAreaListener);
    this.mainWindow?.off('windowSizeChange', this.windowSizeListener);
    this.mainWindow = undefined;
  }

  onForeground(): void {
    this.updateSystemBars();
    this.updateAvoidArea();
  }
}
