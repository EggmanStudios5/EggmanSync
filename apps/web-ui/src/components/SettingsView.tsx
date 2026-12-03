import { useEffect, useState, type FormEvent } from 'react';
import { FolderIcon, PauseIcon, PlayIcon, PlusIcon, SyncIcon, TrashIcon } from './Icons';
import type { EggmanApiClient } from '../lib/api';
import { formatRelativeTime, formatUserError } from '../lib/format';
import { desktopBridge, isDesktopRuntime } from '../lib/platform';
import type {
  DaemonStatusSnapshot,
  DeviceTokenDto,
  PendingOp,
  WorkspaceDto,
} from '../lib/types';

interface SettingsViewProps {
  api: EggmanApiClient;
  serverUrl: string;
  workspaces: WorkspaceDto[];
  daemonStatus: DaemonStatusSnapshot | null;
  onRefreshDaemonStatus: () => Promise<void>;
  onCreateWorkspace: () => void;
  onDeleteWorkspace: (workspace: WorkspaceDto) => void;
}

export function SettingsView({
  api,
  serverUrl,
  workspaces,
  daemonStatus,
  onRefreshDaemonStatus,
  onCreateWorkspace,
  onDeleteWorkspace,
}: SettingsViewProps) {
  const desktop = isDesktopRuntime();

  const [devices, setDevices] = useState<DeviceTokenDto[]>([]);
  const [newDeviceName, setNewDeviceName] = useState('');
  const [mintedToken, setMintedToken] = useState<string | null>(null);
  const [copiedToken, setCopiedToken] = useState(false);

  const [selectedWsForSync, setSelectedWsForSync] = useState<string>(workspaces[0]?.id ?? '');
  const [syncQueue, setSyncQueue] = useState<PendingOp[]>([]);
  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [artcraftEnabled, setArtcraftEnabled] = useState(
    daemonStatus?.artcraft_config.enabled ?? false,
  );
  const [artcraftInterval, setArtcraftInterval] = useState(
    String(daemonStatus?.artcraft_config.autosave_interval_secs ?? 300),
  );
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!selectedWsForSync && workspaces.length > 0) {
      setSelectedWsForSync(workspaces[0].id);
    }
  }, [workspaces, selectedWsForSync]);

  useEffect(() => {
    if (daemonStatus) {
      setArtcraftEnabled(daemonStatus.artcraft_config.enabled);
      setArtcraftInterval(String(daemonStatus.artcraft_config.autosave_interval_secs));
    }
  }, [daemonStatus]);

  const loadDevices = async () => {
    try {
      const list = await api.listDeviceTokens();
      setDevices(list);
    } catch (err) {
      setError(formatUserError(err, { fallback: 'Unable to load device tokens.', serverUrl }));
    }
  };

  const loadDesktopExtras = async () => {
    if (!desktop) {
      return;
    }
    try {
      const [queue, autostart] = await Promise.all([
        desktopBridge.getSyncQueue(),
        desktopBridge.getAutostartEnabled(),
      ]);
      setSyncQueue(queue);
      setAutostartEnabled(autostart);
    } catch (err) {
      setError(formatUserError(err, { fallback: 'Unable to read desktop settings.' }));
    }
  };

  useEffect(() => {
    void loadDevices();
    void loadDesktopExtras();
  }, [desktop]);

  const handleMintDeviceToken = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    setError(null);
    const name = newDeviceName.trim();
    if (!name) {
      return;
    }
    try {
      const created = await api.createDeviceToken(name);
      setMintedToken(created.token);
      setCopiedToken(false);
      setNewDeviceName('');
      await loadDevices();
    } catch (err) {
      setError(formatUserError(err, { fallback: 'Unable to create device token.', serverUrl }));
    }
  };

  const handleRevokeDevice = async (id: string) => {
    setError(null);
    try {
      await api.revokeDeviceToken(id);
      await loadDevices();
    } catch (err) {
      setError(formatUserError(err, { fallback: 'Unable to revoke device token.', serverUrl }));
    }
  };

  const handlePickAndAddFolder = async () => {
    setError(null);
    setFeedback(null);
    if (!selectedWsForSync) {
      setError('Select or create a workspace first.');
      return;
    }
    try {
      const picked = await desktopBridge.pickLocalFolder();
      if (!picked) {
        return;
      }
      await desktopBridge.addSyncFolder({
        localPath: picked,
        workspaceId: selectedWsForSync,
        serverUrl: serverUrl || 'http://127.0.0.1:8080',
      });
      setFeedback(`Linked "${picked}" for real-time sync.`);
      await onRefreshDaemonStatus();
      await loadDesktopExtras();
    } catch (err) {
      setError(formatUserError(err, { fallback: 'Unable to link local folder for sync.', serverUrl }));
    }
  };

  const handleRemoveSyncFolder = async (folderId: string) => {
    setError(null);
    try {
      await desktopBridge.removeSyncFolder(folderId);
      await onRefreshDaemonStatus();
      await loadDesktopExtras();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to remove folder');
    }
  };

  const handleToggleAutostart = async () => {
    setError(null);
    try {
      const next = await desktopBridge.setAutostartEnabled(!autostartEnabled);
      setAutostartEnabled(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to update launch-at-login');
    }
  };

  const handleSaveArtcraft = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    setError(null);
    setFeedback(null);
    const parsedSecs = Number.parseInt(artcraftInterval, 10);
    if (!Number.isFinite(parsedSecs) || parsedSecs < 5) {
      setError('Autosave interval must be at least 5 seconds.');
      return;
    }
    try {
      const currentCfg = daemonStatus?.artcraft_config;
      await desktopBridge.setArtcraftConfig({
        enabled: artcraftEnabled,
        autosave_interval_secs: parsedSecs,
        control_dir: currentCfg?.control_dir ?? null,
        cli_binaries: currentCfg?.cli_binaries ?? [
          'artcraft-cli',
          'photocraft',
          'cadcraft',
          'filmcraft',
          'lightcraft',
        ],
      });
      setFeedback('ArtCraft autosave bridge settings saved.');
      await onRefreshDaemonStatus();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save ArtCraft settings');
    }
  };

  return (
    <div className="flex-1 overflow-y-auto p-6">
      <div className="mx-auto max-w-4xl space-y-6">
        <div>
          <h2 className="text-lg font-semibold text-slate-900">Settings</h2>
          <p className="mt-1 text-sm text-slate-500">
            Manage device sync credentials{desktop ? ' and desktop folder synchronization' : ''}.
          </p>
        </div>

        {error && (
          <div role="alert" className="rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
            {error}
          </div>
        )}

        {feedback && (
          <div className="rounded-xl border border-emerald-200 bg-emerald-50 px-4 py-3 text-sm text-emerald-700">
            {feedback}
          </div>
        )}

        {/* Desktop-only Daemon & Native Controls */}
        {desktop && (
          <>
            <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs">
              <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
                <div>
                  <h3 className="text-sm font-semibold text-slate-900">Synced Local Folders</h3>
                  <p className="text-xs text-slate-500">
                    Writes a <code className="rounded bg-slate-100 px-1">.eggmansync</code> config and watches with a 2-second debounce.
                  </p>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={async () => {
                      await desktopBridge.triggerSyncNow();
                      await onRefreshDaemonStatus();
                      await loadDesktopExtras();
                    }}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
                  >
                    <SyncIcon className="h-3.5 w-3.5" />
                    Sync Now
                  </button>
                  <button
                    type="button"
                    onClick={async () => {
                      await desktopBridge.setSyncPaused(!(daemonStatus?.paused ?? false));
                      await onRefreshDaemonStatus();
                    }}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
                  >
                    {daemonStatus?.paused ? (
                      <>
                        <PlayIcon className="h-3.5 w-3.5" />
                        Resume Sync
                      </>
                    ) : (
                      <>
                        <PauseIcon className="h-3.5 w-3.5" />
                        Pause Sync
                      </>
                    )}
                  </button>
                </div>
              </div>

              <div className="mb-4 flex flex-wrap items-center gap-2 rounded-xl bg-slate-50 p-3">
                <label htmlFor="sync-workspace-select" className="text-xs font-medium text-slate-700">
                  Target Workspace:
                </label>
                <select
                  id="sync-workspace-select"
                  value={selectedWsForSync}
                  onChange={(e) => setSelectedWsForSync(e.target.value)}
                  className="rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs text-slate-900"
                >
                  {workspaces.map((ws) => (
                    <option key={ws.id} value={ws.id}>
                      {ws.name}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() => void handlePickAndAddFolder()}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
                >
                  <PlusIcon className="h-3.5 w-3.5" />
                  Pick Local Folder to Sync
                </button>
              </div>

              <div className="space-y-2">
                {(daemonStatus?.tracked_folders ?? []).map((folder) => {
                  const wsName =
                    workspaces.find((w) => w.id === folder.workspace_id)?.name ??
                    folder.workspace_id;
                  return (
                    <div
                      key={folder.id}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 px-3.5 py-2.5 text-xs"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <FolderIcon className="h-4 w-4 shrink-0 text-blue-600" />
                        <div className="min-w-0">
                          <div className="truncate font-mono font-medium text-slate-900">
                            {folder.local_path}
                          </div>
                          <div className="text-slate-500">
                            Workspace: {wsName} •{' '}
                            {folder.last_synced_at
                              ? `Synced ${formatRelativeTime(folder.last_synced_at)}`
                              : 'Pending initial sync'}
                          </div>
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={() => void handleRemoveSyncFolder(folder.id)}
                        className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-red-600 hover:bg-red-50"
                      >
                        <TrashIcon className="h-3.5 w-3.5" />
                        Unlink
                      </button>
                    </div>
                  );
                })}
                {(daemonStatus?.tracked_folders ?? []).length === 0 && (
                  <p className="text-xs text-slate-500">No local folders linked yet.</p>
                )}
              </div>
            </section>

            {/* Live Sync Queue */}
            <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs">
              <div className="mb-3 flex items-center justify-between">
                <h3 className="text-sm font-semibold text-slate-900">
                  Live Sync Queue ({syncQueue.length})
                </h3>
                <button
                  type="button"
                  onClick={() => void loadDesktopExtras()}
                  className="text-xs font-medium text-blue-600 hover:underline"
                >
                  Refresh Queue
                </button>
              </div>
              {syncQueue.length === 0 ? (
                <p className="text-xs text-slate-500">Queue is empty — all changes are reconciled.</p>
              ) : (
                <div className="space-y-1.5">
                  {syncQueue.map((op) => (
                    <div
                      key={op.id}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-slate-50 px-3 py-2 text-xs"
                    >
                      <span className="font-mono text-slate-800">{op.path}</span>
                      <span className="text-slate-500">
                        {op.op_kind.toUpperCase()} • {op.attempts} attempts
                        {op.last_error ? ` (${op.last_error})` : ''}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </section>

            {/* Launch at Login & ArtCraft Autosave Bridge */}
            <section className="grid gap-6 md:grid-cols-2">
              <div className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs">
                <h3 className="text-sm font-semibold text-slate-900">Desktop Startup</h3>
                <p className="mt-1 text-xs text-slate-500">
                  Keep Eggman Sync running quietly in your system tray at login.
                </p>
                <label className="mt-4 flex cursor-pointer items-center justify-between rounded-xl border border-slate-200 px-3.5 py-2.5 text-sm">
                  <span className="font-medium text-slate-800">Launch at login</span>
                  <input
                    type="checkbox"
                    checked={autostartEnabled}
                    onChange={() => void handleToggleAutostart()}
                    className="h-4 w-4 accent-blue-600"
                  />
                </label>
              </div>

              <form
                onSubmit={handleSaveArtcraft}
                className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs"
              >
                <h3 className="text-sm font-semibold text-slate-900">ArtCraft Autosave Bridge</h3>
                <p className="mt-1 text-xs text-slate-500">
                  Optionally ask running ArtCraft apps to save dirty projects inside synced folders.
                </p>
                <label className="mt-3 flex cursor-pointer items-center justify-between text-sm">
                  <span className="font-medium text-slate-800">Enable bridge</span>
                  <input
                    type="checkbox"
                    checked={artcraftEnabled}
                    onChange={(e) => setArtcraftEnabled(e.target.checked)}
                    className="h-4 w-4 accent-blue-600"
                  />
                </label>
                <div className="mt-3 flex items-center gap-2">
                  <label htmlFor="artcraft-interval" className="text-xs text-slate-600">
                    Interval (sec):
                  </label>
                  <input
                    id="artcraft-interval"
                    type="number"
                    min={5}
                    max={86400}
                    value={artcraftInterval}
                    onChange={(e) => setArtcraftInterval(e.target.value)}
                    className="w-24 rounded-lg border border-slate-300 px-2.5 py-1 text-sm"
                  />
                  <button
                    type="submit"
                    className="ml-auto rounded-xl bg-slate-900 px-3 py-1.5 text-xs font-medium text-white hover:bg-slate-800"
                  >
                    Save
                  </button>
                </div>
              </form>
            </section>
          </>
        )}

        {/* Workspaces Management (Web & Desktop) */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-semibold text-slate-900">Workspaces</h3>
              <p className="mt-0.5 text-xs text-slate-500">
                Create or permanently delete cloud workspaces on this server.
              </p>
            </div>
            <button
              type="button"
              onClick={onCreateWorkspace}
              className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
            >
              <PlusIcon className="h-3.5 w-3.5" />
              New Workspace
            </button>
          </div>

          <div className="divide-y divide-slate-100">
            {workspaces.map((ws) => (
              <div
                key={ws.id}
                className="flex flex-wrap items-center justify-between gap-3 py-2.5 text-sm"
              >
                <div className="flex min-w-0 items-center gap-2.5">
                  <FolderIcon className="h-4 w-4 shrink-0 text-blue-600" />
                  <div className="min-w-0">
                    <div className="truncate font-medium text-slate-900">{ws.name}</div>
                    <div className="text-xs text-slate-500">
                      Revision {ws.current_revision} • Created {formatRelativeTime(ws.created_at)}
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => onDeleteWorkspace(ws)}
                  className="inline-flex items-center gap-1 rounded-lg border border-red-200 px-2.5 py-1 text-xs font-medium text-red-600 hover:bg-red-50"
                >
                  <TrashIcon className="h-3.5 w-3.5" />
                  Delete
                </button>
              </div>
            ))}
            {workspaces.length === 0 && (
              <p className="pt-2 text-xs text-slate-500">No workspaces created yet.</p>
            )}
          </div>
        </section>

        {/* Revocable Device Tokens (Web & Desktop) */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs">
          <h3 className="text-sm font-semibold text-slate-900">Device Sync Tokens</h3>
          <p className="mt-1 text-xs text-slate-500">
            Create revocable long-lived tokens for headless daemons or desktop devices.
          </p>

          <form onSubmit={handleMintDeviceToken} className="mt-4 flex flex-wrap gap-2">
            <input
              type="text"
              value={newDeviceName}
              onChange={(e) => setNewDeviceName(e.target.value)}
              placeholder="e.g. studio-workstation"
              maxLength={64}
              required
              aria-label="Device name"
              className="min-w-56 flex-1 rounded-xl border border-slate-300 px-3 py-2 text-sm outline-none focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
            />
            <button
              type="submit"
              className="rounded-xl bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700"
            >
              Generate Token
            </button>
          </form>

          {mintedToken && (
            <div className="mt-3 rounded-xl border border-amber-200 bg-amber-50 p-3 text-xs">
              <div className="font-semibold text-amber-900">
                Copy this device token now — it will not be shown again:
              </div>
              <div className="mt-1.5 flex items-center gap-2">
                <code className="flex-1 overflow-x-auto rounded bg-white px-2.5 py-1.5 font-mono text-slate-900">
                  {mintedToken}
                </code>
                <button
                  type="button"
                  onClick={() => {
                    void navigator.clipboard.writeText(mintedToken);
                    setCopiedToken(true);
                  }}
                  className="rounded-lg bg-amber-700 px-2.5 py-1.5 font-medium text-white hover:bg-amber-800"
                >
                  {copiedToken ? 'Copied' : 'Copy'}
                </button>
              </div>
            </div>
          )}

          <div className="mt-4 divide-y divide-slate-100">
            {devices.map((dev) => (
              <div
                key={dev.id}
                className="flex flex-wrap items-center justify-between gap-3 py-2.5 text-sm"
              >
                <div>
                  <div className="font-medium text-slate-900">{dev.device_name}</div>
                  <div className="text-xs text-slate-500">
                    Created {formatRelativeTime(dev.created_at)}
                    {dev.last_used_at ? ` • Last used ${formatRelativeTime(dev.last_used_at)}` : ''}
                    {dev.revoked_at ? ' • Revoked' : ''}
                  </div>
                </div>
                {dev.revoked_at ? (
                  <span className="rounded-md bg-slate-100 px-2 py-1 text-xs text-slate-500">
                    Revoked
                  </span>
                ) : (
                  <button
                    type="button"
                    onClick={() => void handleRevokeDevice(dev.id)}
                    className="rounded-lg border border-red-200 px-2.5 py-1 text-xs font-medium text-red-600 hover:bg-red-50"
                  >
                    Revoke
                  </button>
                )}
              </div>
            ))}
            {devices.length === 0 && (
              <p className="pt-2 text-xs text-slate-500">No device tokens issued yet.</p>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
