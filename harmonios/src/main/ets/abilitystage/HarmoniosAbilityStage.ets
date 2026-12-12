import { AbilityStage, Want } from '@kit.AbilityKit';
import { bundleManager } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { util } from '@kit.ArkTS';

const TAG = 'HarmoniosAbilityStage';
const DOMAIN = 0x484d;

interface StageGuestMeta {
  bundleId?: string;
  moduleName?: string;
}

interface StageTargetManifest {
  bundleDirectory?: string;
  bundleFiles?: string[];
}

export default class HarmoniosAbilityStage extends AbilityStage {
  onCreate(): void {
    this.stageInstalledBackgroundDaemons();
  }

  private isBackgroundSystemDaemon(bundleId: string): boolean {
    return bundleId === 'com.apple.DragUI.druid' ||
      bundleId === 'com.apple.runningboardd' ||
      bundleId === 'com.apple.lsd' ||
      bundleId === 'com.apple.pluginkit.pkd' ||
      bundleId === 'com.apple.chronod' ||
      bundleId === 'com.apple.containermanagerd' ||
      bundleId.endsWith('.appex') ||
      bundleId.endsWith('Widget') ||
      bundleId.endsWith('WidgetExtension');
  }

  private stageInstalledBackgroundDaemons(): void {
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
            this.stageOneDaemonModule(modName, bid);
          } catch (_) {}
        }
      }
    } catch (error) {
      hilog.warn(DOMAIN, TAG, 'stageInstalledBackgroundDaemons failed: %{public}s', String(error));
    }
  }

  private stageOneDaemonModule(moduleName: string, bundleId: string): void {
    try {
      const moduleContext = this.context.createModuleContext(moduleName);
      const manifestRaw = moduleContext.resourceManager.getRawFileContentSync('target/manifest.json');
      const manifestText = util.TextDecoder.create('utf-8').decodeToString(
        new Uint8Array(manifestRaw.buffer.slice(manifestRaw.byteOffset, manifestRaw.byteOffset + manifestRaw.byteLength))
      );
      const manifest = JSON.parse(manifestText) as StageTargetManifest;
      if (!manifest.bundleDirectory || !manifest.bundleFiles || manifest.bundleFiles.length === 0) {
        return;
      }
      const appDir = `${moduleContext.filesDir}/apps/${manifest.bundleDirectory}`;
      const manifestPath = `${appDir}/manifest.json`;
      if (fs.accessSync(manifestPath)) {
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
        const bytes = moduleContext.resourceManager.getRawFileContentSync(`target/bundle/${encodedRaw}`);
        const file = fs.openSync(outPath, fs.OpenMode.CREATE | fs.OpenMode.READ_WRITE | fs.OpenMode.TRUNC);
        try {
          fs.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
        } finally {
          fs.closeSync(file);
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
      if (want.parameters?.bundleId !== undefined) {
        const bundleId = String(want.parameters.bundleId);
        hilog.info(DOMAIN, TAG, 'onAcceptWant instance: %{public}s', bundleId);
        return `HarmoniosInstance_${bundleId}`;
      }
      return 'HarmoniosInstance_default';
    }
    return '';
  }
}
