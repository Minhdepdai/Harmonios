import { abilityAccessCtrl, common, Permissions } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';
import { access } from '@kit.ConnectivityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';

const DOMAIN = 0x484d;
const TAG = 'HarmoniosHwBridge';

// Apple CoreBluetooth CBManagerState values
export const CB_STATE_UNKNOWN = 0;
export const CB_STATE_RESETTING = 1;
export const CB_STATE_UNSUPPORTED = 2;
export const CB_STATE_UNAUTHORIZED = 3;
export const CB_STATE_POWERED_OFF = 4;
export const CB_STATE_POWERED_ON = 5;

export interface HardwarePermissionState {
  microphoneGranted: boolean;
  bluetoothGranted: boolean;
  bluetoothCbState: number;
  bluetoothPoweredOn: boolean;
}

type BluetoothStateListener = (cbState: number, poweredOn: boolean) => void;

class SimulatorHardwareBridgeImpl {
  private activeWindow: window.Window | undefined = undefined;
  private lastAppliedBrightness: number = -1;
  private lastAppliedBrightnessSeq: number = 0;
  private micGranted: boolean = false;
  private btGranted: boolean = false;
  private btCbState: number = CB_STATE_POWERED_ON;
  private btPoweredOn: boolean = true;
  private btListener: BluetoothStateListener | undefined = undefined;
  private btSubscribed: boolean = false;

  private readonly onHostBtStateChange = (state: access.BluetoothState): void => {
    this.updateBluetoothFromHostState(state);
  };

  attachWindow(win: window.Window): void {
    this.activeWindow = win;
    this.lastAppliedBrightness = -1;
  }

  detachWindow(win: window.Window): void {
    if (this.activeWindow === win) {
      try {
        // Restore follow-system brightness when leaving the simulator window.
        win.setWindowBrightness(-1).catch(() => {});
      } catch (_) {}
      this.activeWindow = undefined;
      this.lastAppliedBrightness = -1;
    }
  }

  /**
   * Apply a guest iOS brightness value (`0.0..=1.0`) to the HarmonyOS simulator window
   * via `window.setWindowBrightness()`. Deduplicated by sequence number and epsilon.
   */
  applyGuestBrightness(brightness: number, seq: number): void {
    if (!Number.isFinite(brightness)) {
      return;
    }
    if (seq > 0 && seq === this.lastAppliedBrightnessSeq) {
      return;
    }
    const clamped = Math.max(0.01, Math.min(1.0, brightness));
    if (this.lastAppliedBrightness >= 0 && Math.abs(clamped - this.lastAppliedBrightness) < 0.005) {
      this.lastAppliedBrightnessSeq = seq;
      return;
    }
    const win = this.activeWindow;
    if (!win) {
      return;
    }
    this.lastAppliedBrightness = clamped;
    this.lastAppliedBrightnessSeq = seq;
    win.setWindowBrightness(clamped).then(() => {
      hilog.info(DOMAIN, TAG, 'Applied guest brightness %{public}.3f (seq=%{public}d)', clamped, seq);
    }).catch((err: Error) => {
      hilog.warn(DOMAIN, TAG, 'setWindowBrightness failed: %{public}s', err?.message ?? String(err));
    });
  }

  /**
   * Request runtime HarmonyOS permissions for Microphone (`ohos.permission.MICROPHONE`)
   * and Bluetooth (`ohos.permission.ACCESS_BLUETOOTH`), then sample host Bluetooth state.
   */
  async requestHardwarePermissions(ctx: common.UIAbilityContext): Promise<HardwarePermissionState> {
    const perms: Array<Permissions> = [
      'ohos.permission.MICROPHONE',
      'ohos.permission.ACCESS_BLUETOOTH',
    ];
    try {
      const atManager = abilityAccessCtrl.createAtManager();
      const res = await atManager.requestPermissionsFromUser(ctx, perms);
      const auth = res.authResults ?? [];
      this.micGranted = auth.length > 0 && auth[0] === 0;
      this.btGranted = auth.length > 1 && auth[1] === 0;
      hilog.info(DOMAIN, TAG, 'Hardware permissions: mic=%{public}s bt=%{public}s',
        String(this.micGranted), String(this.btGranted));
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'requestPermissionsFromUser failed: %{public}s', String(err));
    }
    this.refreshHostBluetoothState();
    return {
      microphoneGranted: this.micGranted,
      bluetoothGranted: this.btGranted,
      bluetoothCbState: this.btCbState,
      bluetoothPoweredOn: this.btPoweredOn,
    };
  }

  startBluetoothObserver(listener: BluetoothStateListener): void {
    this.btListener = listener;
    this.refreshHostBluetoothState();
    if (!this.btSubscribed) {
      try {
        access.on('stateChange', this.onHostBtStateChange);
        this.btSubscribed = true;
      } catch (err) {
        hilog.warn(DOMAIN, TAG, 'Bluetooth stateChange subscribe failed: %{public}s', String(err));
      }
    }
  }

  stopBluetoothObserver(): void {
    this.btListener = undefined;
    if (this.btSubscribed) {
      try {
        access.off('stateChange', this.onHostBtStateChange);
      } catch (_) {}
      this.btSubscribed = false;
    }
  }

  refreshHostBluetoothState(): void {
    try {
      const st = access.getState();
      this.updateBluetoothFromHostState(st);
      return;
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'access.getState failed: %{public}s', String(err));
    }
    if (!this.btGranted) {
      this.btCbState = CB_STATE_UNAUTHORIZED;
      this.btPoweredOn = false;
      this.btListener?.(this.btCbState, this.btPoweredOn);
      return;
    }
    // Fallback to PoweredOn virtual controller when host query is unavailable.
    this.btCbState = CB_STATE_POWERED_ON;
    this.btPoweredOn = true;
    this.btListener?.(this.btCbState, this.btPoweredOn);
  }

  private updateBluetoothFromHostState(state: access.BluetoothState): void {
    const poweredOn =
      state === access.BluetoothState.STATE_ON ||
      state === access.BluetoothState.STATE_BLE_ON;
    this.btPoweredOn = poweredOn;
    if (poweredOn) {
      this.btCbState = CB_STATE_POWERED_ON;
    } else if (
      state === access.BluetoothState.STATE_TURNING_ON ||
      state === access.BluetoothState.STATE_BLE_TURNING_ON ||
      state === access.BluetoothState.STATE_TURNING_OFF ||
      state === access.BluetoothState.STATE_BLE_TURNING_OFF
    ) {
      this.btCbState = CB_STATE_RESETTING;
    } else {
      this.btCbState = CB_STATE_POWERED_OFF;
    }
    this.btListener?.(this.btCbState, this.btPoweredOn);
  }
}

export const simulatorHardwareBridge = new SimulatorHardwareBridgeImpl();
