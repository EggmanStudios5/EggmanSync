import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react';
import { AuthScreen } from './components/AuthScreen';
import { ConflictsView } from './components/ConflictsView';
import { DesktopStatusBar } from './components/DesktopStatusBar';
import { FileBrowser } from './components/FileBrowser';
import { FilePreviewModal } from './components/FilePreviewModal';
import { ModalDialog } from './components/ModalDialog';
import { SettingsView } from './components/SettingsView';
import { Sidebar } from './components/Sidebar';
import { ApiError, EggmanApiClient } from './lib/api';
import { isConflictPath, joinPath, splitPath } from './lib/format';
import {
  desktopBridge,
  getStoredServerUrl,
  getStoredToken,
  isDesktopRuntime,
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
  const [token, setToken] = useState<string | null>(() => getStoredToken());
  const [user, setUser] = useState<UserDto | null>(null);
  const [needsSetup, setNeedsSetup] = useState(false);
  const [bootLoading, setBootLoading] = useState(() => !(desktop && !token));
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

  const [daemonStatus, setDaemonStatus] = useState<DaemonStatusSnapshot | null>(null);
  const [localConflicts, setLocalConflicts] = useState<ConflictRecord[]>([]);

  const api = useMemo(
    () => (token ? new EggmanApiClient(serverUrl, token) : null),
    [serverUrl, token],
  );

  const checkServerStatus = useCallback(async (targetUrl: string, existingToken: string | null) => {
    setBootLoading(true);
    setAuthError(null);
    const anonClient = new EggmanApiClient(targetUrl, null);
    try {
      const status = await anonClient.setupStatus();
      setNeedsSetup(status.needs_setup);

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
      setAuthError(
        err instanceof Error
          ? `Cannot reach server: ${err.message}`
          : 'Cannot reach Eggman Sync server',
      );
    } finally {
      setBootLoading(false);
    }
  }, []);

  useEffect(() => {
    if (desktop && !token) {
      return;
    }
    void checkServerStatus(serverUrl, token);
  }, []);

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
      setBannerError(err instanceof Error ? err.message : 'Failed to load workspaces');
    }
  }, [api, user]);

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
      setBannerError(err instanceof Error ? err.message : 'Failed to load workspace files');
    } finally {
      setManifestLoading(false);
    }
  }, [api, selectedWorkspaceId]);

  useEffect(() => {
    void loadManifest();
  }, [loadManifest]);

  useEffect(() => {
    if (!api || !selectedWorkspaceId || !user) {
      return;
    }
    return api.connectWebSocket(selectedWorkspaceId, (event) => {
      if (event.type !== 'ping') {
        void loadManifest();
      }
    });
  }, [api, selectedWorkspaceId, user, loadManifest]);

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
    setStoredServerUrl(serverUrl);
    const anonClient = new EggmanApiClient(serverUrl, null);
    try {
      const res = needsSetup
        ? await anonClient.setupAdmin(username, password)
        : await anonClient.login(username, password);
      setStoredToken(res.access_token);
      setToken(res.access_token);
      setUser(res.user);
      setNeedsSetup(false);
      if (desktop) {
        void desktopBridge.setDaemonAuthToken(res.access_token).catch(() => undefined);
      }
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : 'Authentication failed');
    }
  };

  const handleTokenSubmit = async (deviceToken: string) => {
    setAuthError(null);
    const trimmed = deviceToken.trim();
    if (!trimmed) {
      setAuthError('Device token is required');
      return;
    }
    setStoredServerUrl(serverUrl);
    const tokenClient = new EggmanApiClient(serverUrl, trimmed);
    try {
      const me = await tokenClient.me();
      setStoredToken(trimmed);
      setToken(trimmed);
      setUser(me);
      setNeedsSetup(false);
      if (desktop) {
        void desktopBridge.setDaemonAuthToken(trimmed).catch(() => undefined);
      }
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : 'Invalid device token');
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
      setBannerError(err instanceof Error ? err.message : 'Failed to create workspace');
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
            `Conflict on "${relPath}": remote file changed since your view loaded. Refresh and retry.`,
          );
        } else {
          setBannerError(err instanceof Error ? err.message : `Failed to upload ${file.name}`);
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
      setBannerError(err instanceof Error ? err.message : 'Download failed');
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
      setBannerError(err instanceof Error ? err.message : 'Failed to create folder');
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
      setBannerError(err instanceof Error ? err.message : 'Failed to rename entry');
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
      setBannerError(err instanceof Error ? err.message : 'Failed to delete entry');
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
      setBannerError(err instanceof Error ? err.message : 'Failed to restore entry');
    }
  };

  const activeWorkspace = workspaces.find((w) => w.id === selectedWorkspaceId) ?? null;

  const remoteConflictCount = entries.filter(
    (e) => e.deleted_at === null && e.kind === 'file' && isConflictPath(e.path),
  ).length;
  const unresolvedLocalConflicts = localConflicts.filter((c) => c.resolved_at === null).length;
  const totalConflictBadge = remoteConflictCount + unresolvedLocalConflicts;
  const trashCount = entries.filter((e) => e.deleted_at !== null).length;

  if (bootLoading) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-slate-50 text-sm text-slate-500">
        Connecting to Eggman Sync...
      </div>
    );
  }

  if (!user || !api) {
    return (
      <AuthScreen
        needsSetup={needsSetup}
        serverUrl={serverUrl}
        loading={bootLoading}
        error={authError}
        onServerUrlChange={(next) => {
          setServerUrl(next);
          setStoredServerUrl(next);
        }}
        onRefreshStatus={(url) => void checkServerStatus(url, token)}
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
          onLogout={handleLogout}
        />

        <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {bannerError && (
            <div
              role="alert"
              className="flex items-center justify-between border-b border-red-200 bg-red-50 px-5 py-2.5 text-xs font-medium text-red-700"
            >
              <span>{bannerError}</span>
              <button
                type="button"
                onClick={() => setBannerError(null)}
                className="ml-4 underline hover:text-red-900"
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
    </div>
  );
}

export default App;
