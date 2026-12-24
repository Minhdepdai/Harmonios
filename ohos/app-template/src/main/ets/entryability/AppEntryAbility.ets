import { AbilityConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0xD004C21;
const TAG = 'AppEntryAbility';
const DEFAULT_BUNDLE_ID = 'com.harmonios.lite.default';
const DEFAULT_RENDER_SCALE = 0.62;

/**
 * Standalone iOS app host ability (`launchType: "specified"`).
 * Each `bundleId` gets its own `LocalStorage` and immersive, edge-mistouch-protected window.
 */
export default class AppEntryAbility extends UIAbility {
  private instanceStorage: LocalStorage = new LocalStorage();

  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    this.syncWantParams(want);
  }

  onNewWant(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    this.syncWantParams(want);
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.getMainWindow().then((mainWindow: window.Window) => {
      this.configureImmersiveWindow(mainWindow);
    }).catch((err: Error) => {
      hilog.warn(DOMAIN, TAG, 'getMainWindow failed: %{public}s', err.message);
    });

    windowStage.loadContent('pages/StandalonePage', this.instanceStorage, (err) => {
      if (err && err.code) {
        hilog.error(DOMAIN, TAG, 'Failed to load StandalonePage: %{public}s', err.message);
        return;
      }
      hilog.info(DOMAIN, TAG, 'Loaded StandalonePage for bundleId=%{public}s',
        this.instanceStorage.get<string>('bundleId') ?? DEFAULT_BUNDLE_ID);
    });
  }

  private syncWantParams(want: Want): void {
    const params = want.parameters;
    const bundleId =
      params && typeof params['bundleId'] === 'string' && (params['bundleId'] as string).trim().length > 0
        ? (params['bundleId'] as string).trim()
        : DEFAULT_BUNDLE_ID;
    const appRoot =
      params && typeof params['appRoot'] === 'string' && (params['appRoot'] as string).trim().length > 0
        ? (params['appRoot'] as string).trim()
        : `${this.context.filesDir}/apps/${bundleId}`;
    const rawScale = params ? params['renderScale'] : undefined;
    const renderScale =
      typeof rawScale === 'number' && rawScale >= 0.4 && rawScale <= 1.0
        ? rawScale
        : DEFAULT_RENDER_SCALE;
    const executable =
      params && typeof params['executable'] === 'string' && (params['executable'] as string).trim().length > 0
        ? (params['executable'] as string).trim()
        : '';

    this.instanceStorage.setOrCreate('bundleId', bundleId);
    this.instanceStorage.setOrCreate('appRoot', appRoot);
    this.instanceStorage.setOrCreate('renderScale', renderScale);
    this.instanceStorage.setOrCreate('executable', executable);
  }

  private configureImmersiveWindow(mainWindow: window.Window): void {
    // Immersive full-screen layout
    mainWindow.setWindowLayoutFullScreen(true).catch((err: Error) => {
      hilog.warn(DOMAIN, TAG, 'setWindowLayoutFullScreen failed: %{public}s', err.message);
    });
    mainWindow.setWindowSystemBarEnable([]).catch((err: Error) => {
      hilog.warn(DOMAIN, TAG, 'setWindowSystemBarEnable failed: %{public}s', err.message);
    });

    // Edge anti-mistouch: disable system edge swipe-back gesture inside standalone iOS apps
    try {
      mainWindow.setGestureBackEnabled(false);
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'setGestureBackEnabled(false) unavailable: %{public}s', String(err));
    }
  }
}
