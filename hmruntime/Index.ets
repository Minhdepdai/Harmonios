import { bundleManager, common, OpenLinkOptions, Want } from '@kit.AbilityKit';
import { batteryInfo } from '@kit.BasicServicesKit';
import { hilog } from '@kit.PerformanceAnalysisKit';

// Native N-API exports are loaded through the small per-HAP load probe after
// the shared cache and the selected application's AOT target are preloaded.
export const runtimeLibraryName: string = 'libharmonios.so';
export const runtimeModuleName: string = 'hmruntime';

const DOMAIN = 0x484d;
const URL_TAG = 'HarmoniosUrlBridge';

interface RuntimeGuestMeta {
  bundleId?: string;
  moduleName?: string;
  abilityName?: string;
  name?: string;
}

interface RuntimeGuestTarget {
  bundleId: string;
  moduleName: string;
  abilityName: string;
  name: string;
  schemes: Array<string>;
}

function collectRuntimeGuests(): Array<RuntimeGuestTarget> {
  const out: Array<RuntimeGuestTarget> = [];
  try {
    const flags = bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_HAP_MODULE |
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_ABILITY |
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_SKILL |
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_METADATA;
    const info = bundleManager.getBundleInfoForSelfSync(flags);
    for (const mod of (info.hapModulesInfo || [])) {
      for (const m of (mod.metadata || [])) {
        if (m.name !== 'harmonios.guest') continue;
        try {
          const guest = JSON.parse(m.value) as RuntimeGuestMeta;
          const bid = guest.bundleId || '';
          const modName = guest.moduleName || mod.name || '';
          let abilityName = guest.abilityName || '';
          const schemes: Array<string> = [];
          for (const ab of (mod.abilitiesInfo || [])) {
            if (!abilityName && ab.name) abilityName = ab.name;
            for (const sk of (ab.skills || [])) {
              for (const u of (sk.uris || [])) {
                const sc = (u.scheme || '').trim().toLowerCase();
                if (sc.length > 0 && sc !== 'http' && sc !== 'https' && sc !== 'file' && schemes.indexOf(sc) < 0) {
                  schemes.push(sc);
                }
              }
            }
          }
          if (bid.length > 0 && modName.length > 0 && abilityName.length > 0) {
            out.push({
              bundleId: bid,
              moduleName: modName,
              abilityName: abilityName,
              name: guest.name || bid,
              schemes: schemes
            });
          }
        } catch (_) {}
      }
    }
  } catch (err) {
    hilog.warn(DOMAIN, URL_TAG, 'collectRuntimeGuests failed: %{public}s', String(err));
  }
  return out;
}

function resolveAppleAlias(scheme: string): string {
  if (scheme === 'prefs' || scheme === 'app-prefs' || scheme === 'settings-navigation') return 'com.apple.Preferences';
  if (scheme === 'weather') return 'com.apple.weather';
  if (scheme === 'mobilenotes' || scheme === 'notes' || scheme === 'applenotes') return 'com.apple.mobilenotes';
  if (scheme === 'calshow' || scheme === 'x-apple-calevent') return 'com.apple.mobilecal';
  if (scheme === 'photos-redirect' || scheme === 'photos') return 'com.apple.mobileslideshow';
  if (scheme === 'shortcuts' || scheme === 'workflow') return 'com.apple.shortcuts';
  if (scheme === 'clock-alarm' || scheme === 'clock-timer' || scheme === 'clock-worldclock' || scheme === 'clock-stopwatch') return 'com.apple.mobiletimer';
  if (scheme === 'calculator') return 'com.apple.calculator';
  if (scheme === 'x-apple-reminderkit' || scheme === 'reminders') return 'com.apple.reminders';
  if (scheme === 'shareddocuments' || scheme === 'files') return 'com.apple.DocumentsApp';
  if (scheme === 'camera') return 'com.apple.camera';
  if (scheme === 'stocks') return 'com.apple.stocks';
  if (scheme === 'books' || scheme === 'ibooks' || scheme === 'itms-books') return 'com.apple.iBooks';
  if (scheme === 'shoebox' || scheme === 'wallet') return 'com.apple.Passbook';
  if (scheme === 'voicememos') return 'com.apple.VoiceMemos';
  if (scheme === 'passwords' || scheme === 'otpauth') return 'com.apple.Passwords';
  if (scheme === 'journal' || scheme === 'moments') return 'com.apple.journal';
  if (scheme === 'tips' || scheme === 'x-apple-tips') return 'com.apple.tips';
  if (scheme === 'translate') return 'com.apple.Translate';
  if (scheme === 'compass') return 'com.apple.compass';
  if (scheme === 'measure') return 'com.apple.measure';
  if (scheme === 'magnifier' || scheme === 'apple-magnifier') return 'com.apple.Magnifier';
  if (scheme === 'contacts' || scheme === 'contact') return 'com.apple.MobileAddressBook';
  if (scheme === 'code') return 'thebaselab.VS-Code';
  if (scheme === 'harmonioshome' || scheme === 'harmonios') return 'fun.oboard.harmonios.home';
  return '';
}

