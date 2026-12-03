use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::path::SafeRelativePath;

/// Whether first-run initial admin setup is still required.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupStatusResponse {
    pub needs_setup: bool,
}

/// Request payload for the one-time initial admin setup endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupAdminRequest {
    pub username: String,
    pub password: String,
}

/// Request payload for interactive username/password login.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// Public representation of an Eggman Sync user account.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserDto {
    pub id: Uuid,
    pub username: String,
    pub is_admin: bool,
    pub created_at: DateTime<Utc>,
}

/// Response returned on successful setup or login.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthTokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_at: DateTime<Utc>,
    pub user: UserDto,
}

/// Request to mint a revocable long-lived device token for the sync daemon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateDeviceTokenRequest {
    pub device_name: String,
}

/// Metadata for a registered device token (secret excluded).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceTokenDto {
    pub id: Uuid,
    pub device_name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

/// Response containing the newly minted plaintext device token (shown once).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateDeviceTokenResponse {
    pub token: String,
    pub device: DeviceTokenDto,
}

/// Workspace summary returned by workspace endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceDto {
    pub id: Uuid,
    pub name: String,
    pub owner_id: Uuid,
    pub current_revision: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Request to create a new workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateWorkspaceRequest {
    pub name: String,
}

/// Request to rename an existing workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenameWorkspaceRequest {
    pub name: String,
}

/// Entry kind within a workspace file tree.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Folder,
}

/// Metadata for a file or folder entry inside a workspace manifest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntryDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub path: SafeRelativePath,
    pub kind: EntryKind,
    pub size_bytes: u64,
    pub content_hash: Option<String>,
    pub chunk_hashes: Vec<String>,
    pub revision: i64,
    pub modified_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub modified_by_device: Option<String>,
}

/// Workspace manifest snapshot returned by `GET /api/workspaces/:id/manifest`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceManifestResponse {
    pub workspace: WorkspaceDto,
    pub entries: Vec<FileEntryDto>,
}

/// Request to create a folder entry inside a workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateFolderRequest {
    pub path: SafeRelativePath,
}

/// Request to move or rename a file or folder inside a workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MoveOrRenameRequest {
    pub from_path: SafeRelativePath,
    pub to_path: SafeRelativePath,
    pub base_revision: Option<i64>,
}

/// Request to soft-delete (trash) or permanently delete an entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeleteEntryRequest {
    pub path: SafeRelativePath,
    pub base_revision: Option<i64>,
    #[serde(default)]
    pub permanent: bool,
}

/// Request to restore a trashed entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestoreEntryRequest {
    pub path: SafeRelativePath,
}

/// Client check asking the server which BLAKE3 chunk hashes are not yet stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckChunksRequest {
    pub hashes: Vec<String>,
}

/// Server reply listing only the chunk hashes that must be uploaded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckChunksResponse {
    pub missing_hashes: Vec<String>,
}

/// Request to commit a file version once all chunks are present on the server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitFileRequest {
    pub path: SafeRelativePath,
    pub size_bytes: u64,
    pub content_hash: String,
    pub chunk_hashes: Vec<String>,
    pub base_revision: Option<i64>,
    pub modified_at: DateTime<Utc>,
    pub device_name: Option<String>,
}

/// Response returned after successfully committing a new file revision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitFileResponse {
    pub entry: FileEntryDto,
    pub workspace_revision: i64,
}

/// Structured conflict payload returned with HTTP `409 Conflict` when
/// `base_revision` is stale and the server's `content_hash` differs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConflictDetails {
    pub path: SafeRelativePath,
    pub expected_base_revision: Option<i64>,
    pub current_entry: FileEntryDto,
}

/// Real-time workspace change events broadcast over WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SyncEvent {
    FileUpdated {
        workspace_id: Uuid,
        entry: FileEntryDto,
    },
    FolderCreated {
        workspace_id: Uuid,
        entry: FileEntryDto,
    },
    EntryMoved {
        workspace_id: Uuid,
        from_path: SafeRelativePath,
        entry: FileEntryDto,
    },
    EntryDeleted {
        workspace_id: Uuid,
        path: SafeRelativePath,
        revision: i64,
        permanent: bool,
    },
    EntryRestored {
        workspace_id: Uuid,
        entry: FileEntryDto,
    },
    WorkspaceUpdated {
        workspace: WorkspaceDto,
    },
    WorkspaceDeleted {
        workspace_id: Uuid,
    },
    Ping {
        timestamp: DateTime<Utc>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunking::hash_bytes;
    use crate::error::ApiErrorResponse;

    #[test]
    fn sync_event_and_dtos_round_trip_json() {
        let ws_id = Uuid::new_v4();
        let now = Utc::now();
        let hash = hash_bytes(b"payload");

        let entry = FileEntryDto {
            id: Uuid::new_v4(),
            workspace_id: ws_id,
            path: SafeRelativePath::new("art/concept.ac").unwrap(),
            kind: EntryKind::File,
            size_bytes: 7,
            content_hash: Some(hash.clone()),
            chunk_hashes: vec![hash.clone()],
            revision: 3,
            modified_at: now,
            deleted_at: None,
            modified_by_device: Some("studio-pc".to_owned()),
        };

        let event = SyncEvent::FileUpdated {
            workspace_id: ws_id,
            entry: entry.clone(),
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains(r#""type":"file_updated""#));
        let decoded: SyncEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, event);

        let commit = CommitFileRequest {
            path: entry.path.clone(),
            size_bytes: 7,
            content_hash: hash.clone(),
            chunk_hashes: vec![hash],
            base_revision: Some(2),
            modified_at: now,
            device_name: Some("studio-pc".to_owned()),
        };
        let commit_json = serde_json::to_string(&commit).unwrap();
        assert_eq!(
            serde_json::from_str::<CommitFileRequest>(&commit_json).unwrap(),
            commit
        );

        let conflict = ConflictDetails {
            path: entry.path.clone(),
            expected_base_revision: Some(1),
            current_entry: entry,
        };
        let err_payload = ApiErrorResponse::with_details(
            "CONFLICT",
            "remote file has a newer revision",
            serde_json::to_value(&conflict).unwrap(),
        );
        let err_json = serde_json::to_string(&err_payload).unwrap();
        assert_eq!(
            serde_json::from_str::<ApiErrorResponse>(&err_json).unwrap(),
            err_payload
        );

        let manifest = WorkspaceManifestResponse {
            workspace: WorkspaceDto {
                id: ws_id,
                name: "Studio".to_owned(),
                owner_id: Uuid::new_v4(),
                current_revision: 3,
                created_at: now,
                updated_at: now,
            },
            entries: vec![],
        };
        let manifest_json = serde_json::to_string(&manifest).unwrap();
        assert_eq!(
            serde_json::from_str::<WorkspaceManifestResponse>(&manifest_json).unwrap(),
            manifest
        );
    }
}
