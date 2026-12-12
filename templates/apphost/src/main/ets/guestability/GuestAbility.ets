import { AbilityConstant, Configuration, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { display, window } from '@kit.ArkUI';
import { BenchmarkTrace } from '../BenchmarkTrace';

const DOMAIN = 0x484d;
const TAG = 'HarmoniosSpecified';

export default class HarmoniosSpecifiedAbility extends UIAbility {
  private localState: LocalStorage = new LocalStorage();
  private mainWindow: window.Window | undefined = undefined;
  private benchmark?: BenchmarkTrace;
  private incomingWantSeq: number = 0;
  private readonly avoidAreaListener = (): void => { this.updateSafeArea(); };

  // px -> vp without relying on window.getUIContext(), which can be unavailable
  // while the host window is in an abnormal state during guest bring-up.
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
      hilog.info(DOMAIN, TAG, 'Safe area updated px: top=%{public}d bottom=%{public}d left=%{public}d right=%{public}d',
        topPx, bottomPx, leftPx, rightPx);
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
      const foreground = dark ? '#EDF5F7' : '#162C35';
      await mainWindow.setWindowSystemBarProperties({
        statusBarColor: '#00000000',
        navigationBarColor: '#00000000',
        statusBarContentColor: foreground,
        navigationBarContentColor: foreground
      });
    } catch (error) {
      hilog.error(DOMAIN, TAG, 'System bar update failed: %{public}s', String(error));
    }
  }

  onConfigurationUpdate(newConfig: Configuration): void {
    this.updateSystemBars(newConfig.colorMode);
    this.updateSafeArea();
  }

  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    this.benchmark = BenchmarkTrace.begin(this.context, String(want.parameters?.benchmarkRun ?? ''));
    this.benchmark?.mark('ability-created');
    if (this.benchmark) this.localState.setOrCreate('benchmarkTrace', this.benchmark);
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onCreate: uri=%{public}s params=%{public}s',
      want.uri ?? '', JSON.stringify(want.parameters));
    this.localState.setOrCreate('currentAppWant', want);
    this.localState.setOrCreate('incomingWantSeq', ++this.incomingWantSeq);
    this.localState.setOrCreate('guestActive', true);
    this.updateSystemBars();
  }

  onDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onDestroy');
  }

  onNewWant(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onNewWant: uri=%{public}s params=%{public}s',
      want.uri ?? '', JSON.stringify(want.parameters));
    this.localState.setOrCreate('currentAppWant', want);
    this.localState.setOrCreate('incomingWantSeq', ++this.incomingWantSeq);
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onWindowStageCreate');
    try {
      const mainWindow = windowStage.getMainWindowSync();
      this.mainWindow = mainWindow;
      mainWindow.on('avoidAreaChange', this.avoidAreaListener);
      mainWindow.setWindowKeepScreenOn(true).catch(() => {
        hilog.warn(DOMAIN, TAG, 'Could not keep the runtime window awake');
      });
      mainWindow.setWindowLayoutFullScreen(true).then(() => {
        this.updateSafeArea();
        this.updateSystemBars();
      }).catch((error: Error) => {
        hilog.error(DOMAIN, TAG, 'Immersive layout failed: %{public}s', String(error));
      });
      this.updateSafeArea();
    } catch (_) {}
    windowStage.loadContent('pages/AppRunner', this.localState, (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'Failed to load AppRunner: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, TAG, 'Succeeded in loading AppRunner.');
      this.updateSafeArea();
      this.updateSystemBars();
    });
  }

  onWindowStageDestroy(): void {
    this.mainWindow?.off('avoidAreaChange', this.avoidAreaListener);
    this.mainWindow = undefined;
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onWindowStageDestroy');
  }

  onForeground(): void {
    this.benchmark?.mark('foreground');
    this.updateSystemBars();
    this.updateSafeArea();
    this.localState.setOrCreate('guestActive', true);
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onForeground');
  }

  onBackground(): void {
    this.benchmark?.mark('background');
    // Visibility belongs to this Ability. Managed guests keep their workers,
    // timers and network running when another guest becomes foreground.
    this.localState.setOrCreate('guestActive', false);
    hilog.info(DOMAIN, TAG, 'HarmoniosSpecifiedAbility onBackground');
  }
}
