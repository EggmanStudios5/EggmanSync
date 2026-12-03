export function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes / 1024;
  let unitIdx = 0;
  while (value >= 1024 && unitIdx < units.length - 1) {
    value /= 1024;
    unitIdx += 1;
  }
  return `${value >= 10 ? value.toFixed(0) : value.toFixed(1)} ${units[unitIdx]}`;
}

export function formatRelativeTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  const diffSecs = Math.round((Date.now() - date.getTime()) / 1000);
  if (diffSecs < 60) {
    return 'Just now';
  }
  const mins = Math.floor(diffSecs / 60);
  if (mins < 60) {
    return `${mins}m ago`;
  }
  const hours = Math.floor(mins / 60);
  if (hours < 24) {
    return `${hours}h ago`;
  }
  const days = Math.floor(hours / 24);
  if (days < 7) {
    return `${days}d ago`;
  }
  return date.toLocaleDateString();
}

export function splitPath(relPath: string): { parent: string; name: string } {
  const idx = relPath.lastIndexOf('/');
  if (idx === -1) {
    return { parent: '', name: relPath };
  }
  return {
    parent: relPath.slice(0, idx),
    name: relPath.slice(idx + 1),
  };
}

export function joinPath(parent: string, name: string): string {
  const cleanParent = parent.replace(/^\/+|\/+$/g, '');
  const cleanName = name.replace(/^\/+|\/+$/g, '');
  if (!cleanParent) {
    return cleanName;
  }
  if (!cleanName) {
    return cleanParent;
  }
  return `${cleanParent}/${cleanName}`;
}

export interface ParsedConflictName {
  originalPath: string;
  deviceName: string;
  timestamp: number;
}

const CONFLICT_MARKER = '.conflict-';

export function parseConflictName(relPath: string): ParsedConflictName | null {
  const { parent, name } = splitPath(relPath);
  const markerIdx = name.lastIndexOf(CONFLICT_MARKER);
  if (markerIdx <= 0) {
    return null;
  }

  const stem = name.slice(0, markerIdx);
  const afterMarker = name.slice(markerIdx + CONFLICT_MARKER.length);
  const dotIdx = afterMarker.indexOf('.');

  let metaPart = afterMarker;
  let ext: string | null = null;
  if (dotIdx !== -1) {
    metaPart = afterMarker.slice(0, dotIdx);
    ext = afterMarker.slice(dotIdx + 1);
    if (!ext || ext.includes('.')) {
      return null;
    }
  }

  const dashIdx = metaPart.lastIndexOf('-');
  if (dashIdx <= 0 || dashIdx === metaPart.length - 1) {
    return null;
  }

  const beforeDash = metaPart.slice(0, dashIdx);
  const afterDash = metaPart.slice(dashIdx + 1);
  if (!/^\d+$/.test(afterDash)) {
    return null;
  }

  let deviceName = beforeDash;
  let tsStr = afterDash;
  if (beforeDash.endsWith('-')) {
    deviceName = beforeDash.slice(0, -1);
    tsStr = `-${afterDash}`;
  }
  if (!deviceName) {
    return null;
  }

  const timestamp = Number.parseInt(tsStr, 10);
  if (!Number.isFinite(timestamp)) {
    return null;
  }

  const origName = ext ? `${stem}.${ext}` : stem;
  return {
    originalPath: joinPath(parent, origName),
    deviceName,
    timestamp,
  };
}

export function isConflictPath(relPath: string): boolean {
  return parseConflictName(relPath) !== null;
}

const IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg']);
const TEXT_EXTS = new Set([
  'txt',
  'md',
  'json',
  'toml',
  'yaml',
  'yml',
  'rs',
  'ts',
  'tsx',
  'js',
  'jsx',
  'css',
  'html',
  'htm',
  'xml',
  'log',
  'csv',
  'ini',
  'conf',
  'sh',
]);

export function getPreviewKind(relPath: string): 'image' | 'text' | 'none' {
  const dotIdx = relPath.lastIndexOf('.');
  if (dotIdx === -1) {
    return 'none';
  }
  const ext = relPath.slice(dotIdx + 1).toLowerCase();
  if (IMAGE_EXTS.has(ext)) {
    return 'image';
  }
  if (TEXT_EXTS.has(ext)) {
    return 'text';
  }
  return 'none';
}

export interface FormatErrorOptions {
  fallback?: string;
  serverUrl?: string;
}

const NETWORK_ERROR_PATTERN =
  /failed to fetch|load failed|networkerror|network request failed|connection refused|could not connect|err_connection|econnrefused|enotfound|etimedout|unreachable/i;

function toSentence(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) {
    return '';
  }
  const capitalized = trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
  return /[.!?]$/.test(capitalized) ? capitalized : `${capitalized}.`;
}

export function formatUserError(err: unknown, options?: FormatErrorOptions): string {
  const fallback = options?.fallback ?? 'Something went wrong. Please try again.';
  const targetLabel = options?.serverUrl?.trim();

  if (err && typeof err === 'object' && 'status' in err && typeof err.status === 'number') {
    const status = err.status;
    const code = 'code' in err && typeof err.code === 'string' ? err.code : '';
    const msg = 'message' in err && typeof err.message === 'string' ? err.message : '';

    if (code === 'INVALID_CREDENTIALS') {
      return 'Incorrect username or password. Please try again.';
    }
    if (status === 401) {
      if (msg.toLowerCase().includes('password') || msg.toLowerCase().includes('credentials')) {
        return 'Incorrect username or password. Please try again.';
      }
      return 'Authentication failed. Your session or device token may be invalid or revoked.';
    }
    if (status === 403) {
      return 'You do not have permission to perform this action.';
    }
    if (code === 'SETUP_COMPLETED') {
      return 'Initial setup is already complete on this server. Sign in with your account instead.';
    }
    if (status === 413 || code === 'PAYLOAD_TOO_LARGE') {
      return 'This file exceeds the server upload size limit.';
    }
    if (status >= 500) {
      return 'The server encountered an internal error. Please try again in a moment.';
    }
    if (msg && !/^Request failed \(\d+\)$/.test(msg)) {
      return toSentence(msg);
    }
    if (status === 404) {
      return 'The requested item was not found on the server.';
    }
    return fallback;
  }

  const rawMessage =
    err instanceof Error
      ? err.message
      : typeof err === 'string'
        ? err
        : '';

  if (err instanceof TypeError || NETWORK_ERROR_PATTERN.test(rawMessage)) {
    return targetLabel
      ? `Unable to connect to ${targetLabel}. Check the server address and make sure the Eggman Sync server is running.`
      : 'Unable to connect to the Eggman Sync server. Check your connection and make sure the server is running.';
  }

  if (rawMessage.trim() !== '') {
    return toSentence(rawMessage);
  }

  return fallback;
}
