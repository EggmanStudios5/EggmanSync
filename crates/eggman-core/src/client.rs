use std::time::Duration;

use eggman_common::{
    ApiErrorResponse, CheckChunksRequest, CheckChunksResponse, CommitFileRequest,
    CommitFileResponse, ConflictDetails, CreateFolderRequest, DeleteEntryRequest, FileEntryDto,
    SafeRelativePath, WorkspaceManifestResponse,
};
use reqwest::StatusCode;
use uuid::Uuid;

use crate::error::CoreError;

/// Async HTTP/WebSocket API client talking to `eggman-server`.
#[derive(Debug, Clone)]
pub struct SyncApiClient {
    http: reqwest::Client,
    base_url: String,
    token: String,
}

impl SyncApiClient {
    /// Creates a new API client targeting `base_url` with a bearer or device token.
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()?;

        let trimmed_base = base_url.into().trim().trim_end_matches('/').to_owned();
        if trimmed_base.is_empty() {
            return Err(CoreError::Internal("server_url cannot be empty".to_owned()));
        }

        Ok(Self {
            http,
            base_url: trimmed_base,
            token: token.into(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// Builds the authenticated WebSocket URL (`/api/ws`) for `workspace_id`.
    pub fn ws_url(&self, workspace_id: Option<Uuid>) -> String {
        let ws_base = if let Some(rest) = self.base_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            format!("ws://{}", self.base_url)
        };

        let mut url = format!("{ws_base}/api/ws?token={}", url_encode_component(&self.token));
        if let Some(ws_id) = workspace_id {
            url.push_str("&workspace_id=");
            url.push_str(&ws_id.to_string());
        }
        url
    }

    pub async fn health_check(&self) -> Result<(), CoreError> {
        let resp = self
            .http
            .get(format!("{}/api/health", self.base_url))
            .send()
            .await
            .map_err(map_reqwest_err)?;
        ensure_success(resp).await?;
        Ok(())
    }

    pub async fn get_manifest(&self, workspace_id: Uuid) -> Result<WorkspaceManifestResponse, CoreError> {
        let resp = self
            .http
            .get(format!(
                "{}/api/workspaces/{workspace_id}/manifest?include_deleted=true",
                self.base_url
            ))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(map_reqwest_err)?;
        let ok = ensure_success(resp).await?;
        ok.json::<WorkspaceManifestResponse>()
            .await
            .map_err(map_reqwest_err)
    }

    pub async fn check_chunks(&self, hashes: &[String]) -> Result<CheckChunksResponse, CoreError> {
        let resp = self
            .http
            .post(format!("{}/api/chunks/check", self.base_url))
            .bearer_auth(&self.token)
            .json(&CheckChunksRequest {
                hashes: hashes.to_vec(),
            })
            .send()
            .await
            .map_err(map_reqwest_err)?;
        let ok = ensure_success(resp).await?;
        ok.json::<CheckChunksResponse>()
            .await
            .map_err(map_reqwest_err)
    }

    pub async fn put_chunk(&self, hash: &str, bytes: Vec<u8>) -> Result<(), CoreError> {
        let resp = self
            .http
            .put(format!("{}/api/chunks/{hash}", self.base_url))
            .bearer_auth(&self.token)
            .body(bytes)
            .send()
            .await
            .map_err(map_reqwest_err)?;
        ensure_success(resp).await?;
        Ok(())
    }

    pub async fn get_chunk(&self, hash: &str) -> Result<Vec<u8>, CoreError> {
        let resp = self
            .http
            .get(format!("{}/api/chunks/{hash}", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(map_reqwest_err)?;
        let ok = ensure_success(resp).await?;
        let bytes = ok.bytes().await.map_err(map_reqwest_err)?;
        Ok(bytes.to_vec())
    }

    pub async fn commit_file(
        &self,
        workspace_id: Uuid,
        req: &CommitFileRequest,
    ) -> Result<CommitFileResponse, CoreError> {
        let resp = self
            .http
            .post(format!(
                "{}/api/workspaces/{workspace_id}/files/commit",
                self.base_url
            ))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await
            .map_err(map_reqwest_err)?;

        if resp.status() == StatusCode::CONFLICT {
            let api_err = resp
                .json::<ApiErrorResponse>()
                .await
                .map_err(map_reqwest_err)?;
            if let Some(details_val) = api_err.details {
                if let Ok(details) = serde_json::from_value::<ConflictDetails>(details_val) {
                    return Err(CoreError::Conflict(Box::new(details)));
                }
            }
            return Err(CoreError::Api {
                status: StatusCode::CONFLICT.as_u16(),
                code: api_err.code,
                message: api_err.message,
            });
        }

        let ok = ensure_success(resp).await?;
        ok.json::<CommitFileResponse>()
            .await
            .map_err(map_reqwest_err)
    }

    pub async fn create_folder(
        &self,
        workspace_id: Uuid,
        path: SafeRelativePath,
    ) -> Result<FileEntryDto, CoreError> {
        let resp = self
            .http
            .post(format!(
                "{}/api/workspaces/{workspace_id}/folders",
                self.base_url
            ))
            .bearer_auth(&self.token)
            .json(&CreateFolderRequest { path })
            .send()
            .await
            .map_err(map_reqwest_err)?;
        let ok = ensure_success(resp).await?;
        ok.json::<FileEntryDto>().await.map_err(map_reqwest_err)
    }

    pub async fn delete_entry(
        &self,
        workspace_id: Uuid,
        req: &DeleteEntryRequest,
    ) -> Result<(), CoreError> {
        let resp = self
            .http
            .post(format!(
                "{}/api/workspaces/{workspace_id}/entries/delete",
                self.base_url
            ))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await
            .map_err(map_reqwest_err)?;
        ensure_success(resp).await?;
        Ok(())
    }
}

fn map_reqwest_err(err: reqwest::Error) -> CoreError {
    if err.is_connect() || err.is_timeout() {
        CoreError::NetworkUnreachable(err.to_string())
    } else {
        CoreError::Http(err)
    }
}

async fn ensure_success(resp: reqwest::Response) -> Result<reqwest::Response, CoreError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }

    let status_code = status.as_u16();
    let parsed_err = resp.json::<ApiErrorResponse>().await.ok();
    if status == StatusCode::UNAUTHORIZED {
        let msg = parsed_err
            .map(|e| e.message)
            .unwrap_or_else(|| "unauthorized".to_owned());
        return Err(CoreError::AuthFailed(msg));
    }

    match parsed_err {
        Some(err) => Err(CoreError::Api {
            status: status_code,
            code: err.code,
            message: err.message,
        }),
        None => Err(CoreError::Api {
            status: status_code,
            code: "HTTP_ERROR".to_owned(),
            message: format!("HTTP {status}"),
        }),
    }
}

fn url_encode_component(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}
