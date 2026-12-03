import { PauseIcon, PlayIcon, SyncIcon } from './Icons';
import { formatRelativeTime } from '../lib/format';
import type { DaemonStatusSnapshot } from '../lib/types';

interface DesktopStatusBarProps {
  status: DaemonStatusSnapshot | null;
  onTogglePause: () => void;
  onSyncNow: () => void;
}

export function DesktopStatusBar({
  status,
  onTogglePause,
  onSyncNow,
}: DesktopStatusBarProps) {
  if (!status) {
    return (
      <footer className="flex items-center justify-between border-t border-slate-200 bg-white px-4 py-1.5 text-xs text-slate-500">
        <span>Connecting to desktop sync daemon...</span>
      </footer>
    );
  }

  const badge = (() => {
    switch (status.connection) {
      case 'online':
        return { dot: 'bg-emerald-500', label: 'Synced' };
      case 'syncing':
        return { dot: 'bg-blue-500 animate-pulse', label: 'Syncing...' };
      case 'paused':
        return { dot: 'bg-slate-400', label: 'Paused' };
      case 'offline':
        return { dot: 'bg-amber-500', label: 'Offline (queued)' };
      case 'auth_error':
        return { dot: 'bg-red-500', label: 'Auth required' };
    }
  })();

  return (
    <footer className="flex flex-wrap items-center justify-between gap-3 border-t border-slate-200 bg-white px-4 py-1.5 text-xs text-slate-600">
      <div className="flex items-center gap-4">
        <span className="flex items-center gap-1.5 font-medium text-slate-800">
          <span className={`h-2 w-2 rounded-full ${badge.dot}`} />
          {badge.label}
        </span>

        <span>
          {status.tracked_folders.length}{' '}
          {status.tracked_folders.length === 1 ? 'folder' : 'folders'} tracked
        </span>

        {status.pending_ops > 0 && (
          <span className="rounded-md bg-blue-50 px-2 py-0.5 font-medium text-blue-700">
            {status.pending_ops} queued
          </span>
        )}

        {status.unresolved_conflicts > 0 && (
          <span className="rounded-md bg-amber-50 px-2 py-0.5 font-medium text-amber-800">
            {status.unresolved_conflicts} conflict{status.unresolved_conflicts === 1 ? '' : 's'}
          </span>
        )}

        {status.last_sync_at && (
          <span className="hidden text-slate-400 sm:inline">
            Last sync {formatRelativeTime(status.last_sync_at)}
          </span>
        )}
      </div>

      <div className="flex items-center gap-2">
        <button
          type="button"
          onClick={onSyncNow}
          disabled={status.paused}
          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2 py-1 font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50"
        >
          <SyncIcon className="h-3.5 w-3.5" />
          Sync Now
        </button>

        <button
          type="button"
          onClick={onTogglePause}
          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2 py-1 font-medium text-slate-700 transition hover:bg-slate-50"
        >
          {status.paused ? (
            <>
              <PlayIcon className="h-3.5 w-3.5" />
              Resume
            </>
          ) : (
            <>
              <PauseIcon className="h-3.5 w-3.5" />
              Pause
            </>
          )}
        </button>
      </div>
    </footer>
  );
}
