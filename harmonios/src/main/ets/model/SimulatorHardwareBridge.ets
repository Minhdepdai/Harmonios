import { abilityAccessCtrl, common, Permissions } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';
import { access } from '@kit.ConnectivityKit';
import { geoLocationManager } from '@kit.LocationKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { sensor } from '@kit.SensorServiceKit';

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
  locationGranted: boolean;
  bluetoothCbState: number;
  bluetoothPoweredOn: boolean;
}

export interface HostLocationFix {
  latitude: number;
  longitude: number;
  altitude: number;
  accuracy: number;
  speed: number;
  direction: number;
  timestampMs: number;
  city: string;
  state: string;
  country: string;
  countryCode: string;
  subLocality: string;
  street: string;
  postalCode: string;
}

type BluetoothStateListener = (cbState: number, poweredOn: boolean) => void;
type LocationFixListener = (fix: HostLocationFix) => void;
type OrientationListener = (orientation: number) => void;
type MotionListener = (ax: number, ay: number, az: number, gx: number, gy: number, gz: number) => void;

class SimulatorHardwareBridgeImpl {
  private activeWindow: window.Window | undefined = undefined;
  private lastAppliedBrightness: number = -1;
  private lastAppliedBrightnessSeq: number = 0;
  private micGranted: boolean = false;
  private btGranted: boolean = false;
  private locGranted: boolean = false;
  private btCbState: number = CB_STATE_POWERED_ON;
  private btPoweredOn: boolean = true;
  private btListener: BluetoothStateListener | undefined = undefined;
  private btSubscribed: boolean = false;
  private locListener: LocationFixListener | undefined = undefined;
  private locSubscribed: boolean = false;
  private lastGeocodedLat: number = 0;
  private lastGeocodedLon: number = 0;
  private hasGeocoded: boolean = false;
  private lastFix: HostLocationFix | undefined = undefined;
  private accelSubscribed: boolean = false;
  private gyroSubscribed: boolean = false;
  private orientListener: OrientationListener | undefined = undefined;
  private motionListener: MotionListener | undefined = undefined;
  private lastOrientation: number = 0;
  private filteredAx: number = 0;
  private filteredAy: number = 0;
  private filteredAz: number = 0;
  private hasFilteredAccel: boolean = false;
  private pendingOrientation: number = 0;
  private pendingOrientationSinceMs: number = 0;
  private lastAx: number = 0;
  private lastAy: number = -1;
  private lastAz: number = 0;
  private lastGx: number = 0;
  private lastGy: number = 0;
  private lastGz: number = 0;
  private lastMotionEmitMs: number = 0;

  private readonly onAccelData = (data: sensor.AccelerometerResponse): void => {
    const g = 9.80665;
    const rawAx = data.x / g;
    const rawAy = data.y / g;
    const rawAz = data.z / g;
    if (!this.hasFilteredAccel) {
      this.filteredAx = rawAx;
      this.filteredAy = rawAy;
      this.filteredAz = rawAz;
      this.hasFilteredAccel = true;
    } else {
      const alpha = 0.2;
      this.filteredAx += alpha * (rawAx - this.filteredAx);
      this.filteredAy += alpha * (rawAy - this.filteredAy);
      this.filteredAz += alpha * (rawAz - this.filteredAz);
    }
    this.lastAx = rawAx;
    this.lastAy = rawAy;
    this.lastAz = rawAz;
    const ax = this.filteredAx;
    const ay = this.filteredAy;
    const az = this.filteredAz;
    const derived = this.deriveDeviceOrientation(ax, ay, az);
    if (derived !== 0 && derived !== this.lastOrientation) {
      const now = Date.now();
      if (derived !== this.pendingOrientation) {
        this.pendingOrientation = derived;
        this.pendingOrientationSinceMs = now;
      } else if (now - this.pendingOrientationSinceMs >= 180) {
        this.lastOrientation = derived;
        this.pendingOrientation = 0;
        hilog.info(DOMAIN, TAG, 'Orientation changed -> %{public}d (ax=%{public}s ay=%{public}s az=%{public}s)', derived, ax.toFixed(2), ay.toFixed(2), az.toFixed(2));
        this.orientListener?.(derived);
      }
    } else {
      this.pendingOrientation = 0;
    }
    this.emitMotionIfDue();
  };

  private readonly onGyroData = (data: sensor.GyroscopeResponse): void => {
    this.lastGx = data.x;
    this.lastGy = data.y;
    this.lastGz = data.z;
    this.emitMotionIfDue();
  };

