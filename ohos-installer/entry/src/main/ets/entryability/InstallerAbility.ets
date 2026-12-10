import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { systemShare } from '@kit.ShareKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0x484d;

export default class InstallerAbility extends UIAbility {
  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET);
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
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
    const cliJobId = (want.parameters?.['cliJobId'] as string | undefined) ?? '';
    const cliAction = (want.parameters?.['cliAction'] as string | undefined) ?? '';
    const launchRaw = want.parameters?.['autoInstallLaunch'];
    const autoLaunch = launchRaw === true || launchRaw === 'true' || launchRaw === '1';

    if (cliAction.length > 0) {
      this.publishIncomingTask('', autoLaunch, cliJobId, cliAction);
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
        mainWindow.setWindowLayoutFullScreen(true);
        const updateAvoid = () => {
          try {
            const sys = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_SYSTEM);
            const nav = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_NAVIGATION_INDICATOR);
            const uiCtx = mainWindow.getUIContext();
            AppStorage.setOrCreate('safeTop', uiCtx.px2vp(sys.topRect.height));
            AppStorage.setOrCreate('safeBottom', uiCtx.px2vp(Math.max(sys.bottomRect.height, nav.bottomRect.height)));
          } catch (_) {}
        };
        updateAvoid();
        mainWindow.on('avoidAreaChange', () => updateAvoid());
      } catch (e) {
        hilog.warn(DOMAIN, 'HmInstaller', 'Window setup warning: %{public}s', String(e));
      }
    });
  }
}
