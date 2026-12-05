import { AlertIcon, CheckIcon, DownloadIcon, EyeIcon, TrashIcon } from './Icons';
import { formatBytes, formatRelativeTime, parseConflictName } from '../lib/format';
import { isDesktopRuntime } from '../lib/platform';
import type { ConflictRecord, FileEntryDto } from '../lib/types';

interface ConflictsViewProps {
  entries: FileEntryDto[];
  localConflicts: ConflictRecord[];
  onPreview: (entry: FileEntryDto) => void;
  onDownload: (entry: FileEntryDto) => void;
  onDeleteRemoteConflict: (entry: FileEntryDto) => Promise<void>;
  onResolveLocalConflict: (conflictId: string) => Promise<void>;
}

export function ConflictsView({
  entries,
  localConflicts,
  onPreview,
  onDownload,
  onDeleteRemoteConflict,
  onResolveLocalConflict,
}: ConflictsViewProps) {
  const remoteConflicts = entries.filter(
    (e) => e.deleted_at === null && e.kind === 'file' && parseConflictName(e.path) !== null,
  );
  const unresolvedLocal = localConflicts.filter((c) => c.resolved_at === null);

  return (
    <div className="flex-1 overflow-y-auto p-6">
      <div className="mx-auto max-w-4xl space-y-6">
        <div>
          <h2 className="text-lg font-semibold text-slate-900">Sync Conflicts</h2>
          <p className="mt-1 text-sm text-slate-500">
            Conflicting edits are always preserved side-by-side so neither version is overwritten.
          </p>
        </div>

        {isDesktopRuntime() && unresolvedLocal.length > 0 && (
          <section className="rounded-2xl border border-amber-200 bg-amber-50/70 p-4">
            <h3 className="mb-3 flex items-center gap-2 text-sm font-semibold text-amber-900">
              <AlertIcon className="h-4 w-4 text-amber-600" />
              Local Device Conflict Alerts ({unresolvedLocal.length})
            </h3>
            <div className="space-y-2">
              {unresolvedLocal.map((conflict) => (
                <div
                  key={conflict.id}
                  className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-200 bg-white px-4 py-3 text-sm"
                >
                  <div className="min-w-0">
                    <div className="font-mono text-xs font-semibold text-slate-900">
                      {conflict.conflict_path}
                    </div>
                    <div className="mt-0.5 text-xs text-slate-500">
                      Original: <span className="font-mono">{conflict.original_path}</span> • Remote
                      rev v{conflict.remote_revision} • {formatRelativeTime(conflict.detected_at)}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => void onResolveLocalConflict(conflict.id)}
                    className="inline-flex items-center gap-1.5 rounded-xl bg-amber-600 px-3 py-1.5 text-xs font-medium text-white transition hover:bg-amber-700"
                  >
                    <CheckIcon className="h-3.5 w-3.5" />
                    Mark Resolved
                  </button>
                </div>
              ))}
            </div>
          </section>
        )}

        <section className="rounded-2xl border border-slate-200 bg-white shadow-2xs">
          <div className="border-b border-slate-100 px-5 py-3.5">
            <h3 className="text-sm font-semibold text-slate-900">
              Preserved Conflict Copies in Workspace ({remoteConflicts.length})
            </h3>
          </div>

          {remoteConflicts.length === 0 ? (
            <div className="p-8 text-center text-sm text-slate-500">
              No conflict files found in the active workspace.
            </div>
          ) : (
            <div className="divide-y divide-slate-100">
              {remoteConflicts.map((entry) => {
                const parsed = parseConflictName(entry.path);
                return (
                  <div
                    key={entry.id}
                    className="flex flex-wrap items-center justify-between gap-3 px-5 py-3.5"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="truncate font-mono text-sm font-medium text-slate-900">
                          {entry.path}
                        </span>
                        <span className="rounded-md bg-amber-100 px-2 py-0.5 text-xs font-semibold text-amber-800">
                          Conflict Copy
                        </span>
                      </div>
                      <div className="mt-1 text-xs text-slate-500">
                        {parsed && (
                          <>
                            Original: <span className="font-mono">{parsed.originalPath}</span> •
                            Device: <span className="font-medium">{parsed.deviceName}</span> •{' '}
                          </>
                        )}
                        {formatBytes(entry.size_bytes)} • {formatRelativeTime(entry.modified_at)}
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5">
                      <button
                        type="button"
                        onClick={() => onPreview(entry)}
                        className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
                      >
                        <EyeIcon className="h-3.5 w-3.5" />
                        Preview
                      </button>
                      <button
                        type="button"
                        onClick={() => onDownload(entry)}
                        className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
                      >
                        <DownloadIcon className="h-3.5 w-3.5" />
                        Download
                      </button>
                      <button
                        type="button"
                        onClick={() => void onDeleteRemoteConflict(entry)}
                        className="inline-flex items-center gap-1 rounded-lg border border-red-200 px-2.5 py-1.5 text-xs font-medium text-red-600 hover:bg-red-50"
                      >
                        <TrashIcon className="h-3.5 w-3.5" />
                        Trash
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
