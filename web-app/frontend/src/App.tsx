import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react';
import { AuthScreen } from './components/AuthScreen';
import { ConflictsView } from './components/ConflictsView';
import { DesktopStatusBar } from './components/DesktopStatusBar';
import { FileBrowser } from './components/FileBrowser';
import { FilePreviewModal } from './components/FilePreviewModal';
import { AlertIcon } from './components/Icons';
import { ModalDialog } from './components/ModalDialog';
import { SettingsView } from './components/SettingsView';
import { Sidebar } from './components/Sidebar';
import { ApiError, EggmanApiClient } from './lib/api';
import { formatUserError, isConflictPath, joinPath, splitPath } from './lib/format';
import {
  desktopBridge,
  getStoredServerUrl,
  getStoredToken,
  isDesktopRuntime,
  normalizeServerUrl,
  setStoredServerUrl,
  setStoredToken,
} from './lib/platform';
import type {
  ConflictRecord,
  DaemonStatusSnapshot,
  FileEntryDto,
  NavSection,
  UserDto,
  WorkspaceDto,
} from './lib/types';

export function App() {
  const desktop = isDesktopRuntime();

  const [serverUrl, setServerUrl] = useState<string>(() => getStoredServerUrl());
  const [verifiedServerUrl, setVerifiedServerUrl] = useState<string | null>(null);
  const [token, setToken] = useState<string | null>(() => (desktop ? null : getStoredToken()));
  const [user, setUser] = useState<UserDto | null>(null);
  const [needsSetup, setNeedsSetup] = useState(false);
  const [bootLoading, setBootLoading] = useState(() => !desktop);
  const [authError, setAuthError] = useState<string | null>(null);

  const [workspaces, setWorkspaces] = useState<WorkspaceDto[]>([]);
  const [selectedWorkspaceId, setSelectedWorkspaceId] = useState<string | null>(null);
  const [section, setSection] = useState<NavSection>('drive');
  const [currentPath, setCurrentPath] = useState('');
  const [entries, setEntries] = useState<FileEntryDto[]>([]);
  const [manifestLoading, setManifestLoading] = useState(false);
  const [uploadingLabel, setUploadingLabel] = useState<string | null>(null);
  const [bannerError, setBannerError] = useState<string | null>(null);

  const [previewEntry, setPreviewEntry] = useState<FileEntryDto | null>(null);
  const [newWsModalOpen, setNewWsModalOpen] = useState(false);
  const [newWsName, setNewWsName] = useState('');
  const [workspaceToDelete, setWorkspaceToDelete] = useState<WorkspaceDto | null>(null);
  const [deletingWorkspace, setDeletingWorkspace] = useState(false);

  const [daemonStatus, setDaemonStatus] = useState<DaemonStatusSnapshot | null>(null);
  const [localConflicts, setLocalConflicts] = useState<ConflictRecord[]>([]);

  const api = useMemo(
    () => (token ? new EggmanApiClient(serverUrl, token) : null),
    [serverUrl, token],
  );

  const resolveTargetServerUrl = useCallback(
    (rawUrl: string): { ok: true; url: string } | { ok: false; message: string } => {
      const trimmed = rawUrl.trim();
      if (!trimmed) {
        if (desktop) {
          return {
            ok: false,
            message: 'Please enter your Eggman Sync server address (for example, http://127.0.0.1:8080).',
          };
        }
        return { ok: true, url: '' };
      }
      const normalized = normalizeServerUrl(trimmed);
      if (!normalized) {
        return {
          ok: false,
          message:
            'Please enter a valid server address starting with http:// or https:// (for example, http://127.0.0.1:8080).',
        };
      }
      return { ok: true, url: normalized };
    },
    [desktop],
  );

  const checkServerStatus = useCallback(async (targetUrl: string, existingToken: string | null) => {
    setBootLoading(true);
    setAuthError(null);
    const anonClient = new EggmanApiClient(targetUrl, null);
    try {
      const status = await anonClient.setupStatus();
      setNeedsSetup(status.needs_setup);
      if (targetUrl) {
        setVerifiedServerUrl(targetUrl);
      }

      if (existingToken && !status.needs_setup) {
        const authed = new EggmanApiClient(targetUrl, existingToken);
        try {
          const me = await authed.me();
          setUser(me);
          if (isDesktopRuntime()) {
            void desktopBridge.setDaemonAuthToken(existingToken).catch(() => undefined);
          }
        } catch {
          setStoredToken(null);
          setToken(null);
          setUser(null);
        }
      } else {
        setUser(null);
      }
    } catch (err) {
      setVerifiedServerUrl(null);
      setAuthError(
        formatUserError(err, {
          fallback: 'Unable to reach the Eggman Sync server.',
          serverUrl: targetUrl || undefined,
        }),
      );
    } finally {
      setBootLoading(false);
    }
  }, []);

  useEffect(() => {
    if (desktop) {
      // Desktop app goes straight to the login menu with zero startup connection attempts.
      return;
    }
    void checkServerStatus(serverUrl, token);
  }, []);

  const handleCheckServer = useCallback(
    async (rawUrl: string) => {
      setAuthError(null);
      const resolved = resolveTargetServerUrl(rawUrl);
      if (!resolved.ok) {
        setVerifiedServerUrl(null);
        setAuthError(resolved.message);
        return;
      }
      if (resolved.url) {
        setServerUrl(resolved.url);
        setStoredServerUrl(resolved.url);
      }
      const anonClient = new EggmanApiClient(resolved.url, null);
      try {
        const status = await anonClient.setupStatus();
        setNeedsSetup(status.needs_setup);
        setVerifiedServerUrl(
          resolved.url || (typeof window !== 'undefined' ? window.location.origin : 'local server'),
        );
      } catch (err) {
        setVerifiedServerUrl(null);
        setAuthError(
          formatUserError(err, {
            fallback: 'Unable to connect to the server.',
            serverUrl: resolved.url || undefined,
          }),
        );
      }
    },
    [resolveTargetServerUrl],
  );

  const loadWorkspaces = useCallback(async () => {
    if (!api || !user) {
      return;
    }
    try {
      const list = await api.listWorkspaces();
      setWorkspaces(list);
      setSelectedWorkspaceId((prev) => {
        if (prev && list.some((w) => w.id === prev)) {
          return prev;
        }
        return list[0]?.id ?? null;
      });
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to load workspaces from the server.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  }, [api, user, serverUrl]);

  useEffect(() => {
    if (user) {
      void loadWorkspaces();
    }
  }, [user, loadWorkspaces]);

  const loadManifest = useCallback(async () => {
    if (!api || !selectedWorkspaceId) {
      setEntries([]);
      return;
    }
    setManifestLoading(true);
    try {
      const manifest = await api.getManifest(selectedWorkspaceId, true);
      setEntries(manifest.entries);
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to load files for this workspace.',
          serverUrl: serverUrl || undefined,
        }),
      );
    } finally {
      setManifestLoading(false);
    }
  }, [api, selectedWorkspaceId, serverUrl]);

  useEffect(() => {
    void loadManifest();
  }, [loadManifest]);

  useEffect(() => {
    if (!api || !selectedWorkspaceId || !user) {
      return;
    }
    return api.connectWebSocket(selectedWorkspaceId, (event) => {
      if (event.type === 'workspace_deleted' || event.type === 'workspace_updated') {
        void loadWorkspaces();
        return;
      }
      if (event.type !== 'ping') {
        void loadManifest();
      }
    });
  }, [api, selectedWorkspaceId, user, loadManifest, loadWorkspaces]);

  const refreshDaemonStatus = useCallback(async () => {
    if (!desktop) {
      return;
    }
    try {
      const [status, conflicts] = await Promise.all([
        desktopBridge.getDaemonStatus(),
        desktopBridge.getLocalConflicts(false),
      ]);
      setDaemonStatus(status);
      setLocalConflicts(conflicts);
    } catch {
      // Daemon status may still be initializing.
    }
  }, [desktop]);

  useEffect(() => {
    if (!desktop || !user) {
      return;
    }
    void refreshDaemonStatus();
    const timer = window.setInterval(() => {
      void refreshDaemonStatus();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [desktop, user, refreshDaemonStatus]);

  const handleAuthSubmit = async (username: string, password: string) => {
    setAuthError(null);
    const resolved = resolveTargetServerUrl(serverUrl);
    if (!resolved.ok) {
      setAuthError(resolved.message);
      return;
    }

    const targetUrl = resolved.url;
    setServerUrl(targetUrl);
    setStoredServerUrl(targetUrl);

    const anonClient = new EggmanApiClient(targetUrl, null);
    try {
      const status = await anonClient.setupStatus();
      setNeedsSetup(status.needs_setup);
      const res = status.needs_setup
        ? await anonClient.setupAdmin(username, password)
        : await anonClient.login(username, password);
      setStoredToken(res.access_token);
      setToken(res.access_token);
      setUser(res.user);
      setNeedsSetup(false);
      setVerifiedServerUrl(null);
      if (desktop) {
        void desktopBridge.setDaemonAuthToken(res.access_token).catch(() => undefined);
      }
    } catch (err) {
      setAuthError(
        formatUserError(err, {
          fallback: 'Unable to sign in. Please check your credentials and try again.',
          serverUrl: targetUrl || undefined,
        }),
      );
    }
  };

  const handleTokenSubmit = async (deviceToken: string) => {
    setAuthError(null);
    const trimmed = deviceToken.trim();
    if (!trimmed) {
      setAuthError('Please paste a device sync token (starting with egm_).');
      return;
    }

    const resolved = resolveTargetServerUrl(serverUrl);
    if (!resolved.ok) {
      setAuthError(resolved.message);
      return;
    }

    const targetUrl = resolved.url;
    setServerUrl(targetUrl);
    setStoredServerUrl(targetUrl);

    const tokenClient = new EggmanApiClient(targetUrl, trimmed);
    try {
      const me = await tokenClient.me();
      setStoredToken(trimmed);
      setToken(trimmed);
      setUser(me);
      setNeedsSetup(false);
      setVerifiedServerUrl(null);
      if (desktop) {
        void desktopBridge.setDaemonAuthToken(trimmed).catch(() => undefined);
      }
    } catch (err) {
      setAuthError(
        formatUserError(err, {
          fallback: 'This device token was rejected. Check that it was copied completely and has not been revoked.',
          serverUrl: targetUrl || undefined,
        }),
      );
    }
  };

  const handleLogout = () => {
    setStoredToken(null);
    setToken(null);
    setUser(null);
    setWorkspaces([]);
    setSelectedWorkspaceId(null);
    setEntries([]);
    setCurrentPath('');
    setSection('drive');
    setBannerError(null);
    setAuthError(null);
    if (desktop) {
      void desktopBridge.setDaemonAuthToken('').catch(() => undefined);
    }
  };

  const handleCreateWorkspaceSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!api) {
      return;
    }
    const name = newWsName.trim();
    if (!name) {
      return;
    }
    try {
      const created = await api.createWorkspace(name);
      setWorkspaces((prev) => [...prev, created]);
      setSelectedWorkspaceId(created.id);
      setCurrentPath('');
      setSection('drive');
      setNewWsName('');
      setNewWsModalOpen(false);
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to create workspace.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  };

  const handleConfirmDeleteWorkspace = async () => {
    if (!api || !workspaceToDelete || deletingWorkspace) {
      return;
    }
    setDeletingWorkspace(true);
    setBannerError(null);
    const targetWs = workspaceToDelete;
    try {
      await api.deleteWorkspace(targetWs.id);

      if (desktop && daemonStatus) {
        const linked = daemonStatus.tracked_folders.filter((f) => f.workspace_id === targetWs.id);
        for (const folder of linked) {
          await desktopBridge.removeSyncFolder(folder.id).catch(() => undefined);
        }
        await refreshDaemonStatus();
      }

      const nextWorkspaces = workspaces.filter((w) => w.id !== targetWs.id);
      setWorkspaces(nextWorkspaces);
      if (selectedWorkspaceId === targetWs.id) {
        const fallbackId = nextWorkspaces[0]?.id ?? null;
        setSelectedWorkspaceId(fallbackId);
        setCurrentPath('');
        if (!fallbackId) {
          setEntries([]);
        }
      }
      setWorkspaceToDelete(null);
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: `Unable to delete workspace "${targetWs.name}".`,
          serverUrl: serverUrl || undefined,
        }),
      );
      setWorkspaceToDelete(null);
    } finally {
      setDeletingWorkspace(false);
    }
  };

  const handleUploadFiles = async (files: FileList | File[], targetFolder: string) => {
    if (!api || !selectedWorkspaceId) {
      return;
    }
    setBannerError(null);
    const list = Array.from(files);
    for (let i = 0; i < list.length; i += 1) {
      const file = list[i];
      const relPath = joinPath(targetFolder, file.name);
      const existing = entries.find((e) => e.path === relPath && e.deleted_at === null);
      setUploadingLabel(`Uploading ${file.name} (${i + 1}/${list.length})...`);
      try {
        await api.uploadFile(selectedWorkspaceId, relPath, file, existing?.revision);
      } catch (err) {
        if (err instanceof ApiError && err.status === 409) {
          setBannerError(
            `Conflict on "${relPath}": this file changed on the server since your view loaded. Refresh and try again.`,
          );
        } else {
          setBannerError(
            formatUserError(err, {
              fallback: `Unable to upload "${file.name}".`,
              serverUrl: serverUrl || undefined,
            }),
          );
        }
      }
    }
    setUploadingLabel(null);
    await loadManifest();
  };

  const handleDownloadEntry = async (entry: FileEntryDto) => {
    if (!api) {
      return;
    }
    setBannerError(null);
    try {
      const blob = await api.downloadFileBlob(entry.workspace_id, entry.path, false);
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = splitPath(entry.path).name;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to download file.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  };

  const handleCreateFolder = async (folderPath: string) => {
    if (!api || !selectedWorkspaceId) {
      return;
    }
    setBannerError(null);
    try {
      await api.createFolder(selectedWorkspaceId, folderPath);
      await loadManifest();
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to create folder.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  };

  const handleRenameEntry = async (entry: FileEntryDto, newPath: string) => {
    if (!api || !selectedWorkspaceId) {
      return;
    }
    setBannerError(null);
    try {
      await api.moveOrRename(selectedWorkspaceId, entry.path, newPath, entry.revision);
      await loadManifest();
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to rename item.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  };

  const handleDeleteEntry = async (entry: FileEntryDto, permanent: boolean) => {
    if (!api || !selectedWorkspaceId) {
      return;
    }
    setBannerError(null);
    try {
      await api.deleteEntry(selectedWorkspaceId, entry.path, permanent, entry.revision);
      await loadManifest();
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to delete item.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  };

  const handleRestoreEntry = async (entry: FileEntryDto) => {
    if (!api || !selectedWorkspaceId) {
      return;
    }
    setBannerError(null);
    try {
      await api.restoreEntry(selectedWorkspaceId, entry.path);
      await loadManifest();
    } catch (err) {
      setBannerError(
        formatUserError(err, {
          fallback: 'Unable to restore item from Trash.',
          serverUrl: serverUrl || undefined,
        }),
      );
    }
  };

  const activeWorkspace = workspaces.find((w) => w.id === selectedWorkspaceId) ?? null;
  const deletingWorkspaceLinkedFolders =
    workspaceToDelete && daemonStatus
      ? daemonStatus.tracked_folders.filter((f) => f.workspace_id === workspaceToDelete.id).length
      : 0;

  const remoteConflictCount = entries.filter(
    (e) => e.deleted_at === null && e.kind === 'file' && isConflictPath(e.path),
  ).length;
  const unresolvedLocalConflicts = localConflicts.filter((c) => c.resolved_at === null).length;
  const totalConflictBadge = remoteConflictCount + unresolvedLocalConflicts;
  const trashCount = entries.filter((e) => e.deleted_at !== null).length;

  if (bootLoading) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-slate-50 text-sm text-slate-500">
        Loading Eggman Sync...
      </div>
    );
  }

  if (!user || !api) {
    return (
      <AuthScreen
        needsSetup={needsSetup}
        serverUrl={serverUrl}
        verifiedServerUrl={verifiedServerUrl}
        loading={bootLoading}
        error={authError}
        onClearError={() => setAuthError(null)}
        onServerUrlChange={(next) => {
          setServerUrl(next);
          setVerifiedServerUrl(null);
        }}
        onCheckServer={handleCheckServer}
        onSubmit={handleAuthSubmit}
        onTokenSubmit={handleTokenSubmit}
      />
    );
  }

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-slate-50 text-slate-900">
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <Sidebar
          user={user}
          workspaces={workspaces}
          selectedWorkspaceId={selectedWorkspaceId}
          section={section}
          conflictCount={totalConflictBadge}
          trashCount={trashCount}
          trackedFolders={daemonStatus?.tracked_folders ?? []}
          onSelectWorkspace={(wsId) => {
            setSelectedWorkspaceId(wsId);
            setCurrentPath('');
            setSection('drive');
          }}
          onSelectSection={(nextSection) => setSection(nextSection)}
          onCreateWorkspace={() => {
            setNewWsName('');
            setNewWsModalOpen(true);
          }}
          onDeleteWorkspace={(ws) => setWorkspaceToDelete(ws)}
          onLogout={handleLogout}
        />

        <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {bannerError && (
            <div
              role="alert"
              className="flex items-center justify-between gap-3 border-b border-red-200 bg-red-50 px-5 py-2.5 text-xs font-medium text-red-800"
            >
              <span className="flex items-center gap-2">
                <AlertIcon className="h-4 w-4 shrink-0 text-red-600" aria-hidden="true" />
                <span>{bannerError}</span>
              </span>
              <button
                type="button"
                onClick={() => setBannerError(null)}
                className="shrink-0 underline hover:text-red-950"
              >
                Dismiss
              </button>
            </div>
          )}

          {(section === 'drive' || section === 'recent' || section === 'trash') && (
            <FileBrowser
              mode={section}
              workspace={activeWorkspace}
              entries={entries}
              currentPath={currentPath}
              loading={manifestLoading}
              uploadingLabel={uploadingLabel}
              onNavigatePath={setCurrentPath}
              onRefresh={() => void loadManifest()}
              onUploadFiles={handleUploadFiles}
              onCreateFolder={handleCreateFolder}
              onRenameEntry={handleRenameEntry}
              onDeleteEntry={handleDeleteEntry}
              onRestoreEntry={handleRestoreEntry}
              onDownloadEntry={(entry) => void handleDownloadEntry(entry)}
              onPreviewEntry={setPreviewEntry}
            />
          )}

          {section === 'conflicts' && (
            <ConflictsView
              entries={entries}
              localConflicts={localConflicts}
              onPreview={setPreviewEntry}
              onDownload={(entry) => void handleDownloadEntry(entry)}
              onDeleteRemoteConflict={(entry) => handleDeleteEntry(entry, false)}
              onResolveLocalConflict={async (conflictId) => {
                await desktopBridge.resolveLocalConflict(conflictId);
                await refreshDaemonStatus();
              }}
            />
          )}

          {section === 'settings' && (
            <SettingsView
              api={api}
              serverUrl={serverUrl}
              workspaces={workspaces}
              daemonStatus={daemonStatus}
              onRefreshDaemonStatus={refreshDaemonStatus}
              onCreateWorkspace={() => {
                setNewWsName('');
                setNewWsModalOpen(true);
              }}
              onDeleteWorkspace={(ws) => setWorkspaceToDelete(ws)}
            />
          )}
        </main>
      </div>

      {desktop && (
        <DesktopStatusBar
          status={daemonStatus}
          onTogglePause={async () => {
            await desktopBridge.setSyncPaused(!(daemonStatus?.paused ?? false));
            await refreshDaemonStatus();
          }}
          onSyncNow={async () => {
            await desktopBridge.triggerSyncNow();
            await refreshDaemonStatus();
          }}
        />
      )}

      <FilePreviewModal
        entry={previewEntry}
        api={api}
        onClose={() => setPreviewEntry(null)}
        onDownload={(entry) => void handleDownloadEntry(entry)}
      />

      <ModalDialog
        open={newWsModalOpen}
        title="Create Workspace"
        onClose={() => setNewWsModalOpen(false)}
      >
        <form onSubmit={handleCreateWorkspaceSubmit} className="space-y-4">
          <div>
            <label htmlFor="new-ws-name" className="mb-1.5 block text-xs font-medium text-slate-700">
              Workspace name
            </label>
            <input
              id="new-ws-name"
              name="workspace_name"
              type="text"
              value={newWsName}
              onChange={(e) => setNewWsName(e.target.value)}
              required
              autoFocus
              maxLength={128}
              placeholder="ArtCraft Projects"
              className="w-full rounded-xl border border-slate-300 px-3 py-2 text-sm outline-none focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
            />
          </div>
          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={() => setNewWsModalOpen(false)}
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

      <ModalDialog
        open={workspaceToDelete !== null}
        title="Delete Workspace"
        onClose={() => {
          if (!deletingWorkspace) {
            setWorkspaceToDelete(null);
          }
        }}
      >
        <div className="space-y-4">
          <p className="text-sm leading-relaxed text-slate-600">
            Permanently delete{' '}
            <span className="font-semibold text-slate-900">
              “{workspaceToDelete?.name ?? ''}”
            </span>{' '}
            and all cloud files inside it? This action cannot be undone.
          </p>
          {deletingWorkspaceLinkedFolders > 0 && (
            <div className="rounded-xl border border-amber-200 bg-amber-50 px-3.5 py-2.5 text-xs text-amber-800">
              {deletingWorkspaceLinkedFolders === 1
                ? '1 local synced folder linked to this workspace will be unlinked (your local files on disk will not be deleted).'
                : `${deletingWorkspaceLinkedFolders} local synced folders linked to this workspace will be unlinked (your local files on disk will not be deleted).`}
            </div>
          )}
          <div className="flex justify-end gap-2">
            <button
              type="button"
              autoFocus
              disabled={deletingWorkspace}
              onClick={() => setWorkspaceToDelete(null)}
              className="rounded-xl border border-slate-200 px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50 disabled:opacity-50"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={deletingWorkspace}
              onClick={() => void handleConfirmDeleteWorkspace()}
              className="rounded-xl bg-red-600 px-4 py-2 text-sm font-medium text-white hover:bg-red-700 disabled:opacity-60"
            >
              {deletingWorkspace ? 'Deleting...' : 'Delete Workspace'}
            </button>
          </div>
        </div>
      </ModalDialog>
    </div>
  );
}

export default App;
