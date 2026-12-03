import {
  AlertIcon,
  ClockIcon,
  FolderIcon,
  HardDriveIcon,
  LogoutIcon,
  PlusIcon,
  SettingsIcon,
  TrashIcon,
} from './Icons';
import type { NavSection, TrackedFolder, UserDto, WorkspaceDto } from '../lib/types';

interface SidebarProps {
  user: UserDto;
  workspaces: WorkspaceDto[];
  selectedWorkspaceId: string | null;
  section: NavSection;
  conflictCount: number;
  trashCount: number;
  trackedFolders: TrackedFolder[];
  onSelectWorkspace: (workspaceId: string) => void;
  onSelectSection: (section: NavSection) => void;
  onCreateWorkspace: () => void;
  onDeleteWorkspace: (workspace: WorkspaceDto) => void;
  onLogout: () => void;
}

export function Sidebar({
  user,
  workspaces,
  selectedWorkspaceId,
  section,
  conflictCount,
  trashCount,
  trackedFolders,
  onSelectWorkspace,
  onSelectSection,
  onCreateWorkspace,
  onDeleteWorkspace,
  onLogout,
}: SidebarProps) {
  const syncedWorkspaceIds = new Set(trackedFolders.map((f) => f.workspace_id));

  const navItemClass = (active: boolean) =>
    `flex w-full items-center justify-between rounded-xl px-3 py-2 text-sm font-medium transition ${
      active
        ? 'bg-blue-50 text-blue-700'
        : 'text-slate-600 hover:bg-slate-100 hover:text-slate-900'
    }`;

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="flex items-center gap-2.5 border-b border-slate-100 px-4 py-4">
        <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-blue-600 text-white shadow-sm">
          <HardDriveIcon className="h-5 w-5" />
        </div>
        <div className="min-w-0">
          <div className="truncate text-sm font-semibold text-slate-900">Eggman Sync</div>
          <div className="truncate text-xs text-slate-500">@{user.username}</div>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto px-3 py-4">
        <div className="mb-2 flex items-center justify-between px-2">
          <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
            Workspaces
          </span>
          <button
            type="button"
            onClick={onCreateWorkspace}
            title="New workspace"
            aria-label="New workspace"
            className="rounded-lg p-1 text-slate-500 transition hover:bg-slate-100 hover:text-slate-800"
          >
            <PlusIcon className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="mb-5 space-y-1">
          {workspaces.map((ws) => {
            const active = section === 'drive' && selectedWorkspaceId === ws.id;
            const isLocallySynced = syncedWorkspaceIds.has(ws.id);
            return (
              <div
                key={ws.id}
                className={`group flex items-center gap-1 rounded-xl pr-1 transition ${
                  active
                    ? 'bg-blue-50 text-blue-700'
                    : 'text-slate-600 hover:bg-slate-100 hover:text-slate-900'
                }`}
              >
                <button
                  type="button"
                  onClick={() => onSelectWorkspace(ws.id)}
                  className="flex min-w-0 flex-1 items-center justify-between rounded-xl py-2 pl-3 pr-1.5 text-left text-sm font-medium"
                >
                  <span className="flex min-w-0 items-center gap-2.5">
                    <FolderIcon className="h-4 w-4 shrink-0" />
                    <span className="truncate">{ws.name}</span>
                  </span>
                  {isLocallySynced && (
                    <span
                      title="Synced to local folder"
                      className="ml-2 h-2 w-2 shrink-0 rounded-full bg-emerald-500"
                    />
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => onDeleteWorkspace(ws)}
                  title={`Delete workspace "${ws.name}"`}
                  aria-label={`Delete workspace ${ws.name}`}
                  className="shrink-0 rounded-lg p-1.5 text-slate-400 opacity-70 transition hover:bg-red-50 hover:text-red-600 focus-visible:opacity-100 sm:opacity-0 sm:group-hover:opacity-100 sm:group-focus-within:opacity-100"
                >
                  <TrashIcon className="h-3.5 w-3.5" />
                </button>
              </div>
            );
          })}
          {workspaces.length === 0 && (
            <button
              type="button"
              onClick={onCreateWorkspace}
              className="flex w-full items-center gap-2 rounded-xl border border-dashed border-slate-300 px-3 py-2 text-xs font-medium text-slate-600 transition hover:border-blue-400 hover:text-blue-600"
            >
              <PlusIcon className="h-3.5 w-3.5" />
              Create first workspace
            </button>
          )}
        </div>

        <div className="mb-2 px-2">
          <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
            Views
          </span>
        </div>

        <nav aria-label="Primary navigation" className="space-y-1">
          <button
            type="button"
            onClick={() => onSelectSection('recent')}
            className={navItemClass(section === 'recent')}
          >
            <span className="flex items-center gap-2.5">
              <ClockIcon className="h-4 w-4 shrink-0" />
              Recent Files
            </span>
          </button>

          <button
            type="button"
            onClick={() => onSelectSection('conflicts')}
            className={navItemClass(section === 'conflicts')}
          >
            <span className="flex items-center gap-2.5">
              <AlertIcon className="h-4 w-4 shrink-0" />
              Conflicts
            </span>
            {conflictCount > 0 && (
              <span className="rounded-full bg-amber-100 px-2 py-0.5 text-xs font-semibold text-amber-800">
                {conflictCount}
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={() => onSelectSection('trash')}
            className={navItemClass(section === 'trash')}
          >
            <span className="flex items-center gap-2.5">
              <TrashIcon className="h-4 w-4 shrink-0" />
              Trash
            </span>
            {trashCount > 0 && (
              <span className="rounded-full bg-slate-100 px-2 py-0.5 text-xs font-medium text-slate-600">
                {trashCount}
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={() => onSelectSection('settings')}
            className={navItemClass(section === 'settings')}
          >
            <span className="flex items-center gap-2.5">
              <SettingsIcon className="h-4 w-4 shrink-0" />
              Settings
            </span>
          </button>
        </nav>
      </div>

      <div className="border-t border-slate-100 p-3">
        <button
          type="button"
          onClick={onLogout}
          className="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-sm font-medium text-slate-600 transition hover:bg-slate-100 hover:text-slate-900"
        >
          <LogoutIcon className="h-4 w-4" />
          Sign Out
        </button>
      </div>
    </aside>
  );
}
