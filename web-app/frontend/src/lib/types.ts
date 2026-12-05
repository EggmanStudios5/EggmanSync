export interface ApiErrorResponse {
  code: string;
  message: string;
  details?: unknown;
}

export interface SetupStatusResponse {
  needs_setup: boolean;
}

export interface UserDto {
  id: string;
  username: string;
  is_admin: boolean;
  created_at: string;
}

export interface AuthTokenResponse {
  access_token: string;
  token_type: string;
  expires_at: string;
  user: UserDto;
}

export interface DeviceTokenDto {
  id: string;
  device_name: string;
  created_at: string;
  last_used_at: string | null;
  revoked_at: string | null;
}

export interface CreateDeviceTokenResponse {
  token: string;
  device: DeviceTokenDto;
}

export interface WorkspaceDto {
  id: string;
  name: string;
  owner_id: string;
  current_revision: number;
  created_at: string;
  updated_at: string;
}

export type EntryKind = 'file' | 'folder';

export interface FileEntryDto {
  id: string;
  workspace_id: string;
  path: string;
  kind: EntryKind;
  size_bytes: number;
  content_hash: string | null;
  chunk_hashes: string[];
  revision: number;
  modified_at: string;
  deleted_at: string | null;
  modified_by_device: string | null;
}

export interface WorkspaceManifestResponse {
  workspace: WorkspaceDto;
  entries: FileEntryDto[];
}

export interface CommitFileResponse {
  entry: FileEntryDto;
  workspace_revision: number;
}

export interface ConflictDetails {
  path: string;
  expected_base_revision: number | null;
  current_entry: FileEntryDto;
}

export type SyncEvent =
  | { type: 'file_updated'; workspace_id: string; entry: FileEntryDto }
  | { type: 'folder_created'; workspace_id: string; entry: FileEntryDto }
  | { type: 'entry_moved'; workspace_id: string; from_path: string; entry: FileEntryDto }
  | { type: 'entry_deleted'; workspace_id: string; path: string; revision: number; permanent: boolean }
  | { type: 'entry_restored'; workspace_id: string; entry: FileEntryDto }
  | { type: 'workspace_updated'; workspace: WorkspaceDto }
  | { type: 'workspace_deleted'; workspace_id: string }
  | { type: 'ping'; timestamp: string };

export interface TrackedFolder {
  id: string;
  local_path: string;
  workspace_id: string;
  server_url: string;
  ignore_patterns: string[];
  paused: boolean;
  last_synced_at: string | null;
  created_at: string;
}

export type PendingOpKind = 'upload' | 'delete' | 'mkdir';

export interface PendingOp {
  id: number;
  folder_id: string;
  path: string;
  op_kind: PendingOpKind;
  queued_at: string;
  attempts: number;
  last_error: string | null;
}

export interface ConflictRecord {
  id: string;
  folder_id: string;
  original_path: string;
  conflict_path: string;
  remote_revision: number;
  detected_at: string;
  resolved_at: string | null;
}

export interface ArtCraftBridgeConfig {
  enabled: boolean;
  autosave_interval_secs: number;
  control_dir: string | null;
  cli_binaries: string[];
}

export type DaemonConnectionState = 'online' | 'syncing' | 'paused' | 'offline' | 'auth_error';

export interface DaemonStatusSnapshot {
  connection: DaemonConnectionState;
  paused: boolean;
  pending_ops: number;
  unresolved_conflicts: number;
  tracked_folders: TrackedFolder[];
  artcraft_config: ArtCraftBridgeConfig;
  last_error: string | null;
  last_sync_at: string | null;
}

export type NavSection = 'drive' | 'recent' | 'conflicts' | 'trash' | 'settings';
