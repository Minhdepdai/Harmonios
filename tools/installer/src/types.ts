export type InstallerStep =
  | "device"
  | "environment"
  | "download"
  | "firmware"
  | "runtime"
  | "install";
export type InstallerTabId = "setup" | "apps" | "firmware" | "signing";

export interface DataDirInfo {
  dataDir: string;
  defaultDataDir: string;
  isCustom: boolean;
  existingBytes: number;
  existingItems: number;
}

export interface FirmwareCatalogItem {
  id: string;
  title: string;
  version: string;
  build: string;
  device: string;
  sizeLabel: string;
  recommended: boolean;
  ipswUrl: string;
  filename: string;
  downloadDir?: string;
  targetPath?: string;
  downloadedBytes?: number;
  partialBytes?: number;
  localCacheReady: boolean;
  localDataPackReady: boolean;
  /** libhm_ioscache.so already generated from an iOS image on this computer */
  ioscacheReady?: boolean;
  downloadedPath: string | null;
  description: string;
}

export function createDemoFirmwareCatalog(): FirmwareCatalogItem[] {
  return [
    {
      id: "ios-27.0-24A437",
      title: "iOS 27.0",
      version: "27.0",
      build: "24A437",
      device: "iPhone 14 Plus (iPhone14,8)",
      sizeLabel: "10.5 GB",
      recommended: true,
      ipswUrl:
        "https://updates.cdn-apple.com/2026FallFCS/5a9846a4-a676-4a3a-baa3-e8aa88bbe6bc/iPhone14,8_27.0_24A437_Restore.ipsw",
      filename: "iPhone14,8_27.0_24A437_Restore.ipsw",
      downloadDir: "~/.harmonios-installer/downloads",
      targetPath: "~/.harmonios-installer/downloads/iPhone14,8_27.0_24A437_Restore.ipsw",
      downloadedBytes: 0,
      partialBytes: 0,
      localCacheReady: true,
      localDataPackReady: true,
      downloadedPath: null,
      description: "当前 Harmonios 已验证的 iOS 27 官方系统镜像（Apple CDN 直连）",
    },
  ];
}

export interface DeviceInfo {
  target: string;
  model: string;
  osVersion: string;
  udid: string;
  connection: "usb" | "wifi" | string;
  hostInstalled: boolean;
  hostPid: number | null;
}

export interface InstalledGuestApp {
  name: string;
  bundleId: string;
  moduleName: string;
  abilityName: string;
  version: string;
}

export interface CheckItem {
  id: string;
  label: string;
  ok: boolean;
  status: "ok" | "warn" | "missing" | string;
  detail: string;
}

export interface ToolchainPaths {
  hdc: string | null;
  hapSignToolJar: string | null;
  java: string | null;
  ipswCli: string | null;
  launcherTemplateHap: string | null;
  runtimeTemplateHsp: string | null;
  ioscacheTemplateHsp: string | null;
  guestTemplateHap: string | null;
}

export interface SimulatorRuntimeInfo {
  path: string;
  version: string;
  build: string;
  hasFonts: boolean;
  hasMetallib: boolean;
  hasSfsymbols: boolean;
}

export interface ProfileInspection {
  path: string;
  bundleName: string;
  profileType: string;
  udids: string[];
  validFrom: number | null;
  validTo: number | null;
  deviceAuthorized: boolean | null;
}

export interface ModuleVersionStatus {
  module: string;
  installed: boolean;
  deviceVersionCode: number | null;
  bundledVersionCode: number | null;
  deviceVersionName: string;
  bundledVersionName: string;
  deviceBuildHash: string;
  bundledBuildHash: string;
  updateAvailable: boolean;
  reason: string;
}

export interface EnvironmentReport {
  target: string;
  bundleName: string;
  deviceUdid: string;
  deviceModel: string;
  deviceOs: string;
  deviceFreeBytes?: number | null;
  versionCode: number | null;
  deviceFingerprint: string;
  localCertFingerprint: string;
  signatureMismatch: boolean;
  launcherVersion: ModuleVersionStatus;
  runtimeVersion: ModuleVersionStatus;
  ioscacheVersion: ModuleVersionStatus;
  runtimeUpdateAvailable: boolean;
  ioscacheUpdateAvailable: boolean;
  /** libhm_ioscache.so generated from the iOS image exists on this computer */
  localIoscacheReady: boolean;
  readyForBaseInstall: boolean;
  readyForIpaInstall: boolean;
  hostChecks: CheckItem[];
  deviceChecks: CheckItem[];
  toolchain: ToolchainPaths;
  simulators: SimulatorRuntimeInfo[];
  profile: ProfileInspection | null;
  installedApps: InstalledGuestApp[];
  iosCachePath: string | null;
  cacheDataPackPath: string | null;
}

export interface SigningProfileItem {
  id: string;
  name: string;
  source: string;
  bundleName: string;
  fingerprint: string;
  keystoreFile: string;
  keystorePwd: string;
  keyAlias: string;
  keyPwd: string;
  appCertFile: string;
  profileFile: string;
  passwordIsDevecoEncrypted: boolean;
  needsPassword: boolean;
  active: boolean;
  matchesDevice: boolean;
  deviceAuthorized: boolean | null;
}

