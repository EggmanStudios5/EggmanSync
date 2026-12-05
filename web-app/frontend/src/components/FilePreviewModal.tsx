import { useEffect, useState } from 'react';
import { DownloadIcon } from './Icons';
import { ModalDialog } from './ModalDialog';
import type { EggmanApiClient } from '../lib/api';
import { formatBytes, formatRelativeTime, getPreviewKind, splitPath } from '../lib/format';
import type { FileEntryDto } from '../lib/types';

interface FilePreviewModalProps {
  entry: FileEntryDto | null;
  api: EggmanApiClient | null;
  onClose: () => void;
  onDownload: (entry: FileEntryDto) => void;
}

export function FilePreviewModal({
  entry,
  api,
  onClose,
  onDownload,
}: FilePreviewModalProps) {
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  const [textBody, setTextBody] = useState<string | null>(null);

  useEffect(() => {
    if (!entry || !api) {
      setImageUrl(null);
      setTextBody(null);
      setError(null);
      return;
    }

    const kind = getPreviewKind(entry.path);
    if (kind === 'none') {
      setImageUrl(null);
      setTextBody(null);
      setError(null);
      return;
    }

    let cancelled = false;
    let createdObjectUrl: string | null = null;
    setLoading(true);
    setError(null);
    setImageUrl(null);
    setTextBody(null);

    api
      .downloadFileBlob(entry.workspace_id, entry.path, true)
      .then(async (blob) => {
        if (cancelled) {
          return;
        }
        if (kind === 'image') {
          createdObjectUrl = URL.createObjectURL(blob);
          setImageUrl(createdObjectUrl);
        } else {
          const text = await blob.slice(0, 512 * 1024).text();
          if (!cancelled) {
            setTextBody(text);
          }
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : 'Preview failed');
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false);
        }
      });

    return () => {
      cancelled = true;
      if (createdObjectUrl) {
        URL.revokeObjectURL(createdObjectUrl);
      }
    };
  }, [entry, api]);

  const title = entry ? splitPath(entry.path).name : 'Preview';
  const previewKind = entry ? getPreviewKind(entry.path) : 'none';

  return (
    <ModalDialog open={entry !== null} title={title} onClose={onClose} maxWidthClass="max-w-3xl">
      {entry && (
        <div className="space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-slate-50 px-3.5 py-2.5 text-xs text-slate-600">
            <div className="flex flex-wrap items-center gap-3">
              <span className="font-mono text-slate-700">{entry.path}</span>
              <span>{formatBytes(entry.size_bytes)}</span>
              <span className="rounded bg-slate-200 px-1.5 py-0.5 font-medium text-slate-700">
                v{entry.revision}
              </span>
              <span>Modified {formatRelativeTime(entry.modified_at)}</span>
              {entry.modified_by_device && <span>by {entry.modified_by_device}</span>}
            </div>
            <button
              type="button"
              onClick={() => onDownload(entry)}
              className="inline-flex items-center gap-1.5 rounded-lg bg-blue-600 px-3 py-1.5 font-medium text-white transition hover:bg-blue-700"
            >
              <DownloadIcon className="h-3.5 w-3.5" />
              Download
            </button>
          </div>

          {entry.content_hash && (
            <div className="text-[11px] text-slate-400">
              BLAKE3: <span className="font-mono">{entry.content_hash}</span>
            </div>
          )}

          {loading && (
            <div className="flex h-56 items-center justify-center rounded-xl border border-slate-200 bg-slate-50 text-sm text-slate-500">
              Loading preview...
            </div>
          )}

          {error && (
            <div className="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
              {error}
            </div>
          )}

          {!loading && !error && previewKind === 'image' && imageUrl && (
            <div className="flex max-h-[60vh] items-center justify-center overflow-auto rounded-xl border border-slate-200 bg-slate-900/5 p-3">
              <img
                src={imageUrl}
                alt={title}
                className="max-h-[55vh] max-w-full rounded-lg object-contain"
              />
            </div>
          )}

          {!loading && !error && previewKind === 'text' && textBody !== null && (
            <pre className="max-h-[55vh] overflow-auto rounded-xl border border-slate-200 bg-slate-900 p-4 font-mono text-xs leading-relaxed text-slate-100">
              {textBody}
            </pre>
          )}

          {!loading && !error && previewKind === 'none' && (
            <div className="flex h-44 flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-slate-300 bg-slate-50 text-sm text-slate-500">
              <p>Inline preview is not available for this binary file format.</p>
              <button
                type="button"
                onClick={() => onDownload(entry)}
                className="text-xs font-medium text-blue-600 hover:underline"
              >
                Download file to inspect locally
              </button>
            </div>
          )}
        </div>
      )}
    </ModalDialog>
  );
}