  private deriveDeviceOrientation(ax: number, ay: number, az: number): number {
    const absX = Math.abs(ax);
    const absY = Math.abs(ay);
    const absZ = Math.abs(az);
    if (absZ > 0.90 && absX < 0.25 && absY < 0.25) {
      return az > 0 ? 5 : 6; // face up / face down
    }
    if (absY >= absX * 1.15 && absY > 0.45) {
      return ay > 0 ? 1 : 2; // portrait / portrait upside down
    }
    if (absX >= absY * 1.15 && absX > 0.45) {
      return ax > 0 ? 3 : 4; // landscape right / landscape left
    }
    return 0;
  }

  private emitMotionIfDue(): void {
    const now = Date.now();
    if (now - this.lastMotionEmitMs < 50) {
      return;
    }
    this.lastMotionEmitMs = now;
    this.motionListener?.(this.lastAx, this.lastAy, this.lastAz, this.lastGx, this.lastGy, this.lastGz);
  }

  startMotionSensors(onOrientation: OrientationListener, onMotion: MotionListener): void {
    this.orientListener = onOrientation;
    this.motionListener = onMotion;
    if (!this.accelSubscribed) {
      try {
        sensor.on(sensor.SensorId.ACCELEROMETER, this.onAccelData, { interval: 50000000 });
        this.accelSubscribed = true;
      } catch (err) {
        hilog.warn(DOMAIN, TAG, 'ACCELEROMETER unavailable: %{public}s', String(err));
      }
    }
    if (!this.gyroSubscribed) {
      try {
        sensor.on(sensor.SensorId.GYROSCOPE, this.onGyroData, { interval: 50000000 });
        this.gyroSubscribed = true;
      } catch (err) {
        hilog.warn(DOMAIN, TAG, 'GYROSCOPE unavailable: %{public}s', String(err));
      }
    }
  }

  stopMotionSensors(): void {
    this.orientListener = undefined;
    this.motionListener = undefined;
    if (this.accelSubscribed) {
      try {
        sensor.off(sensor.SensorId.ACCELEROMETER, this.onAccelData);
      } catch (_) {}
      this.accelSubscribed = false;
    }
    if (this.gyroSubscribed) {
      try {
        sensor.off(sensor.SensorId.GYROSCOPE, this.onGyroData);
      } catch (_) {}
      this.gyroSubscribed = false;
    }
  }

  private readonly onHostBtStateChange = (state: access.BluetoothState): void => {
    this.updateBluetoothFromHostState(state);
  };

