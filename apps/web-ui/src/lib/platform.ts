import type {
  ArtCraftBridgeConfig,
  ConflictRecord,
  DaemonStatusSnapshot,
  PendingOp,
  TrackedFolder,
} from './types';

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInternals;
  }
}

const SERVER_URL_STORAGE_KEY = 'eggman_server_url';
const AUTH_TOKEN_STORAGE_KEY = 'eggman_auth_token';

export function isDesktopRuntime(): boolean {
  return typeof window !== 'undefined' && typeof window.__TAURI_INTERNALS__?.invoke === 'function';
}

export async function invokeDesktop<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (!isDesktopRuntime() || !window.__TAURI_INTERNALS__) {
    throw new Error(`Tauri command "${cmd}" is only available in the desktop runtime.`);
  }
  return window.__TAURI_INTERNALS__.invoke<T>(cmd, args);
}

export function normalizeServerUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return null;
  }
  const withScheme = /^[a-zA-Z][a-zA-Z\d+\-.]*:\/\//.test(trimmed)
    ? trimmed
    : `http://${trimmed}`;
  try {
    const parsed = new URL(withScheme);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      return null;
    }
    if (!parsed.hostname) {
      return null;
    }
    const cleanPath = parsed.pathname === '/' ? '' : parsed.pathname.replace(/\/+$/, '');
    return `${parsed.origin}${cleanPath}`;
  } catch {
    return null;
  }
}

export function getStoredServerUrl(): string {
  const saved = typeof localStorage !== 'undefined' ? localStorage.getItem(SERVER_URL_STORAGE_KEY) : null;
  if (saved !== null && saved.trim() !== '') {
    return saved.trim().replace(/\/+$/, '');
  }
  return '';
}

export function setStoredServerUrl(url: string): void {
  if (typeof localStorage === 'undefined') {
    return;
  }
  const clean = url.trim().replace(/\/+$/, '');
  if (clean === '') {
    localStorage.removeItem(SERVER_URL_STORAGE_KEY);
  } else {
    localStorage.setItem(SERVER_URL_STORAGE_KEY, clean);
  }
}

export function getStoredToken(): string | null {
  if (typeof localStorage === 'undefined') {
    return null;
  }
  return localStorage.getItem(AUTH_TOKEN_STORAGE_KEY);
}

export function setStoredToken(token: string | null): void {
  if (typeof localStorage === 'undefined') {
    return;
  }
  if (token === null || token.trim() === '') {
    localStorage.removeItem(AUTH_TOKEN_STORAGE_KEY);
  } else {
    localStorage.setItem(AUTH_TOKEN_STORAGE_KEY, token);
  }
}

export interface AddSyncFolderParams {
  localPath: string;
  workspaceId: string;
  serverUrl: string;
  ignorePatterns?: string[];
}

export const desktopBridge = {
  getDaemonStatus: (): Promise<DaemonStatusSnapshot> =>
    invokeDesktop<DaemonStatusSnapshot>('get_daemon_status'),

  pickLocalFolder: (): Promise<string | null> =>
    invokeDesktop<string | null>('pick_local_folder'),

  addSyncFolder: (params: AddSyncFolderParams): Promise<TrackedFolder> =>
    invokeDesktop<TrackedFolder>('add_sync_folder', {
      localPath: params.localPath,
      workspaceId: params.workspaceId,
      serverUrl: params.serverUrl,
      ignorePatterns: params.ignorePatterns ?? [],
    }),

  removeSyncFolder: (folderId: string): Promise<void> =>
    invokeDesktop<void>('remove_sync_folder', { folderId }),

  setSyncPaused: (paused: boolean): Promise<DaemonStatusSnapshot> =>
    invokeDesktop<DaemonStatusSnapshot>('set_sync_paused', { paused }),

  triggerSyncNow: (): Promise<void> => invokeDesktop<void>('trigger_sync_now'),

  getSyncQueue: (): Promise<PendingOp[]> => invokeDesktop<PendingOp[]>('get_sync_queue'),

  getLocalConflicts: (includeResolved = false): Promise<ConflictRecord[]> =>
    invokeDesktop<ConflictRecord[]>('get_local_conflicts', { includeResolved }),

  resolveLocalConflict: (conflictId: string): Promise<void> =>
    invokeDesktop<void>('resolve_local_conflict', { conflictId }),

  getAutostartEnabled: (): Promise<boolean> =>
    invokeDesktop<boolean>('get_autostart_enabled'),

  setAutostartEnabled: (enabled: boolean): Promise<boolean> =>
    invokeDesktop<boolean>('set_autostart_enabled', { enabled }),

  setArtcraftConfig: (config: ArtCraftBridgeConfig): Promise<DaemonStatusSnapshot> =>
    invokeDesktop<DaemonStatusSnapshot>('set_artcraft_config', { config }),

  setDaemonAuthToken: (token: string): Promise<void> =>
    invokeDesktop<void>('set_daemon_auth_token', { token }),
};
