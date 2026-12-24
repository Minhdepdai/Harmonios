import { AbilityStage, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';

const DOMAIN = 0xD004C20;
const TAG = 'LiteAbilityStage';
const DEFAULT_BUNDLE_ID = 'com.harmonios.lite.default';

/**
 * Multi-instance routing for `SpecifiedAbility`:
 * returns the iOS `bundleId` as the unique instance key so every standalone iOS app
 * runs in its own isolated window/instance while sharing `base_runtime` + `base_ioscache` HSPs.
 */
export default class LiteAbilityStage extends AbilityStage {
  onAcceptWant(want: Want): string {
    const rawBundleId = want.parameters?.['bundleId'];
    const bundleId =
      typeof rawBundleId === 'string' && rawBundleId.trim().length > 0
        ? rawBundleId.trim()
        : DEFAULT_BUNDLE_ID;

    hilog.info(DOMAIN, TAG, 'onAcceptWant routing SpecifiedAbility instance key=%{public}s', bundleId);
    return bundleId;
  }
}
