import { common } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import native from 'libhm_installer.so';

const DOMAIN = 0x484d;

export interface InstalledGuestItem {
  name: string;
  bundleId: string;
  moduleName: string;
  abilityName: string;
  version: string;
  iconPath?: string;
}

export interface DeviceStatus {
  connected: boolean;
  addr: string;
  model: string;
  udid: string;
  freeBytes: number;
  versionCode: number;
  hasLauncher: boolean;
  hasRuntime: boolean;
  hasIoscache: boolean;
  hasIossystm?: boolean;
  installedApps: InstalledGuestItem[];
  lastError: string;
}

export interface HuaweiAuthStatus {
  authenticated: boolean;
  userName: string;
  userId: string;
  realName: boolean;
  site: string;
  updatedAtEpoch: number;
}

export interface JobStatus {
  running: boolean;
  kind: string;
  stage: string;
  progress: number;
  done: boolean;
  ok: boolean;
  error: string;
  logs: string[];
}

export interface SystemAppEntry {
  id: string;
  name: string;
  bundleId: string;
  category: string;
  recommended: boolean;
  available: boolean;
  installed: boolean;
  sourceKind: string;
}

export interface InstallerSnapshot {
  initialized: boolean;
  targetBundle: string;
  device: DeviceStatus;
  signingReady: boolean;
  signingSummary: string;
  huaweiAuth: HuaweiAuthStatus;
  pendingAuthUrl: string;
  ioscacheSoReady: boolean;
  dataPackReady: boolean;
  templatesReady: boolean;
  homeAppBundled: boolean;
  systemAppsReadyCount: number;
  systemApps: SystemAppEntry[];
  bundledVersionCode: number;
  runtimeUpdateAvailable: boolean;
  job: JobStatus;
}

interface NativeEnvelope<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

export const RECOMMENDED_IPSW_TITLE = 'iOS 27.0 (24A437) · iPhone 14 Plus';
export const RECOMMENDED_IPSW_FILENAME = 'iPhone14,8_27.0_24A437_Restore.ipsw';
export const RECOMMENDED_IPSW_URL =
  'https://updates.cdn-apple.com/2026FallFCS/5a9846a4-a676-4a3a-baa3-e8aa88bbe6bc/iPhone14,8_27.0_24A437_Restore.ipsw';

const TEMPLATE_FILES: string[] = [
  'harmonios-unsigned.hap',
  'hmruntime-unsigned.hsp',
  'guest-shell-unsigned.hap',
  'ioscache-shell-unsigned.hsp'
];

function parseEnvelope<T>(raw: string): T {
  const parsed = JSON.parse(raw) as NativeEnvelope<T>;
  if (!parsed.ok) {
    throw new Error(parsed.error || 'Native call failed');
  }
  return parsed.data as T;
}

export async function ensureTemplatesExtracted(context: common.UIAbilityContext): Promise<string> {
  const baseDir = context.getApplicationContext().filesDir;
  const dir = `${baseDir}/templates`;
  try {
    if (!fs.accessSync(dir)) {
      fs.mkdirSync(dir, true);
    }
  } catch (_) {}
  for (const name of TEMPLATE_FILES) {
    const dest = `${dir}/${name}`;
    try {
      const bytes = await context.resourceManager.getRawFileContent(`templates/${name}`);
      let needWrite = true;
      if (fs.accessSync(dest)) {
        const st = fs.statSync(dest);
        if (st.size === bytes.byteLength && bytes.byteLength >= 4096) {
          // Compare head + tail slices so same-size updates are never skipped
          const existing = fs.openSync(dest, fs.OpenMode.READ_ONLY);
          try {
            const headBuf = new ArrayBuffer(1024);
            const tailBuf = new ArrayBuffer(1024);
            fs.readSync(existing.fd, headBuf, { offset: 0, length: 1024 });
            fs.readSync(existing.fd, tailBuf, { offset: st.size - 1024, length: 1024 });
            const h = new Uint8Array(headBuf);
            const t = new Uint8Array(tailBuf);
            let same = true;
            for (let i = 0; i < 1024; i++) {
              if (h[i] !== bytes[i] || t[i] !== bytes[bytes.byteLength - 1024 + i]) {
                same = false;
                break;
              }
            }
            if (same) {
              needWrite = false;
            }
          } finally {
            fs.closeSync(existing);
          }
        }
      }
      if (needWrite) {
        const file = fs.openSync(dest, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
        try {
          fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
        } finally {
          fs.closeSync(file);
        }
        hilog.info(DOMAIN, 'HmInstaller', 'Extracted template %{public}s (%{public}d bytes)', name, bytes.byteLength);
      }
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'Template %{public}s not bundled: %{public}s', name, String(err));
    }
  }
  return dir;
}

export async function initEngine(filesDir: string, templatesDir: string): Promise<InstallerSnapshot> {
  const raw = await native.init(filesDir, templatesDir);
  return parseEnvelope<InstallerSnapshot>(raw);
}

export async function getSnapshotRaw(): Promise<string> {
  return await native.getSnapshot();
}

export function parseSnapshot(raw: string): InstallerSnapshot {
  return parseEnvelope<InstallerSnapshot>(raw);
}

export async function getSnapshot(): Promise<InstallerSnapshot> {
  return parseSnapshot(await getSnapshotRaw());
}

export async function connectHdc(addr: string): Promise<DeviceStatus> {
  const raw = await native.connectHdc(addr);
  return parseEnvelope<DeviceStatus>(raw);
}

export function startHuaweiSign(): void {
  parseEnvelope<Object>(native.startHuaweiSign());
}

export function cancelHuaweiSign(): void {
  parseEnvelope<Object>(native.cancelHuaweiSign());
}

export function startImportIpsw(ipswPath: string): void {
  parseEnvelope<Object>(native.startImportIpsw(ipswPath));
}

export function startInstallEnv(): void {
  parseEnvelope<Object>(native.startInstallEnv());
}

export function startUpdateRuntime(): void {
  parseEnvelope<Object>(native.startUpdateRuntime());
}

export function startInstallIpa(ipaPath: string, launch: boolean): void {
  parseEnvelope<Object>(native.startInstallIpa(ipaPath, launch));
}

export function startExtractSystemApps(ipswPath: string): void {
  parseEnvelope<Object>(native.startExtractSystemApps(ipswPath));
}

export function startInstallSystemApps(idsCsv: string, forceReinstall: boolean, launchHome: boolean): void {
  parseEnvelope<Object>(native.startInstallSystemApps(idsCsv, forceReinstall, launchHome));
}

export function startPrepareSimulator(ipswPath: string, launch: boolean): void {
  parseEnvelope<Object>(native.startPrepareSimulator(ipswPath, launch));
}

export async function launchApp(moduleName: string, abilityName: string): Promise<void> {
  const raw = await native.launchApp(moduleName, abilityName);
  parseEnvelope<Object>(raw);
}

export async function uninstallApp(moduleName: string): Promise<void> {
  const raw = await native.uninstallApp(moduleName);
  parseEnvelope<Object>(raw);
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) {
    return '未知';
  }
  const gb = bytes / (1024 * 1024 * 1024);
  if (gb >= 1) {
    return `${gb.toFixed(1)} GB`;
  }
  const mb = bytes / (1024 * 1024);
  return `${mb.toFixed(0)} MB`;
}
