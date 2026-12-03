import { useMemo, useRef, useState, type DragEvent, type FormEvent } from 'react';
import {
  CodeIcon,
  DownloadIcon,
  EyeIcon,
  FileIcon,
  FolderIcon,
  GridIcon,
  ImageIcon,
  ListIcon,
  PlusIcon,
  RenameIcon,
  RestoreIcon,
  SearchIcon,
  SyncIcon,
  TrashIcon,
  UploadIcon,
} from './Icons';
import { ModalDialog } from './ModalDialog';
import {
  formatBytes,
  formatRelativeTime,
  getPreviewKind,
  isConflictPath,
  joinPath,
  splitPath,
} from '../lib/format';
import type { FileEntryDto, WorkspaceDto } from '../lib/types';

type BrowserMode = 'drive' | 'recent' | 'trash';

interface FileBrowserProps {
  mode: BrowserMode;
  workspace: WorkspaceDto | null;
  entries: FileEntryDto[];
  currentPath: string;
  loading: boolean;
  uploadingLabel: string | null;
  onNavigatePath: (nextPath: string) => void;
  onRefresh: () => void;
  onUploadFiles: (files: FileList | File[], targetFolder: string) => Promise<void>;
  onCreateFolder: (folderPath: string) => Promise<void>;
  onRenameEntry: (entry: FileEntryDto, newPath: string) => Promise<void>;
  onDeleteEntry: (entry: FileEntryDto, permanent: boolean) => Promise<void>;
  onRestoreEntry: (entry: FileEntryDto) => Promise<void>;
  onDownloadEntry: (entry: FileEntryDto) => void;
  onPreviewEntry: (entry: FileEntryDto) => void;
}

