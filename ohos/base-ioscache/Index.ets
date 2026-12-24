import { common } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';

export interface SharedCachePaths {
  sharedCachePath: string;
  iosRootPath: string;
  cacheReady: boolean;
}

const DYLD_CANDIDATES: string[] = [
  'dyld_shared_cache_arm64e',
  'dyld_shared_cache_arm64',
  'dyld_shared_cache'
];

/**
 * Resolves the shared `dyld_shared_cache` and minimal `ios-root` paths once across
 * all standalone iOS app instances sharing the `base_ioscache` HSP.
 */
export class SharedCacheLocator {
  private static cached: SharedCachePaths | null = null;

  static resolve(context?: common.Context): SharedCachePaths {
    if (SharedCacheLocator.cached !== null) {
      return SharedCacheLocator.cached;
    }

    const baseDirs: string[] = [];
    if (context) {
      if (context.filesDir) {
        baseDirs.push(`${context.filesDir}/base_ioscache`);
        baseDirs.push(context.filesDir);
      }
      if (context.bundleCodeDir) {
        baseDirs.push(`${context.bundleCodeDir}/base_ioscache/resources/rawfile`);
      }
    }
    // Shared on-device staging fallback for multi-app single-copy cache
    baseDirs.push('/data/storage/el2/base/haps/base_ioscache/files');
    baseDirs.push('/data/storage/el1/bundle/base_ioscache/resources/rawfile');
    baseDirs.push('/data/storage/el2/base/haps/entry/files');
    baseDirs.push('/data/local/tmp/harmonios/ioscache');

    let resolvedCache = '';
    let resolvedRoot = '';

    for (let i = 0; i < baseDirs.length; i++) {
      const dir = baseDirs[i];
      if (resolvedCache.length === 0) {
        for (let j = 0; j < DYLD_CANDIDATES.length; j++) {
          const candidate = `${dir}/${DYLD_CANDIDATES[j]}`;
          if (SharedCacheLocator.pathExists(candidate)) {
            resolvedCache = candidate;
            break;
          }
        }
      }
      if (resolvedRoot.length === 0) {
        const rootCandidate = `${dir}/ios-root`;
        if (SharedCacheLocator.pathExists(rootCandidate)) {
          resolvedRoot = rootCandidate;
        }
      }
      if (resolvedCache.length > 0 && resolvedRoot.length > 0) {
        break;
      }
    }

    const fallbackBase = baseDirs.length > 0 ? baseDirs[0] : '/data/storage/el2/base/files/base_ioscache';
    const result: SharedCachePaths = {
      sharedCachePath: resolvedCache.length > 0 ? resolvedCache : `${fallbackBase}/dyld_shared_cache_arm64e`,
      iosRootPath: resolvedRoot.length > 0 ? resolvedRoot : `${fallbackBase}/ios-root`,
      cacheReady: resolvedCache.length > 0
    };

    SharedCacheLocator.cached = result;
    return result;
  }

  static resetForTests(): void {
    SharedCacheLocator.cached = null;
  }

  private static pathExists(path: string): boolean {
    try {
      return fs.accessSync(path);
    } catch {
      return false;
    }
  }
}
