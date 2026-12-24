export interface NativeStandaloneConfig {
  bundleId: string;
  appRoot: string;
  sharedCachePath: string;
  iosRootPath: string;
  renderScale?: number;
  width?: number;
  height?: number;
  dpr?: number;
  ppi?: number;
}

export interface NativeStartResult {
  ok: boolean;
  handle: number;
  code: number;
  vkPrewarmed: boolean;
  isKirin9000S: boolean;
}

export interface NativeHudStats {
  fps: number;
  rssMb: number;
  memAvailMb: number;
  swapUsedMb: number;
  procs: number;
}

export const startStandaloneApp: (config: NativeStandaloneConfig) => NativeStartResult;
export const attachSurface: (
  handle: number,
  surfaceId: string,
  w: number,
  h: number,
  dpr: number,
  ppi: number
) => boolean;
export const sendTouch: (
  handle: number,
  action: number,
  pointerId: number,
  x: number,
  y: number,
  timestampNs?: number
) => boolean;
export const getHudStats: () => NativeHudStats;
export const launchGuest: (handle: number, binaryPath: string) => boolean;
export const onBackground: (handle: number) => number;
