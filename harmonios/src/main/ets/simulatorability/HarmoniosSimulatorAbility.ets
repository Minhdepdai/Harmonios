import { AbilityConstant, Configuration, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { display, window } from '@kit.ArkUI';

const DOMAIN = 0x484d;
const TAG = 'HarmoniosSimulator';

export default class HarmoniosSimulatorAbility extends UIAbility {
  private localState: LocalStorage = new LocalStorage();
  private mainWindow: window.Window | undefined = undefined;
  private incomingWantSeq: number = 0;
  private readonly avoidAreaListener = (): void => { this.updateSafeArea(); };

  private pxToVp(px: number): number {
    try {
      const d = display.getDefaultDisplaySync();
      return (px * 160) / d.densityDPI;
    } catch (_) {
      return px / 3;
    }
  }

  private updateSafeArea(): void {
    const mainWindow = this.mainWindow;
    if (!mainWindow) return;
    try {
      const system = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_SYSTEM);
      const cutout = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_CUTOUT);
      const navigation = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_NAVIGATION_INDICATOR);
      const keyboard = mainWindow.getWindowAvoidArea(window.AvoidAreaType.TYPE_KEYBOARD);
      const topPx = Math.max(system.topRect.height, cutout.topRect.height);
      const leftPx = Math.max(system.leftRect.width, cutout.leftRect.width, navigation.leftRect.width);
      const bottomPx = Math.max(system.bottomRect.height, cutout.bottomRect.height, navigation.bottomRect.height,
        keyboard.bottomRect.height);
      const rightPx = Math.max(system.rightRect.width, cutout.rightRect.width, navigation.rightRect.width);
      this.localState.setOrCreate('safeTop', this.pxToVp(topPx));
      this.localState.setOrCreate('safeLeft', this.pxToVp(leftPx));
      this.localState.setOrCreate('safeBottom', this.pxToVp(bottomPx));
      this.localState.setOrCreate('safeRight', this.pxToVp(rightPx));
    } catch (error) {
      hilog.error(DOMAIN, TAG, 'Safe area update failed: %{public}s', String(error));
    }
  }

  private async updateSystemBars(colorMode?: number): Promise<void> {
    try {
      const mode = colorMode ?? this.context.resourceManager.getConfigurationSync().colorMode;
      const dark = mode === ConfigurationConstant.ColorMode.COLOR_MODE_DARK;
      if (dark || mode === ConfigurationConstant.ColorMode.COLOR_MODE_LIGHT) {
        this.localState.setOrCreate('guestInterfaceStyle', dark ? 2 : 1);
      }
      const mainWindow = this.mainWindow;
      if (!mainWindow) return;
      await mainWindow.setWindowSystemBarProperties({
        statusBarColor: '#00000000',
        statusBarContentColor: '#FFFFFF'
      });
    } catch (error) {
      hilog.error(DOMAIN, TAG, 'System bar update failed: %{public}s', String(error));
    }
  }

  onConfigurationUpdate(newConfig: Configuration): void {
    this.updateSystemBars(newConfig.colorMode);
    this.updateSafeArea();
  }

  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    hilog.info(DOMAIN, TAG, 'HarmoniosSimulatorAbility onCreate: %{public}s', JSON.stringify(want.parameters));
    this.localState.setOrCreate('simulatorWant', want);
    this.localState.setOrCreate('simulatorWantSeq', ++this.incomingWantSeq);
    this.localState.setOrCreate('simulatorActive', true);
    this.updateSystemBars();
  }

  onNewWant(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    hilog.info(DOMAIN, TAG, 'HarmoniosSimulatorAbility onNewWant: %{public}s', JSON.stringify(want.parameters));
    this.localState.setOrCreate('simulatorWant', want);
    this.localState.setOrCreate('simulatorWantSeq', ++this.incomingWantSeq);
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    hilog.info(DOMAIN, TAG, 'HarmoniosSimulatorAbility onWindowStageCreate');
    try {
      const mainWindow = windowStage.getMainWindowSync();
      this.mainWindow = mainWindow;
      mainWindow.on('avoidAreaChange', this.avoidAreaListener);
      mainWindow.setWindowKeepScreenOn(true).catch(() => {});
      mainWindow.setWindowSystemBarEnable([]).catch(() => {});
      mainWindow.setWindowLayoutFullScreen(true).then(() => {
        this.updateSafeArea();
        this.updateSystemBars();
      }).catch((error: Error) => {
        hilog.error(DOMAIN, TAG, 'Immersive layout failed: %{public}s', String(error));
      });
      this.updateSafeArea();
    } catch (_) {}
    windowStage.loadContent('pages/SimulatorRunner', this.localState, (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'Failed to load SimulatorRunner: %{public}s', JSON.stringify(err));
        return;
      }
      this.updateSafeArea();
      this.updateSystemBars();
    });
  }

  onWindowStageDestroy(): void {
    this.mainWindow?.off('avoidAreaChange', this.avoidAreaListener);
    this.mainWindow = undefined;
  }

  onForeground(): void {
    this.localState.setOrCreate('simulatorActive', true);
  }

  onBackground(): void {
    this.localState.setOrCreate('simulatorActive', false);
  }
}
