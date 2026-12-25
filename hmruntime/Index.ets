import { abilityAccessCtrl, bundleManager, common, OpenLinkOptions, Permissions, Want } from '@kit.AbilityKit';
import { batteryInfo, pasteboard } from '@kit.BasicServicesKit';
import { fileIo as fs, fileUri, picker } from '@kit.CoreFileKit';
import { photoAccessHelper } from '@kit.MediaLibraryKit';
import { systemShare } from '@kit.ShareKit';
import { uniformTypeDescriptor as utd } from '@kit.ArkData';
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

export interface ShareBridgeItem {
  type: string;
  value: string;
  mime?: string;
  title?: string;
}

const BRIDGE_TAG = 'HarmoniosNativeBridge';

function sanitizePickedFileName(uri: string, fallback: string): string {
  let raw = uri;
  const qIdx = raw.indexOf('?');
  if (qIdx >= 0) raw = raw.substring(0, qIdx);
  const slashIdx = raw.lastIndexOf('/');
  if (slashIdx >= 0 && slashIdx + 1 < raw.length) {
    raw = raw.substring(slashIdx + 1);
  }
  try {
    raw = decodeURIComponent(raw);
  } catch (_) {}
  raw = raw.replace(/[\\/:*?"<>|\r\n\t]/g, '_').trim();
  if (raw.length === 0 || raw === '.' || raw === '..') {
    return fallback;
  }
  return raw;
}

function ensureHostDirectory(dirPath: string): void {
  if (!dirPath) return;
  try {
    if (!fs.accessSync(dirPath)) {
      fs.mkdirSync(dirPath, true);
    }
  } catch (_) {
    try {
      fs.mkdirSync(dirPath, true);
    } catch (err) {
      hilog.warn(DOMAIN, BRIDGE_TAG, 'mkdirSync failed for %{public}s: %{public}s', dirPath, String(err));
    }
  }
}

export function copyHarmonyUrisToGuestDir(
  uris: Array<string>,
  hostDataRoot: string,
  subDir: string,
  reqId: number
): Array<string> {
  const guestPaths: Array<string> = [];
  if (!uris || uris.length === 0 || !hostDataRoot) {
    return guestPaths;
  }
  const tmpDir = `${hostDataRoot}/tmp`;
  const targetDir = `${tmpDir}/${subDir}`;
  ensureHostDirectory(tmpDir);
  ensureHostDirectory(targetDir);

  const chunkBuf = new ArrayBuffer(262144);
  for (let i = 0; i < uris.length; i++) {
    const uri = uris[i];
    if (!uri || uri.length === 0) continue;
    const safeName = sanitizePickedFileName(uri, `picked_${reqId}_${i}`);
    const outFileName = `${reqId}_${i}_${safeName}`;
    const hostDest = `${targetDir}/${outFileName}`;
    const guestDest = `/HarmoniosData/tmp/${subDir}/${outFileName}`;
    let srcFile: fs.File | undefined = undefined;
    let dstFile: fs.File | undefined = undefined;
    try {
      srcFile = fs.openSync(uri, fs.OpenMode.READ_ONLY);
      dstFile = fs.openSync(hostDest, fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
      while (true) {
        const bytesRead = fs.readSync(srcFile.fd, chunkBuf);
        if (bytesRead <= 0) break;
        if (bytesRead === chunkBuf.byteLength) {
          fs.writeSync(dstFile.fd, chunkBuf);
        } else {
          fs.writeSync(dstFile.fd, chunkBuf.slice(0, bytesRead));
        }
      }
      guestPaths.push(guestDest);
      hilog.info(DOMAIN, BRIDGE_TAG, 'Copied picked URI -> %{public}s', guestDest);
    } catch (err) {
      hilog.warn(DOMAIN, BRIDGE_TAG, 'Failed copying picked URI %{public}s: %{public}s', uri, String(err));
    } finally {
      if (dstFile) {
        try { fs.closeSync(dstFile); } catch (_) {}
      }
      if (srcFile) {
        try { fs.closeSync(srcFile); } catch (_) {}
      }
    }
  }
  return guestPaths;
}

export async function presentHarmonyDocumentPicker(
  uiContext: common.UIAbilityContext | undefined,
  allowMultiple: boolean,
  hostDataRoot: string,
  reqId: number
): Promise<Array<string>> {
  if (!uiContext) return [];
  try {
    const docPicker = new picker.DocumentViewPicker(uiContext);
    const options = new picker.DocumentSelectOptions();
    options.maxSelectNumber = allowMultiple ? 20 : 1;
    const uris = await docPicker.select(options);
    if (!uris || uris.length === 0) return [];
    return copyHarmonyUrisToGuestDir(uris, hostDataRoot, 'hm_picked', reqId);
  } catch (err) {
    hilog.warn(DOMAIN, BRIDGE_TAG, 'DocumentViewPicker failed: %{public}s', String(err));
    return [];
  }
}

export async function presentHarmonyPhotoPicker(
  maxCount: number,
  mediaType: string,
  hostDataRoot: string,
  reqId: number
): Promise<Array<string>> {
  try {
    const photoPicker = new photoAccessHelper.PhotoViewPicker();
    const options = new photoAccessHelper.PhotoSelectOptions();
    if (mediaType === 'video') {
      options.MIMEType = photoAccessHelper.PhotoViewMIMETypes.VIDEO_TYPE;
    } else if (mediaType === 'all') {
      options.MIMEType = photoAccessHelper.PhotoViewMIMETypes.IMAGE_VIDEO_TYPE;
    } else {
      options.MIMEType = photoAccessHelper.PhotoViewMIMETypes.IMAGE_TYPE;
    }
    options.maxSelectNumber = maxCount > 0 ? Math.min(maxCount, 20) : 9;
    const result = await photoPicker.select(options);
    const uris = result?.photoUris ?? [];
    if (uris.length === 0) return [];
    return copyHarmonyUrisToGuestDir(uris, hostDataRoot, 'hm_photos', reqId);
  } catch (err) {
    hilog.warn(DOMAIN, BRIDGE_TAG, 'PhotoViewPicker failed: %{public}s', String(err));
    return [];
  }
}

function resolveUtdForFile(filePath: string, mime?: string): string {
  if (mime && mime.length > 0) {
    try {
      const byMime = utd.getUniformDataTypeByMIMEType(mime);
      if (byMime && byMime.length > 0) return byMime;
    } catch (_) {}
  }
  const dotIdx = filePath.lastIndexOf('.');
  if (dotIdx >= 0 && dotIdx + 1 < filePath.length) {
    const ext = filePath.substring(dotIdx).toLowerCase();
    try {
      const byExt = utd.getUniformDataTypeByFilenameExtension(ext);
      if (byExt && byExt.length > 0) return byExt;
    } catch (_) {}
  }
  return 'general.file';
}

export async function presentHarmonyShareSheet(
  uiContext: common.UIAbilityContext | undefined,
  items: Array<ShareBridgeItem>
): Promise<boolean> {
  if (!uiContext || !items || items.length === 0) return false;
  const records: Array<systemShare.SharedRecord> = [];
  for (const item of items) {
    if (!item || !item.value) continue;
    if (item.type === 'file') {
      try {
        if (!fs.accessSync(item.value)) continue;
        const uri = fileUri.getUriFromPath(item.value);
        const recUtd = resolveUtdForFile(item.value, item.mime);
        records.push({
          utd: recUtd,
          uri: uri,
          title: item.title && item.title.length > 0 ? item.title : sanitizePickedFileName(item.value, 'shared_file'),
          label: 'FILE'
        });
      } catch (err) {
        hilog.warn(DOMAIN, BRIDGE_TAG, 'Share file prepare failed %{public}s: %{public}s', item.value, String(err));
      }
    } else if (item.type === 'url') {
      records.push({
        utd: utd.UniformDataType.HYPERLINK,
        content: item.value,
        title: item.title && item.title.length > 0 ? item.title : item.value
      });
    } else {
      records.push({
        utd: utd.UniformDataType.PLAIN_TEXT,
        content: item.value,
        title: item.title ?? ''
      });
    }
  }
  if (records.length === 0) return false;
  try {
    const shareData = new systemShare.SharedData(records[0]);
    for (let i = 1; i < records.length; i++) {
      shareData.addRecord(records[i]);
    }
    const controller = new systemShare.ShareController(shareData);
    await controller.show(uiContext, {
      selectionMode: records.length > 1 ? systemShare.SelectionMode.BATCH : systemShare.SelectionMode.SINGLE,
      previewMode: systemShare.SharePreviewMode.DETAIL
    });
    return true;
  } catch (err) {
    hilog.warn(DOMAIN, BRIDGE_TAG, 'systemShare.ShareController.show failed: %{public}s', String(err));
    // Fallback for single file export via DocumentViewPicker.save
    const fileItem = items.find((it: ShareBridgeItem) => it.type === 'file' && it.value.length > 0);
    if (fileItem) {
      try {
        const savePicker = new picker.DocumentViewPicker(uiContext);
        const saveOpts = new picker.DocumentSaveOptions();
        saveOpts.newFileNames = [fileItem.title || sanitizePickedFileName(fileItem.value, 'shared_file')];
        const savedUris = await savePicker.save(saveOpts);
        if (savedUris && savedUris.length > 0) {
          const srcFile = fs.openSync(fileItem.value, fs.OpenMode.READ_ONLY);
          const dstFile = fs.openSync(savedUris[0], fs.OpenMode.CREATE | fs.OpenMode.WRITE_ONLY | fs.OpenMode.TRUNC);
          try {
            const chunk = new ArrayBuffer(262144);
            while (true) {
              const n = fs.readSync(srcFile.fd, chunk);
              if (n <= 0) break;
              fs.writeSync(dstFile.fd, n === chunk.byteLength ? chunk : chunk.slice(0, n));
            }
          } finally {
            fs.closeSync(dstFile);
            fs.closeSync(srcFile);
          }
          return true;
        }
      } catch (saveErr) {
        hilog.warn(DOMAIN, BRIDGE_TAG, 'DocumentViewPicker.save fallback failed: %{public}s', String(saveErr));
      }
    }
    return false;
  }
}

function hasRequestedBundlePermission(permName: string): boolean {
  try {
    const info = bundleManager.getBundleInfoForSelfSync(
      bundleManager.BundleFlag.GET_BUNDLE_INFO_WITH_REQUESTED_PERMISSION
    );
    const reqs = info.reqPermissionDetails ?? [];
    for (const p of reqs) {
      if (p.name === permName) return true;
    }
  } catch (_) {}
  return false;
}

export async function requestHarmonyPermission(
  uiContext: common.UIAbilityContext | undefined,
  permissionKeyRaw: string
): Promise<boolean> {
  const key = permissionKeyRaw.trim().toLowerCase();
  if (!uiContext || key.length === 0) return false;
  let perms: Array<Permissions> = [];
  if (key === 'camera') {
    perms = ['ohos.permission.CAMERA'];
  } else if (key === 'microphone' || key === 'mic' || key === 'audio') {
    perms = ['ohos.permission.MICROPHONE'];
  } else if (key === 'location') {
    perms = ['ohos.permission.APPROXIMATELY_LOCATION', 'ohos.permission.LOCATION'];
  } else if (key === 'bluetooth') {
    perms = ['ohos.permission.ACCESS_BLUETOOTH'];
  } else if (key === 'photos' || key === 'photo' || key === 'medialibrary') {
    if (hasRequestedBundlePermission('ohos.permission.READ_IMAGEVIDEO')) {
      perms = ['ohos.permission.READ_IMAGEVIDEO'];
    } else {
      // HarmonyOS PhotoViewPicker provides user-consented gallery access without broad READ_IMAGEVIDEO ACL.
      hilog.info(DOMAIN, BRIDGE_TAG, 'Photos permission backed by system PhotoViewPicker -> granted');
      return true;
    }
  } else {
    hilog.warn(DOMAIN, BRIDGE_TAG, 'Unknown iOS permission key: %{public}s', key);
    return false;
  }

  try {
    const atManager = abilityAccessCtrl.createAtManager();
    const res = await atManager.requestPermissionsFromUser(uiContext, perms);
    const results = res.authResults ?? [];
    const granted = results.some((code: number) => code === abilityAccessCtrl.GrantStatus.PERMISSION_GRANTED);
    hilog.info(DOMAIN, BRIDGE_TAG, 'HarmonyOS permission %{public}s -> granted=%{public}s results=%{public}s',
      key, String(granted), JSON.stringify(results));
    return granted;
  } catch (err) {
    hilog.warn(DOMAIN, BRIDGE_TAG, 'requestPermissionsFromUser(%{public}s) failed: %{public}s', key, String(err));
    return false;
  }
}

export function writeSystemPasteboardText(text: string): boolean {
  try {
    const data = pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, text);
    pasteboard.getSystemPasteboard().setDataSync(data);
    return true;
  } catch (err) {
    hilog.warn(DOMAIN, BRIDGE_TAG, 'writeSystemPasteboardText failed: %{public}s', String(err));
    return false;
  }
}

export function readSystemPasteboardText(): string {
  try {
    const pb = pasteboard.getSystemPasteboard();
    if (!pb.hasDataSync()) return '';
    const data = pb.getDataSync();
    return data.getPrimaryText() ?? '';
  } catch (_) {
    // Expected when ohos.permission.READ_PASTEBOARD is not granted by system policy.
    return '';
  }
}