export function FileBrowser({
  mode,
  workspace,
  entries,
  currentPath,
  loading,
  uploadingLabel,
  onNavigatePath,
  onRefresh,
  onUploadFiles,
  onCreateFolder,
  onRenameEntry,
  onDeleteEntry,
  onRestoreEntry,
  onDownloadEntry,
  onPreviewEntry,
}: FileBrowserProps) {
  const [viewMode, setViewMode] = useState<'list' | 'grid'>('list');
  const [search, setSearch] = useState('');
  const [isDragging, setIsDragging] = useState(false);

  const [newFolderOpen, setNewFolderOpen] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');

  const [renameTarget, setRenameTarget] = useState<FileEntryDto | null>(null);
  const [renameValue, setRenameValue] = useState('');

  const fileInputRef = useRef<HTMLInputElement>(null);

  const visibleEntries = useMemo(() => {
    const q = search.trim().toLowerCase();

    if (mode === 'trash') {
      return entries
        .filter((e) => e.deleted_at !== null)
        .filter((e) => (q ? e.path.toLowerCase().includes(q) : true))
        .sort((a, b) => (b.deleted_at ?? '').localeCompare(a.deleted_at ?? ''));
    }

    if (mode === 'recent') {
      return entries
        .filter((e) => e.deleted_at === null && e.kind === 'file')
        .filter((e) => (q ? e.path.toLowerCase().includes(q) : true))
        .sort((a, b) => b.modified_at.localeCompare(a.modified_at))
        .slice(0, 100);
    }

    // Drive folder mode.
    const active = entries.filter((e) => e.deleted_at === null);
    const filtered = q
      ? active.filter((e) => e.path.toLowerCase().includes(q))
      : active.filter((e) => splitPath(e.path).parent === currentPath);

    return [...filtered].sort((a, b) => {
      if (a.kind !== b.kind) {
        return a.kind === 'folder' ? -1 : 1;
      }
      return a.path.localeCompare(b.path);
    });
  }, [entries, mode, currentPath, search]);

  if (!workspace) {
    return (
      <div className="flex flex-1 items-center justify-center p-8 text-sm text-slate-500">
        Create or select a workspace from the sidebar to browse and sync files.
      </div>
    );
  }

  const breadcrumbs = currentPath === '' ? [] : currentPath.split('/');

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (mode !== 'drive') {
      return;
    }
    e.preventDefault();
    setIsDragging(true);
  };

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (e.currentTarget.contains(e.relatedTarget as Node | null)) {
      return;
    }
    setIsDragging(false);
  };

  const handleDrop = async (e: DragEvent<HTMLDivElement>) => {
    if (mode !== 'drive') {
      return;
    }
    e.preventDefault();
    setIsDragging(false);
    if (e.dataTransfer.files.length > 0) {
      await onUploadFiles(e.dataTransfer.files, currentPath);
    }
  };

  const handleCreateFolderSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const trimmed = newFolderName.trim().replace(/^\/+|\/+$/g, '');
    if (!trimmed) {
      return;
    }
    await onCreateFolder(joinPath(currentPath, trimmed));
    setNewFolderName('');
    setNewFolderOpen(false);
  };

  const handleRenameSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!renameTarget) {
      return;
    }
    const trimmed = renameValue.trim().replace(/^\/+|\/+$/g, '');
    if (!trimmed || trimmed === renameTarget.path) {
      setRenameTarget(null);
      return;
    }
    await onRenameEntry(renameTarget, trimmed);
    setRenameTarget(null);
  };

  const renderEntryIcon = (entry: FileEntryDto) => {
    if (entry.kind === 'folder') {
      return <FolderIcon className="h-5 w-5 shrink-0 text-blue-600" />;
    }
    const kind = getPreviewKind(entry.path);
    if (kind === 'image') {
      return <ImageIcon className="h-5 w-5 shrink-0 text-emerald-600" />;
    }
    if (kind === 'text') {
      return <CodeIcon className="h-5 w-5 shrink-0 text-indigo-600" />;
    }
    return <FileIcon className="h-5 w-5 shrink-0 text-slate-500" />;
  };

  const titleHeading =
    mode === 'trash'
      ? `${workspace.name} — Trash`
      : mode === 'recent'
        ? `${workspace.name} — Recent Files`
        : workspace.name;

  return (
    <div
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className="relative flex flex-1 flex-col overflow-hidden"
    >
      {isDragging && (
        <div className="pointer-events-none absolute inset-4 z-20 flex items-center justify-center rounded-2xl border-2 border-dashed border-blue-500 bg-blue-50/90 text-sm font-semibold text-blue-700">
          Drop files to upload into {currentPath || workspace.name}
        </div>
      )}

      {/* Top Toolbar */}
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-200 bg-white px-5 py-3">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5 text-sm">
          {mode === 'drive' ? (
            <nav aria-label="Breadcrumb" className="flex flex-wrap items-center gap-1">
              <button
                type="button"
                onClick={() => onNavigatePath('')}
                className={`rounded-lg px-2 py-1 font-semibold transition ${
                  currentPath === ''
                    ? 'text-slate-900'
                    : 'text-slate-500 hover:bg-slate-100 hover:text-slate-900'
                }`}
              >
                {workspace.name}
              </button>
              {breadcrumbs.map((segment, index) => {
                const segPath = breadcrumbs.slice(0, index + 1).join('/');
                const isLast = index === breadcrumbs.length - 1;
                return (
                  <span key={segPath} className="flex items-center gap-1">
                    <span className="text-slate-400">/</span>
                    <button
                      type="button"
                      onClick={() => onNavigatePath(segPath)}
                      className={`rounded-lg px-2 py-1 transition ${
                        isLast
                          ? 'font-semibold text-slate-900'
                          : 'font-medium text-slate-500 hover:bg-slate-100 hover:text-slate-900'
                      }`}
                    >
                      {segment}
                    </button>
                  </span>
                );
              })}
            </nav>
          ) : (
            <h2 className="text-base font-semibold text-slate-900">{titleHeading}</h2>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <SearchIcon className="pointer-events-none absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-400" />
            <input
              type="search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search files..."
              aria-label="Search files"
              className="w-44 rounded-xl border border-slate-200 bg-slate-50 py-1.5 pl-8 pr-3 text-sm text-slate-900 outline-none transition focus:w-56 focus:border-blue-500 focus:bg-white"
            />
          </div>

          <div className="flex rounded-xl border border-slate-200 bg-slate-50 p-0.5">
            <button
              type="button"
              onClick={() => setViewMode('list')}
              aria-label="List view"
              aria-pressed={viewMode === 'list'}
              className={`rounded-lg p-1.5 transition ${
                viewMode === 'list'
                  ? 'bg-white text-slate-900 shadow-xs'
                  : 'text-slate-500 hover:text-slate-800'
              }`}
            >
              <ListIcon className="h-4 w-4" />
            </button>
            <button
              type="button"
              onClick={() => setViewMode('grid')}
              aria-label="Grid view"
              aria-pressed={viewMode === 'grid'}
              className={`rounded-lg p-1.5 transition ${
                viewMode === 'grid'
                  ? 'bg-white text-slate-900 shadow-xs'
                  : 'text-slate-500 hover:text-slate-800'
              }`}
            >
              <GridIcon className="h-4 w-4" />
            </button>
          </div>

          {mode === 'drive' && (
            <>
              <input
                ref={fileInputRef}
                type="file"
                multiple
                className="hidden"
                onChange={(e) => {
                  if (e.target.files && e.target.files.length > 0) {
                    void onUploadFiles(e.target.files, currentPath);
                    e.target.value = '';
                  }
                }}
              />
              <button
                type="button"
                onClick={() => fileInputRef.current?.click()}
                className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-3 py-1.5 text-sm font-medium text-white shadow-xs transition hover:bg-blue-700"
              >
                <UploadIcon className="h-4 w-4" />
                Upload
              </button>
              <button
                type="button"
                onClick={() => {
                  setNewFolderName('');
                  setNewFolderOpen(true);
                }}
                className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 bg-white px-3 py-1.5 text-sm font-medium text-slate-700 transition hover:bg-slate-50"
              >
                <PlusIcon className="h-4 w-4" />
                New Folder
              </button>
            </>
          )}

          <button
            type="button"
            onClick={onRefresh}
            aria-label="Refresh files"
            className="rounded-xl border border-slate-200 bg-white p-1.5 text-slate-600 transition hover:bg-slate-50"
          >
            <SyncIcon className={`h-4 w-4 ${loading ? 'animate-spin' : ''}`} />
          </button>
        </div>
      </header>

      {uploadingLabel && (
        <div className="border-b border-blue-100 bg-blue-50 px-5 py-2 text-xs font-medium text-blue-700">
          {uploadingLabel}
        </div>
      )}

      {/* Main Content */}
      <div className="flex-1 overflow-y-auto p-5">
        {visibleEntries.length === 0 ? (
          <div className="flex h-64 flex-col items-center justify-center gap-2 rounded-2xl border border-dashed border-slate-300 bg-white p-6 text-center">
            <FolderIcon className="h-10 w-10 text-slate-300" />
            <p className="text-sm font-medium text-slate-700">
              {search.trim()
                ? 'No matching files or folders'
                : mode === 'trash'
                  ? 'Trash is empty'
                  : mode === 'recent'
                    ? 'No recent files yet'
                    : 'This folder is empty'}
            </p>
            {mode === 'drive' && !search.trim() && (
              <p className="text-xs text-slate-500">
                Drag and drop files here, or click Upload to add files.
              </p>
            )}
          </div>
        ) : viewMode === 'grid' ? (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
            {visibleEntries.map((entry) => {
              const name = splitPath(entry.path).name;
              const isConflict = isConflictPath(entry.path);
              return (
                <div
                  key={entry.id}
                  className="group flex flex-col justify-between rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs transition hover:border-blue-300 hover:shadow-sm"
                >
                  <div className="flex items-start justify-between gap-2">
                    <button
                      type="button"
                      onClick={() =>
                        entry.kind === 'folder' && mode === 'drive'
                          ? onNavigatePath(entry.path)
                          : entry.kind === 'file' && mode !== 'trash'
                            ? onPreviewEntry(entry)
                            : undefined
                      }
                      className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
                    >
                      {renderEntryIcon(entry)}
                      <div className="min-w-0">
                        <div className="truncate text-sm font-medium text-slate-900">{name}</div>
                        <div className="truncate text-xs text-slate-400">
                          {entry.kind === 'folder' ? 'Folder' : formatBytes(entry.size_bytes)}
                        </div>
                      </div>
                    </button>
                  </div>

                  <div className="mt-4 flex items-center justify-between gap-2 border-t border-slate-100 pt-2.5 text-xs">
                    <div className="flex items-center gap-1.5">
                      <span className="rounded bg-slate-100 px-1.5 py-0.5 font-medium text-slate-600">
                        v{entry.revision}
                      </span>
                      {isConflict && (
                        <span className="rounded bg-amber-100 px-1.5 py-0.5 font-medium text-amber-800">
                          Conflict
                        </span>
                      )}
                    </div>

                    <div className="flex items-center gap-1">
                      {mode === 'trash' ? (
                        <>
                          <button
                            type="button"
                            onClick={() => void onRestoreEntry(entry)}
                            title="Restore"
                            className="rounded-lg p-1 text-emerald-600 hover:bg-emerald-50"
                          >
                            <RestoreIcon className="h-4 w-4" />
                          </button>
                          <button
                            type="button"
                            onClick={() => void onDeleteEntry(entry, true)}
                            title="Delete permanently"
                            className="rounded-lg p-1 text-red-600 hover:bg-red-50"
                          >
                            <TrashIcon className="h-4 w-4" />
                          </button>
                        </>
                      ) : (
                        <>
                          {entry.kind === 'file' && (
                            <button
                              type="button"
                              onClick={() => onDownloadEntry(entry)}
                              title="Download"
                              className="rounded-lg p-1 text-slate-500 hover:bg-slate-100 hover:text-slate-800"
                            >
                              <DownloadIcon className="h-4 w-4" />
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={() => {
                              setRenameTarget(entry);
                              setRenameValue(entry.path);
                            }}
                            title="Rename or move"
                            className="rounded-lg p-1 text-slate-500 hover:bg-slate-100 hover:text-slate-800"
                          >
                            <RenameIcon className="h-4 w-4" />
                          </button>
                          <button
                            type="button"
                            onClick={() => void onDeleteEntry(entry, false)}
                            title="Move to trash"
                            className="rounded-lg p-1 text-slate-500 hover:bg-red-50 hover:text-red-600"
                          >
                            <TrashIcon className="h-4 w-4" />
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        ) : (
          <div
            tabIndex={0}
            role="region"
            aria-label="Files and folders"
            className="drive-table-wrap rounded-2xl border border-slate-200 bg-white shadow-2xs"
          >
            <table className="drive-table text-left text-sm">
              <thead className="bg-slate-50 text-xs font-semibold uppercase tracking-wide text-slate-500">
                <tr>
                  <th className="border-b border-slate-200 px-4 py-3">Name</th>
                  <th className="border-b border-slate-200 px-4 py-3">Version</th>
                  <th className="border-b border-slate-200 px-4 py-3">Size</th>
                  <th className="border-b border-slate-200 px-4 py-3">Modified</th>
                  <th className="border-b border-slate-200 px-4 py-3 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100">
                {visibleEntries.map((entry) => {
                  const name =
                    mode === 'drive' && !search.trim() ? splitPath(entry.path).name : entry.path;
                  const isConflict = isConflictPath(entry.path);

                  return (
                    <tr key={entry.id} className="transition hover:bg-slate-50/80">
                      <td className="px-4 py-2.5">
                        <button
                          type="button"
                          onClick={() =>
                            entry.kind === 'folder' && mode === 'drive'
                              ? onNavigatePath(entry.path)
                              : entry.kind === 'file' && mode !== 'trash'
                                ? onPreviewEntry(entry)
                                : undefined
                          }
                          className="flex items-center gap-2.5 text-left font-medium text-slate-900 hover:text-blue-700"
                        >
                          {renderEntryIcon(entry)}
                          <span className="truncate">{name}</span>
                        </button>
                      </td>

                      <td data-label="Version" className="px-4 py-2.5">
                        <div className="flex items-center gap-1.5">
                          <span className="rounded-md bg-slate-100 px-2 py-0.5 text-xs font-medium text-slate-600">
                            v{entry.revision}
                          </span>
                          {isConflict && (
                            <span className="rounded-md bg-amber-100 px-2 py-0.5 text-xs font-semibold text-amber-800">
                              Conflict
                            </span>
                          )}
                        </div>
                      </td>

                      <td data-label="Size" className="px-4 py-2.5 text-slate-600">
                        {entry.kind === 'folder' ? '—' : formatBytes(entry.size_bytes)}
                      </td>

                      <td data-label="Modified" className="px-4 py-2.5 text-slate-500">
                        <span>{formatRelativeTime(entry.modified_at)}</span>
                        {entry.modified_by_device && (
                          <span className="ml-1.5 text-xs text-slate-400">
                            ({entry.modified_by_device})
                          </span>
                        )}
                      </td>

                      <td className="px-4 py-2.5 text-right">
                        <div className="inline-flex items-center justify-end gap-1">
                          {mode === 'trash' ? (
                            <>
                              <button
                                type="button"
                                onClick={() => void onRestoreEntry(entry)}
                                title="Restore"
                                className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-xs font-medium text-emerald-700 hover:bg-emerald-50"
                              >
                                <RestoreIcon className="h-3.5 w-3.5" />
                                Restore
                              </button>
                              <button
                                type="button"
                                onClick={() => void onDeleteEntry(entry, true)}
                                title="Delete forever"
                                className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-xs font-medium text-red-600 hover:bg-red-50"
                              >
                                <TrashIcon className="h-3.5 w-3.5" />
                                Delete
                              </button>
                            </>
                          ) : (
                            <>
                              {entry.kind === 'file' && (
                                <>
                                  <button
                                    type="button"
                                    onClick={() => onPreviewEntry(entry)}
                                    title="Preview"
                                    aria-label={`Preview ${name}`}
                                    className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-800"
                                  >
                                    <EyeIcon className="h-4 w-4" />
                                  </button>
                                  <button
                                    type="button"
                                    onClick={() => onDownloadEntry(entry)}
                                    title="Download"
                                    aria-label={`Download ${name}`}
                                    className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-800"
                                  >
                                    <DownloadIcon className="h-4 w-4" />
                                  </button>
                                </>
                              )}
                              <button
                                type="button"
                                onClick={() => {
                                  setRenameTarget(entry);
                                  setRenameValue(entry.path);
                                }}
                                title="Rename or move"
                                aria-label={`Rename ${name}`}
                                className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-800"
                              >
                                <RenameIcon className="h-4 w-4" />
                              </button>
                              <button
                                type="button"
                                onClick={() => void onDeleteEntry(entry, false)}
                                title="Move to trash"
                                aria-label={`Trash ${name}`}
                                className="rounded-lg p-1.5 text-slate-500 hover:bg-red-50 hover:text-red-600"
                              >
                                <TrashIcon className="h-4 w-4" />
                              </button>
                            </>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </div>

      {/* New Folder Dialog */}
      <ModalDialog
        open={newFolderOpen}
        title="Create New Folder"
        onClose={() => setNewFolderOpen(false)}
      >
        <form onSubmit={handleCreateFolderSubmit} className="space-y-4">
          <div>
            <label htmlFor="new-folder-name" className="mb-1.5 block text-xs font-medium text-slate-700">
              Folder name {currentPath ? `(inside ${currentPath})` : ''}
            </label>
            <input
              id="new-folder-name"
              type="text"
              value={newFolderName}
              onChange={(e) => setNewFolderName(e.target.value)}
              required
              autoFocus
              placeholder="Assets"
              className="w-full rounded-xl border border-slate-300 px-3 py-2 text-sm outline-none focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
            />
          </div>
          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={() => setNewFolderOpen(false)}
              className="rounded-xl border border-slate-200 px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50"
            >
              Cancel
            </button>
            <button
              type="submit"
              className="rounded-xl bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700"
            >
              Create
            </button>
          </div>
        </form>
      </ModalDialog>

      {/* Rename / Move Dialog */}
      <ModalDialog
        open={renameTarget !== null}
        title="Rename or Move"
        onClose={() => setRenameTarget(null)}
      >
        <form onSubmit={handleRenameSubmit} className="space-y-4">
          <div>
            <label htmlFor="rename-path" className="mb-1.5 block text-xs font-medium text-slate-700">
              Workspace relative path
            </label>
            <input
              id="rename-path"
              type="text"
              value={renameValue}
              onChange={(e) => setRenameValue(e.target.value)}
              required
              autoFocus
              className="w-full rounded-xl border border-slate-300 px-3 py-2 font-mono text-sm outline-none focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
            />
          </div>
          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={() => setRenameTarget(null)}
              className="rounded-xl border border-slate-200 px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50"
            >
              Cancel
            </button>
            <button
              type="submit"
              className="rounded-xl bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700"
            >
              Save
            </button>
          </div>
        </form>
      </ModalDialog>
    </div>
  );
}
