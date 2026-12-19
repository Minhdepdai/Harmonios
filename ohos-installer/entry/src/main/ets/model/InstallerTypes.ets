export const INSTALLER_DOMAIN: number = 0x484d;
export const AUTHOR_GITHUB_HANDLE: string = '@oboard';
export const AUTHOR_GITHUB_URL: string = 'https://github.com/oboard';

export type QueueItemStatus = 'pending' | 'copying' | 'installing' | 'done' | 'failed';

export interface QueuedInstallItem {
  id: number;
  name: string;
  sourceUri: string;
  localPath: string;
  status: QueueItemStatus;
  error: string;
}

export type RootfsCheckState = 'checked' | 'partial' | 'unchecked';

export interface RootfsVisibleNode {
  path: string;
  name: string;
  depth: number;
  hasChildren: boolean;
  expanded: boolean;
  loading: boolean;
  checkState: RootfsCheckState;
  hint: string;
}