  private readonly onHostLocationChange = (loc: geoLocationManager.Location): void => {
    this.handleHostLocation(loc);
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
      hilog.info(DOMAIN, TAG, 'Applied guest brightness %{public}f (seq=%{public}d)', clamped, seq);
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
      'ohos.permission.APPROXIMATELY_LOCATION',
      'ohos.permission.LOCATION',
    ];
    try {
      const atManager = abilityAccessCtrl.createAtManager();
      const res = await atManager.requestPermissionsFromUser(ctx, perms);
      const auth = res.authResults ?? [];
      this.micGranted = auth.length > 0 && auth[0] === 0;
      this.btGranted = auth.length > 1 && auth[1] === 0;
      this.locGranted = (auth.length > 2 && auth[2] === 0) || (auth.length > 3 && auth[3] === 0);
      hilog.info(DOMAIN, TAG, 'Hardware permissions: mic=%{public}s bt=%{public}s loc=%{public}s',
        String(this.micGranted), String(this.btGranted), String(this.locGranted));
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'requestPermissionsFromUser failed: %{public}s', String(err));
    }
    this.refreshHostBluetoothState();
    return {
      microphoneGranted: this.micGranted,
      bluetoothGranted: this.btGranted,
      locationGranted: this.locGranted,
      bluetoothCbState: this.btCbState,
      bluetoothPoweredOn: this.btPoweredOn,
    };
  }

  startLocationObserver(listener: LocationFixListener): void {
    this.locListener = listener;
    if (!this.locGranted) {
      hilog.info(DOMAIN, TAG, 'Host location permission not granted; skipping LocationKit observer');
      return;
    }
    try {
      if (!geoLocationManager.isLocationEnabled()) {
        hilog.info(DOMAIN, TAG, 'Host location services disabled');
        return;
      }
    } catch (_) {}

    // Immediately deliver cached last known location if available.
    try {
      const last = geoLocationManager.getLastLocation();
      if (last && Number.isFinite(last.latitude) && Number.isFinite(last.longitude)) {
        this.handleHostLocation(last);
      }
    } catch (_) {}

    // Request a fresh fix asynchronously.
    try {
      const req: geoLocationManager.SingleLocationRequest = {
        locatingPriority: geoLocationManager.LocatingPriority.PRIORITY_LOCATING_SPEED,
        locatingTimeoutMs: 10000,
      };
      geoLocationManager.getCurrentLocation(req).then((loc: geoLocationManager.Location) => {
        this.handleHostLocation(loc);
      }).catch((err: Error) => {
        hilog.warn(DOMAIN, TAG, 'getCurrentLocation failed: %{public}s', err?.message ?? String(err));
      });
    } catch (err) {
      hilog.warn(DOMAIN, TAG, 'getCurrentLocation call error: %{public}s', String(err));
    }

    if (!this.locSubscribed) {
      try {
        const subReq: geoLocationManager.ContinuousLocationRequest = {
          interval: 15,
          locationScenario: geoLocationManager.UserActivityScenario.DAILY_LIFE_SERVICE,
        };
        geoLocationManager.on('locationChange', subReq, this.onHostLocationChange);
        this.locSubscribed = true;
      } catch (err) {
        hilog.warn(DOMAIN, TAG, 'locationChange subscribe failed: %{public}s', String(err));
      }
    }
  }

  stopLocationObserver(): void {
    this.locListener = undefined;
    if (this.locSubscribed) {
      try {
        geoLocationManager.off('locationChange', this.onHostLocationChange);
      } catch (_) {}
      this.locSubscribed = false;
    }
  }

  private handleHostLocation(loc: geoLocationManager.Location): void {
    if (!Number.isFinite(loc.latitude) || !Number.isFinite(loc.longitude)) {
      return;
    }
    const prev = this.lastFix;
    const fix: HostLocationFix = {
      latitude: loc.latitude,
      longitude: loc.longitude,
      altitude: Number.isFinite(loc.altitude) ? loc.altitude : 0,
      accuracy: Number.isFinite(loc.accuracy) && loc.accuracy > 0 ? loc.accuracy : 15,
      speed: Number.isFinite(loc.speed) ? loc.speed : 0,
      direction: Number.isFinite(loc.direction) ? loc.direction : -1,
      timestampMs: Number.isFinite(loc.timeStamp) && loc.timeStamp > 0 ? loc.timeStamp : Date.now(),
      city: prev?.city ?? '',
      state: prev?.state ?? '',
      country: prev?.country ?? '',
      countryCode: prev?.countryCode ?? '',
      subLocality: prev?.subLocality ?? '',
      street: prev?.street ?? '',
      postalCode: prev?.postalCode ?? '',
    };
    this.lastFix = fix;
    hilog.info(DOMAIN, TAG, 'Host location fix: lat=%{public}f lon=%{public}f acc=%{public}f',
      fix.latitude, fix.longitude, fix.accuracy);
    this.locListener?.(fix);

    const moved = !this.hasGeocoded ||
      Math.abs(fix.latitude - this.lastGeocodedLat) > 0.004 ||
      Math.abs(fix.longitude - this.lastGeocodedLon) > 0.004;
    if (moved) {
      this.lastGeocodedLat = fix.latitude;
      this.lastGeocodedLon = fix.longitude;
      this.hasGeocoded = true;
      try {
        if (geoLocationManager.isGeocoderAvailable()) {
          geoLocationManager.getAddressesFromLocation({
            latitude: fix.latitude,
            longitude: fix.longitude,
            maxItems: 1,
          }).then((addrs: Array<geoLocationManager.GeoAddress>) => {
            if (!addrs || addrs.length === 0) return;
            const a = addrs[0];
            const updated: HostLocationFix = {
              latitude: fix.latitude,
              longitude: fix.longitude,
              altitude: fix.altitude,
              accuracy: fix.accuracy,
              speed: fix.speed,
              direction: fix.direction,
              timestampMs: fix.timestampMs,
              city: a.locality ?? a.subAdministrativeArea ?? a.administrativeArea ?? '',
              state: a.administrativeArea ?? '',
              country: a.countryName ?? '',
              countryCode: a.countryCode ?? '',
              subLocality: a.subLocality ?? '',
              street: a.roadName ?? a.placeName ?? '',
              postalCode: a.postalCode ?? '',
            };
            this.lastFix = updated;
            hilog.info(DOMAIN, TAG, 'Host reverse geocode: city=%{public}s state=%{public}s country=%{public}s (%{public}s)',
              updated.city, updated.state, updated.country, updated.countryCode);
            this.locListener?.(updated);
          }).catch((err: Error) => {
            hilog.warn(DOMAIN, TAG, 'getAddressesFromLocation failed: %{public}s', err?.message ?? String(err));
          });
        }
      } catch (_) {}
    }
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