export interface InspectedAppPackage {
  sourcePath: string;
  sourceKind: "ipa" | "tipa" | "app" | string;
  name: string;
  bundleId: string;
  version: string;
  minimumOs: string;
  executable: string;
  sha256: string;
  architecture: string;
  platform: string;
  platformSupported: boolean;
  encrypted: boolean;
  sizeBytes: number;
  sizeLabel: string;
  iconDataUri: string | null;
  warnings: string[];
  blockers: string[];
  installable: boolean;
}

export interface IpswSummary {
  path: string;
  productVersion: string;
  buildVersion: string;
  systemOsMember: string | null;
  rootfsMember: string | null;
  ramdiskMember: string | null;
  fileSize: number;
}

export interface SavedSigningConfig {
  bundleName: string;
  keystoreFile: string;
  keystorePwd: string;
  keyAlias: string;
  keyPwd: string;
  appCertFile: string;
  profileFile: string;
  signAlg: string;
  compatibleVersion: number;
  passwordIsDevecoEncrypted: boolean;
}

export interface HuaweiAuthStatus {
  authenticated: boolean;
  userName: string;
  userId: string;
  realName: boolean;
  site: string;
  updatedAtEpoch: number;
}

export interface JobLogLine {
  seq: number;
  ts: string;
  level: "info" | "warn" | "error" | string;
  message: string;
}

export interface JobStatus {
  running: boolean;
  kind: string;
  stage: string;
  progress: number;
  succeeded: boolean | null;
  error: string | null;
  result: unknown;
  downloadedBytes?: number;
  totalBytes?: number;
  speedBytesPerSec?: number;
  downloadPath?: string | null;
  logs: JobLogLine[];
}

export function createDemoEnvironment(): EnvironmentReport {
  return {
    target: "10.0.0.140:37269",
    bundleName: "fun.oboard.harmonios",
    deviceUdid: "DEMO-UDID-9F8A7B6C5D4E3F2A1B0C",
    deviceModel: "MRT-AL10 (Demo)",
    deviceOs: "OpenHarmony-7.0.0.105",
    versionCode: 1000041,
    deviceFingerprint: "947F66B7637CE423973648B01233DF3E1AC4E49B8AFBF890F647FAA3A2AA3A39",
    localCertFingerprint: "947F66B7637CE423973648B01233DF3E1AC4E49B8AFBF890F647FAA3A2AA3A39",
    signatureMismatch: false,
    launcherVersion: {
      module: "harmonios",
      installed: true,
      deviceVersionCode: 1000041,
      bundledVersionCode: 1000041,
      deviceVersionName: "1.0.0",
      bundledVersionName: "1.0.0",
      deviceBuildHash: "a1b2c3d4e5f60708",
      bundledBuildHash: "a1b2c3d4e5f60708",
      updateAvailable: false,
      reason: "已是最新（v1000041 · a1b2c3d4）",
    },
    runtimeVersion: {
      module: "hmruntime",
      installed: true,
      deviceVersionCode: 1000041,
      bundledVersionCode: 1000041,
      deviceVersionName: "1.0.0",
      bundledVersionName: "1.0.0",
      deviceBuildHash: "1122334455667788",
      bundledBuildHash: "99aabbccddeeff00",
      updateAvailable: true,
      reason: "内容已更新：11223344 → 99aabbcc",
    },
    ioscacheVersion: {
      module: "ioscache",
      installed: true,
      deviceVersionCode: 1000041,
      bundledVersionCode: 1000041,
      deviceVersionName: "1.0.0",
      bundledVersionName: "1.0.0",
      deviceBuildHash: "0011223344556677",
      bundledBuildHash: "0011223344556677",
      updateAvailable: false,
      reason: "已是最新（v1000041 · 00112233）",
    },
    runtimeUpdateAvailable: true,
    ioscacheUpdateAvailable: false,
    localIoscacheReady: true,
    readyForBaseInstall: true,
    readyForIpaInstall: true,
    hostChecks: [
      { id: "hdc", label: "HDC Bridge", ok: true, status: "ok", detail: "resources/toolchains/hdc" },
      {
        id: "signer",
        label: "Built-in HAP signer",
        ok: true,
        status: "ok",
        detail: "hapsigner-rs (HAP signing block V2/V3 + fs-verity code signing)",
      },
      {
        id: "signing-material",
        label: "Signing Certificate & UDID Profile",
        ok: true,
        status: "ok",
        detail: "debugKey (fun.oboard.harmonios) · UDID Authorized",
      },
      {
        id: "templates",
        label: "Prebuilt HAP/HSP Templates (Zero-hvigor)",
        ok: true,
        status: "ok",
        detail: "Launcher HAP + Runtime HSP + Guest Template ready",
      },
      {
        id: "ios-cache",
        label: "iOS 27 dyld Shared Cache (IPSW)",
        ok: true,
        status: "ok",
        detail: "~/.harmonios-installer/firmware-extracted/cache/dyld_shared_cache_arm64e",
      },
      {
        id: "cache-data",
        label: "cache-data.pack (2.17 GB Data Pack)",
        ok: true,
        status: "ok",
        detail: "~/.harmonios-installer/cache-data.pack",
      },
    ],
    deviceChecks: [
      { id: "dev-launcher", label: "Harmonios Launcher HAP", ok: true, status: "ok", detail: "Installed (fun.oboard.harmonios, v1000041)" },
      { id: "dev-runtime", label: "hmruntime Shared Runtime HSP", ok: true, status: "ok", detail: "Installed (Rust Darwin kernel + Metal2Vulkan)" },
      { id: "dev-ioscache", label: "ioscache Signed Frameworks HSP", ok: true, status: "ok", detail: "Installed (libhm_ioscache.so)" },
      { id: "dev-datapack", label: "Device cache-data.pack", ok: true, status: "ok", detail: "Staged in app sandbox" },
      { id: "dev-resources", label: "iOS Fonts / SFSymbols / Metallib", ok: true, status: "ok", detail: "Staged in app sandbox" },
    ],
    toolchain: {
      hdc: "resources/toolchains/hdc",
      hapSignToolJar: "resources/toolchains/hap-sign-tool.jar",
      java: "resources/toolchains/jre/bin/java",
      ipswCli: "resources/toolchains/ipsw",
      launcherTemplateHap: "resources/templates/harmonios-unsigned.hap",
      runtimeTemplateHsp: "resources/templates/hmruntime-unsigned.hsp",
      ioscacheTemplateHsp: "resources/templates/ioscache-template-unsigned.hsp",
      guestTemplateHap: "resources/templates/guest-template-unsigned.hap",
    },
    simulators: [
      {
        path: "/Library/Developer/CoreSimulator/Volumes/iOS_24A434/.../RuntimeRoot",
        version: "27.0",
        build: "24A434",
        hasFonts: true,
        hasMetallib: true,
        hasSfsymbols: true,
      },
    ],
    profile: {
      path: "~/.ohos/config/debug.p7b",
      bundleName: "fun.oboard.harmonios",
      profileType: "debug",
      udids: ["DEMO-UDID-9F8A7B6C5D4E3F2A1B0C"],
      validFrom: 1760000000,
      validTo: 1890000000,
      deviceAuthorized: true,
    },
    installedApps: [
      {
        name: "Packing List",
        bundleId: "org.harmonios.tasklist.swiftui",
        moduleName: "guest_packing_list_1bc4f62d",
        abilityName: "Guest_f5628232Ability",
        version: "1.0",
      },
      {
        name: "SwiftUI Toggle",
        bundleId: "org.harmonios.components.swiftui.toggle",
        moduleName: "guest_swiftui_toggle_56353a56",
        abilityName: "Guest_9a3f1120Ability",
        version: "1.0",
      },
    ],
    iosCachePath: "~/.harmonios-installer/firmware-extracted/cache/dyld_shared_cache_arm64e",
    cacheDataPackPath: "~/.harmonios-installer/cache-data.pack",
  };
}

