CREATE TABLE IF NOT EXISTS tracked_folders (
    id TEXT PRIMARY KEY NOT NULL,
    local_path TEXT NOT NULL UNIQUE,
    workspace_id TEXT NOT NULL,
    server_url TEXT NOT NULL,
    ignore_patterns_json TEXT NOT NULL DEFAULT '[]',
    paused INTEGER NOT NULL DEFAULT 0,
    last_synced_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS synced_entries (
    folder_id TEXT NOT NULL REFERENCES tracked_folders(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('file', 'folder')),
    size_bytes INTEGER NOT NULL DEFAULT 0,
    content_hash TEXT,
    revision INTEGER NOT NULL DEFAULT 0,
    mtime_secs INTEGER NOT NULL DEFAULT 0,
    mtime_nanos INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (folder_id, path)
);

CREATE TABLE IF NOT EXISTS pending_ops (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id TEXT NOT NULL REFERENCES tracked_folders(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    op_kind TEXT NOT NULL CHECK (op_kind IN ('upload', 'delete', 'mkdir')),
    queued_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    UNIQUE(folder_id, path)
);

CREATE TABLE IF NOT EXISTS conflicts (
    id TEXT PRIMARY KEY NOT NULL,
    folder_id TEXT NOT NULL REFERENCES tracked_folders(id) ON DELETE CASCADE,
    original_path TEXT NOT NULL,
    conflict_path TEXT NOT NULL,
    remote_revision INTEGER NOT NULL,
    detected_at TEXT NOT NULL,
    resolved_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_conflicts_folder_unresolved
    ON conflicts(folder_id, resolved_at);
