import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0x484d;

export default class InstallerAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET);
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
    const autoIpa = want?.parameters?.['autoInstallIpa'] as string | undefined;
    if (autoIpa && autoIpa.length > 0) {
      AppStorage.setOrCreate('autoInstallIpa', autoIpa);
    }
    hilog.info(DOMAIN, 'HmInstaller', 'InstallerAbility onCreate');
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