export function createDemoQueue(): InspectedAppPackage[] {
  return [
    {
      sourcePath: "/Users/demo/Downloads/PackingList.ipa",
      sourceKind: "ipa",
      name: "Packing List",
      bundleId: "org.harmonios.tasklist.swiftui",
      version: "1.2.0",
      minimumOs: "27.0",
      executable: "SwiftUITaskList",
      sha256: "bdfa0ffae109876543210abcdef1234567890",
      architecture: "arm64",
      platform: "iOS",
      platformSupported: true,
      encrypted: false,
      sizeBytes: 3_420_000,
      sizeLabel: "3.3 MB",
      iconDataUri: null,
      warnings: [],
      blockers: [],
      installable: true,
    },
    {
      sourcePath: "/Users/demo/Downloads/AppStoreEncrypted.ipa",
      sourceKind: "ipa",
      name: "Encrypted Store App",
      bundleId: "com.example.encrypted",
      version: "4.1",
      minimumOs: "17.0",
      executable: "StoreApp",
      sha256: "99887766554433221100fedcba9876543210",
      architecture: "arm64",
      platform: "iOS",
      platformSupported: true,
      encrypted: true,
      sizeBytes: 42_500_000,
      sizeLabel: "40.5 MB",
      iconDataUri: null,
      warnings: [],
      blockers: ["FairPlay encrypted binary (cryptid != 0): only decrypted / unencrypted IPA or .app packages can be installed"],
      installable: false,
    },
  ];
}

export function createDemoSigning(): SavedSigningConfig {
  return {
    bundleName: "fun.oboard.harmonios",
    keystoreFile: "~/.ohos/config/harmonios.p12",
    keystorePwd: "demo-password",
    keyAlias: "debugKey",
    keyPwd: "demo-password",
    appCertFile: "~/.ohos/config/harmonios.cer",
    profileFile: "~/.ohos/config/harmonios.p7b",
    signAlg: "SHA256withECDSA",
    compatibleVersion: 26,
    passwordIsDevecoEncrypted: false,
  };
}
