import { AbilityStage, application, Want } from '@kit.AbilityKit';
import { bundleManager } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { hiAppEvent, hilog } from '@kit.PerformanceAnalysisKit';
import { util } from '@kit.ArkTS';

const TAG = 'HarmoniosAbilityStage';
const DOMAIN = 0x484d;
const MAX_PERSISTED_CRASH_LOGS = 10;

interface StageGuestMeta {
  bundleId?: string;
  moduleName?: string;
}

interface StageTargetManifest {
  executable?: string;
  bundleDirectory?: string;
  bundleFiles?: string[];
}

export default class HarmoniosAbilityStage extends AbilityStage {
  onCreate(): void {
    this.registerCrashWatcher();
    this.stageInstalledBackgroundDaemons().catch(() => {});
  }

  private registerCrashWatcher(): void {
    try {
      const filesDir = this.context.filesDir;
      const crashDir = `${filesDir}/crash-logs`;
      hiAppEvent.addWatcher({
        name: 'hm_crash_watcher',
        appEventFilters: [
          {
            domain: hiAppEvent.domain.OS,
            names: [hiAppEvent.event.APP_CRASH, hiAppEvent.event.APP_FREEZE]
          }
        ],
        onReceive: (domain: string, appEventGroups: Array<hiAppEvent.AppEventGroup>) => {
          this.persistAppEventGroups(crashDir, domain, appEventGroups);
        }
      });
    } catch (error) {
      hilog.warn(DOMAIN, TAG, 'registerCrashWatcher failed: %{public}s', String(error));
    }
  }

  private persistAppEventGroups(
    crashDir: string,
    domain: string,
    appEventGroups: Array<hiAppEvent.AppEventGroup>
  ): void {
    try {
      if (!fs.accessSync(crashDir)) {
        fs.mkdirSync(crashDir, true);
      }
      for (const group of appEventGroups) {
        const eventName = group.name || 'UNKNOWN';
        for (const info of group.appEventInfos) {
          const ts = Date.now();
          const outPath = `${crashDir}/hiappevent-${eventName}-${ts}.log`;
          let payload = `domain=${domain}\nname=${eventName}\ntime=${ts}\n`;
          try {
            payload += JSON.stringify(info.params, null, 2) + '\n';
          } catch (_) {
            payload += '[failed to stringify params]\n';
          }
          // Inline head of the first external_log file (contains full cppcrash/jscrash backtrace).
          try {
            const extLogs = info.params['external_log'] as Array<string> | undefined;
            if (Array.isArray(extLogs) && extLogs.length > 0) {
              for (let i = 0; i < Math.min(extLogs.length, 2); i++) {
                const logPath = extLogs[i];
                if (typeof logPath === 'string' && logPath.length > 0 && fs.accessSync(logPath)) {
                  const text = fs.readTextSync(logPath);
                  const capped = text.length > 32768 ? text.substring(0, 32768) + '\n... [truncated]\n' : text;
                  payload += `\n--- external_log[${i}]: ${logPath} ---\n${capped}\n`;
                }
              }
            }
          } catch (_) {}
          const f = fs.openSync(outPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(f.fd, payload);
          } finally {
            fs.closeSync(f);
          }
          hilog.info(DOMAIN, TAG, 'Persisted %{public}s report -> %{public}s', eventName, outPath);
        }
      }
      this.pruneOldCrashLogs(crashDir);
    } catch (error) {
      hilog.warn(DOMAIN, TAG, 'persistAppEventGroups failed: %{public}s', String(error));
    }
  }

  private pruneOldCrashLogs(crashDir: string): void {
    try {
      const names = fs.listFileSync(crashDir).filter((n: string) => n.startsWith('hiappevent-'));
      if (names.length <= MAX_PERSISTED_CRASH_LOGS) {
        return;
      }
      names.sort();
      const removeCount = names.length - MAX_PERSISTED_CRASH_LOGS;
      for (let i = 0; i < removeCount; i++) {
        try {
          fs.unlinkSync(`${crashDir}/${names[i]}`);
        } catch (_) {}
      }
    } catch (_) {}
  }

  private isBackgroundSystemDaemon(bundleId: string): boolean {
    const lower = bundleId.toLowerCase();
    return bundleId === 'com.apple.DragUI.druid' ||
      bundleId === 'com.apple.runningboardd' ||
      bundleId === 'com.apple.lsd' ||
      bundleId === 'com.apple.pluginkit.pkd' ||
      bundleId === 'com.apple.chronod' ||
      bundleId === 'com.apple.containermanagerd' ||
      lower.endsWith('.appex') ||
      lower.endsWith('.widget') ||
      lower.endsWith('widget') ||
      lower.endsWith('widgetextension');
  }