function openExternalInHarmonyOS(uiContext: common.UIAbilityContext, url: string, isWebUrl: boolean): void {
  const opts: OpenLinkOptions = { appLinkingOnly: false };
  hilog.info(DOMAIN, URL_TAG, 'hmruntime opening external URL via openLink: %{public}s', url);
  uiContext.openLink(url, opts).then(() => {
    hilog.info(DOMAIN, URL_TAG, 'hmruntime openLink succeeded: %{public}s', url);
  }).catch((openLinkErr: Object) => {
    hilog.warn(DOMAIN, URL_TAG, 'hmruntime openLink failed (%{public}s), trying viewData browsable: %{public}s',
      String(openLinkErr), url);
    uiContext.startAbility({
      action: 'ohos.want.action.viewData',
      entities: ['entity.system.browsable'],
      uri: url
    }).then(() => {
      hilog.info(DOMAIN, URL_TAG, 'hmruntime viewData browsable succeeded: %{public}s', url);
    }).catch((browsableErr: Object) => {
      if (isWebUrl) {
        hilog.error(DOMAIN, URL_TAG, 'hmruntime browser launch failed for %{public}s: %{public}s',
          url, String(browsableErr));
        return;
      }
      uiContext.startAbility({
        action: 'ohos.want.action.viewData',
        uri: url
      }).then(() => {
        hilog.info(DOMAIN, URL_TAG, 'hmruntime plain viewData succeeded: %{public}s', url);
      }).catch((plainErr: Object) => {
        hilog.error(DOMAIN, URL_TAG, 'hmruntime all launch paths failed for %{public}s: %{public}s',
          url, String(plainErr));
      });
    });
  });
}

function launchGuest(uiContext: common.UIAbilityContext, target: RuntimeGuestTarget, reqUrl: string): void {
  const params: Record<string, Object> = {
    'bundleId': target.bundleId,
    'appName': target.name
  };
  if (reqUrl.length > 0) params['openUrl'] = reqUrl;
  const want: Want = {
    bundleName: 'fun.oboard.harmonios',
    moduleName: target.moduleName,
    abilityName: target.abilityName,
    uri: reqUrl.length > 0 ? reqUrl : undefined,
    parameters: params
  };
  hilog.info(DOMAIN, URL_TAG, 'hmruntime routing to iOS guest %{public}s (%{public}s/%{public}s) url=%{public}s',
    target.bundleId, target.moduleName, target.abilityName, reqUrl);
  uiContext.startAbility(want).catch((err: Object) => {
    hilog.error(DOMAIN, URL_TAG, 'hmruntime guest startAbility failed: %{public}s', String(err));
  });
}

export function resolveOutboundGuestTarget(
  reqUrlRaw: string,
  explicitBundleIdRaw: string
): RuntimeGuestTarget | undefined {
  const reqUrl = reqUrlRaw.trim();
  const bid = explicitBundleIdRaw.trim();
  if (bid.length > 0) {
    if (bid === 'fun.oboard.harmonios.installer') return undefined;
    const guests = collectRuntimeGuests();
    return guests.find((g: RuntimeGuestTarget) => g.bundleId.toLowerCase() === bid.toLowerCase());
  }
  const colonIdx = reqUrl.indexOf(':');
  const scheme = colonIdx > 0 ? reqUrl.substring(0, colonIdx).toLowerCase() : '';
  if (scheme.length === 0 || scheme === 'http' || scheme === 'https') {
    return undefined;
  }
  const guests = collectRuntimeGuests();
  const bySkill = guests.find((g: RuntimeGuestTarget) => g.schemes.indexOf(scheme) >= 0);
  if (bySkill) return bySkill;
  const aliasBid = resolveAppleAlias(scheme);
  if (aliasBid.length > 0) {
    return guests.find((g: RuntimeGuestTarget) => g.bundleId.toLowerCase() === aliasBid.toLowerCase());
  }
  return undefined;
}

export function dispatchOutboundUrl(
  uiContext: common.UIAbilityContext | undefined,
  reqUrlRaw: string,
  explicitBundleIdRaw: string
): boolean {
  if (!uiContext) return false;
  const reqUrl = reqUrlRaw.trim();
  const bid = explicitBundleIdRaw.trim();
  if (reqUrl.length === 0 && bid.length === 0) return false;

  if (bid.length > 0) {
    if (bid === 'fun.oboard.harmonios.installer') {
      uiContext.startAbility({ bundleName: 'fun.oboard.harmonios.installer', abilityName: 'InstallerAbility' })
        .catch((err: Object) => hilog.error(DOMAIN, URL_TAG, 'Installer launch failed: %{public}s', String(err)));
      return true;
    }
    const guests = collectRuntimeGuests();
    const exact = guests.find((g: RuntimeGuestTarget) => g.bundleId.toLowerCase() === bid.toLowerCase());
    if (exact) {
      launchGuest(uiContext, exact, reqUrl);
      return true;
    }
    return false;
  }

  const colonIdx = reqUrl.indexOf(':');
  const scheme = colonIdx > 0 ? reqUrl.substring(0, colonIdx).toLowerCase() : '';
  if (scheme === 'http' || scheme === 'https') {
    openExternalInHarmonyOS(uiContext, reqUrl, true);
    return true;
  }

  if (scheme.length > 0) {
    const guests = collectRuntimeGuests();
    const bySkill = guests.find((g: RuntimeGuestTarget) => g.schemes.indexOf(scheme) >= 0);
    if (bySkill) {
      launchGuest(uiContext, bySkill, reqUrl);
      return true;
    }
    const aliasBid = resolveAppleAlias(scheme);
    if (aliasBid.length > 0) {
      const byAlias = guests.find((g: RuntimeGuestTarget) => g.bundleId.toLowerCase() === aliasBid.toLowerCase());
      if (byAlias) {
        launchGuest(uiContext, byAlias, reqUrl);
        return true;
      }
    }
  }

  openExternalInHarmonyOS(uiContext, reqUrl, false);
  return true;
}

export function getDeviceBatteryStatus(): string {
  try {
    const soc = batteryInfo.batterySOC;
    const st = batteryInfo.chargingStatus;
    const charging = (st === batteryInfo.BatteryChargeState.ENABLE || st === batteryInfo.BatteryChargeState.FULL) ? 1 : 0;
    if (soc >= 0 && soc <= 100) {
      return `${soc}:${charging}`;
    }
  } catch (_) {}
  return '';
}
