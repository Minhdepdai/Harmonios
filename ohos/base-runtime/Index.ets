import nativeLite, {
  NativeHudStats,
  NativeStandaloneConfig,
  NativeStartResult
} from 'libharmonios_lite.so';

export type StandaloneAppConfig = NativeStandaloneConfig;
export type StandaloneStartResult = NativeStartResult;
export type HudStats = NativeHudStats;

export enum LiteTouchAction {
  DOWN = 0,
  UP = 1,
  MOVE = 2,
  CANCEL = 3
}

/**
 * Shared ArkTS bridge over `libharmonios_lite.so` (single-process Rust runtime + N-API shim).
 * Exposed by the `base_runtime` HSP so all standalone iOS apps share one native binary & runtime.
 */
export class LiteRuntimeBridge {
  static startStandaloneApp(config: StandaloneAppConfig): StandaloneStartResult {
    return nativeLite.startStandaloneApp(config);
  }

  static attachSurface(
    handle: number,
    surfaceId: string,
    width: number,
    height: number,
    dpr: number,
    ppi: number
  ): boolean {
    return nativeLite.attachSurface(handle, surfaceId, width, height, dpr, ppi);
  }

  static sendTouch(
    handle: number,
    action: LiteTouchAction | number,
    pointerId: number,
    x: number,
    y: number,
    timestampNs: number = Date.now() * 1_000_000
  ): boolean {
    return nativeLite.sendTouch(handle, action, pointerId, x, y, timestampNs);
  }

  static getHudStats(): HudStats {
    return nativeLite.getHudStats();
  }

  static launchGuest(handle: number, binaryPath: string): boolean {
    return nativeLite.launchGuest(handle, binaryPath);
  }

  static onBackground(handle: number): number {
    return nativeLite.onBackground(handle);
  }
}