  private async stageInstalledBackgroundDaemons(): Promise<void> {
    try {
      const flags = bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_HAP_MODULE |
        bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_METADATA;
      const bundleInfo = bundleManager.getBundleInfoForSelfSync(flags);
      const modules = bundleInfo.hapModulesInfo || [];
      for (const moduleInfo of modules) {
        const metas = moduleInfo.metadata || [];
        for (const meta of metas) {
          if (meta.name !== 'harmonios.guest') continue;
          try {
            const guest = JSON.parse(meta.value) as StageGuestMeta;
            const bid = guest.bundleId || '';
            const modName = guest.moduleName || moduleInfo.name || '';
            if (!bid || !modName || !this.isBackgroundSystemDaemon(bid)) continue;
            await this.stageOneDaemonModule(modName, bid);
          } catch (_) {}
        }
      }
    } catch (error) {
      hilog.warn(DOMAIN, TAG, 'stageInstalledBackgroundDaemons failed: %{public}s', String(error));
    }
  }

  private async stageOneDaemonModule(moduleName: string, bundleId: string): Promise<void> {
    try {
      const moduleContext = await application.createModuleContext(this.context, moduleName);
      const manifestRaw = await moduleContext.resourceManager.getRawFileContent('target/manifest.json');
      const manifestText = util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(manifestRaw.buffer.slice(manifestRaw.byteOffset, manifestRaw.byteOffset + manifestRaw.byteLength))
      );
      const manifest = JSON.parse(manifestText) as StageTargetManifest;
      if (!manifest.bundleDirectory || !manifest.bundleFiles || manifest.bundleFiles.length === 0) {
        return;
      }
      const moduleFilesDir = `/data/storage/el2/base/haps/${moduleName}/files`;
      const appDir = `${moduleFilesDir}/apps/${manifest.bundleDirectory}`;
      const manifestPath = `${appDir}/manifest.json`;
      const execName = manifest.executable || '';
      const execPath = execName ? `${appDir}/${execName}` : '';
      if (fs.accessSync(manifestPath) && (!execPath || fs.accessSync(execPath))) {
        return;
      }
      if (!fs.accessSync(appDir)) {
        fs.mkdirSync(appDir, true);
      }
      for (const relative of manifest.bundleFiles) {
        if (relative.startsWith('/') || relative.split('/').includes('..')) {
          continue;
        }
        const outPath = `${appDir}/${relative}`;
        const parent = outPath.substring(0, outPath.lastIndexOf('/'));
        if (!fs.accessSync(parent)) {
          fs.mkdirSync(parent, true);
        }
        const encodedRaw = relative.split('/').map((part: string) =>
          part.startsWith('.') ? `__hm_dot__${part.substring(1)}` : part
        ).join('/');
        try {
          const bytes = await moduleContext.resourceManager.getRawFileContent(`target/bundle/${encodedRaw}`);
          const file = fs.openSync(outPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
          } finally {
            fs.closeSync(file);
          }
        } catch (_) {
          // Skip missing optional rawfile entries without aborting executable staging.
        }
      }
      if (execPath && !fs.accessSync(execPath)) {
        try {
          const execBytes = await moduleContext.resourceManager.getRawFileContent('target/executable');
          const ef = fs.openSync(execPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
          try {
            fs.writeSync(ef.fd, execBytes.buffer.slice(execBytes.byteOffset, execBytes.byteOffset + execBytes.byteLength));
          } finally {
            fs.closeSync(ef);
          }
        } catch (execErr) {
          hilog.warn(DOMAIN, 'HarmoniosVPM', 'AbilityStage missing target/executable for %{public}s: %{public}s',
            moduleName, String(execErr));
        }
      }
      const mf = fs.openSync(manifestPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
      try {
        fs.writeSync(mf.fd, manifestText);
      } finally {
        fs.closeSync(mf);
      }
      hilog.info(DOMAIN, 'HarmoniosVPM', 'AbilityStage staged background VPM module %{public}s (%{public}s) -> %{public}s',
        bundleId, moduleName, appDir);
    } catch (error) {
      hilog.warn(DOMAIN, 'HarmoniosVPM', 'AbilityStage failed staging %{public}s: %{public}s',
        moduleName, String(error));
    }
  }

  onAcceptWant(want: Want): string {
    if (want.abilityName === 'HarmoniosSpecifiedAbility') {
      AppStorage.setOrCreate('wantParams', want.parameters);
      const rawBid = want.parameters?.bundleId ?? want.parameters?.targetBundleId;
      if (rawBid !== undefined && String(rawBid).length > 0) {
        const bundleId = String(rawBid);
        hilog.info(DOMAIN, TAG, 'onAcceptWant instance: %{public}s', bundleId);
        return `HarmoniosInstance_${bundleId}`;
      }
      return 'HarmoniosInstance_default';
    }
    return '';
  }
}
