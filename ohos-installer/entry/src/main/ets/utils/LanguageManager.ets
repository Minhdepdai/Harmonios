import { common } from '@kit.AbilityKit';
import { preferences } from '@kit.ArkData';
import { i18n } from '@kit.LocalizationKit';
import { hilog } from '@kit.PerformanceAnalysisKit';

const DOMAIN = 0x484d;
const PREF_NAME = 'hm_installer_i18n';
const KEY_LANG_MODE = 'app_language_mode';

export type AppLanguageMode = 'default' | 'zh-Hans' | 'en-US';

export class LanguageManager {
  static normalizeMode(raw: string): AppLanguageMode {
    if (raw === 'zh-Hans' || raw === 'zh-CN' || raw === 'zh') {
      return 'zh-Hans';
    }
    if (raw === 'en-US' || raw === 'en') {
      return 'en-US';
    }
    return 'default';
  }

  static getSavedMode(context: common.Context): AppLanguageMode {
    try {
      const pref = preferences.getPreferencesSync(context, { name: PREF_NAME });
      const saved = pref.getSync(KEY_LANG_MODE, 'default') as string;
      return LanguageManager.normalizeMode(saved);
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'Read language preference failed: %{public}s', String(err));
      return 'default';
    }
  }

  static init(context: common.UIAbilityContext): AppLanguageMode {
    const mode = LanguageManager.getSavedMode(context);
    AppStorage.setOrCreate('appLanguageMode', mode);
    try {
      i18n.System.setAppPreferredLanguage(mode);
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'init setAppPreferredLanguage failed: %{public}s', String(err));
    }
    LanguageManager.bumpLangSeq();
    return mode;
  }

  static apply(context: common.UIAbilityContext, mode: AppLanguageMode): void {
    try {
      const pref = preferences.getPreferencesSync(context, { name: PREF_NAME });
      pref.putSync(KEY_LANG_MODE, mode);
      pref.flush().catch((err: Error) => {
        hilog.warn(DOMAIN, 'HmInstaller', 'Flush language preference failed: %{public}s', String(err));
      });
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'Save language preference failed: %{public}s', String(err));
    }

    try {
      i18n.System.setAppPreferredLanguage(mode);
      if (mode === 'default') {
        try {
          const sysLang = i18n.System.getSystemLanguage();
          if (sysLang && sysLang.length > 0) {
            context.getApplicationContext().setLanguage(sysLang);
          }
        } catch (_) {}
      }
    } catch (err) {
      hilog.warn(DOMAIN, 'HmInstaller', 'setAppPreferredLanguage failed: %{public}s', String(err));
    }

    AppStorage.setOrCreate('appLanguageMode', mode);
    LanguageManager.bumpLangSeq();
  }

  static bumpLangSeq(): void {
    const prev = AppStorage.get<number>('appLangSeq') ?? 0;
    AppStorage.setOrCreate('appLangSeq', prev + 1);
  }
}
