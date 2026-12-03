import type {
  ApiErrorResponse,
  AuthTokenResponse,
  CommitFileResponse,
  CreateDeviceTokenResponse,
  DeviceTokenDto,
  FileEntryDto,
  SetupStatusResponse,
  SyncEvent,
  UserDto,
  WorkspaceDto,
  WorkspaceManifestResponse,
} from './types';

export class ApiError extends Error {
  public readonly status: number;
  public readonly code: string;
  public readonly details?: unknown;

  constructor(status: number, code: string, message: string, details?: unknown) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.details = details;
  }
}

export class EggmanApiClient {
  private readonly baseUrl: string;
  private readonly token: string | null;

  constructor(baseUrl: string, token: string | null) {
    this.baseUrl = baseUrl.trim().replace(/\/+$/, '');
    this.token = token;
  }

  private url(path: string): string {
    return `${this.baseUrl}${path}`;
  }

  private headers(extra?: Record<string, string>): HeadersInit {
    const out: Record<string, string> = { ...(extra ?? {}) };
    if (this.token) {
      out.Authorization = `Bearer ${this.token}`;
    }
    return out;
  }

  private async requestJson<T>(path: string, init?: RequestInit): Promise<T> {
    const resp = await fetch(this.url(path), {
      ...init,
      headers: this.headers(
        init?.body && typeof init.body === 'string'
          ? { 'Content-Type': 'application/json' }
          : undefined,
      ),
    });

    if (!resp.ok) {
      let parsed: ApiErrorResponse | null = null;
      try {
        parsed = (await resp.json()) as ApiErrorResponse;
      } catch {
        // Fallback when response is not JSON.
      }
      throw new ApiError(
        resp.status,
        parsed?.code ?? 'HTTP_ERROR',
        parsed?.message ?? `Request failed (${resp.status})`,
        parsed?.details,
      );
    }

    if (resp.status === 204) {
      return undefined as T;
    }
    return (await resp.json()) as T;
  }

  public setupStatus(): Promise<SetupStatusResponse> {
    return this.requestJson<SetupStatusResponse>('/api/auth/setup-status');
  }

  public setupAdmin(username: string, password: string): Promise<AuthTokenResponse> {
    return this.requestJson<AuthTokenResponse>('/api/auth/setup', {
      method: 'POST',
      body: JSON.stringify({ username, password }),
    });
  }

  public login(username: string, password: string): Promise<AuthTokenResponse> {
    return this.requestJson<AuthTokenResponse>('/api/auth/login', {
      method: 'POST',
      body: JSON.stringify({ username, password }),
    });
  }

  public me(): Promise<UserDto> {
    return this.requestJson<UserDto>('/api/auth/me');
  }

  public listDeviceTokens(): Promise<DeviceTokenDto[]> {
    return this.requestJson<DeviceTokenDto[]>('/api/auth/devices');
  }

  public createDeviceToken(deviceName: string): Promise<CreateDeviceTokenResponse> {
    return this.requestJson<CreateDeviceTokenResponse>('/api/auth/devices', {
      method: 'POST',
      body: JSON.stringify({ device_name: deviceName }),
    });
  }

  public revokeDeviceToken(id: string): Promise<void> {
    return this.requestJson<void>(`/api/auth/devices/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  }

  public listWorkspaces(): Promise<WorkspaceDto[]> {
    return this.requestJson<WorkspaceDto[]>('/api/workspaces');
  }

  public createWorkspace(name: string): Promise<WorkspaceDto> {
    return this.requestJson<WorkspaceDto>('/api/workspaces', {
      method: 'POST',
      body: JSON.stringify({ name }),
    });
  }

  public renameWorkspace(id: string, name: string): Promise<WorkspaceDto> {
    return this.requestJson<WorkspaceDto>(`/api/workspaces/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify({ name }),
    });
  }

  public deleteWorkspace(id: string): Promise<void> {
    return this.requestJson<void>(`/api/workspaces/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  }

  public getManifest(workspaceId: string, includeDeleted = true): Promise<WorkspaceManifestResponse> {
    const qs = new URLSearchParams({ include_deleted: String(includeDeleted) });
    return this.requestJson<WorkspaceManifestResponse>(
      `/api/workspaces/${encodeURIComponent(workspaceId)}/manifest?${qs.toString()}`,
    );
  }

  public async uploadFile(
    workspaceId: string,
    relPath: string,
    file: File | Blob,
    baseRevision?: number,
  ): Promise<CommitFileResponse> {
    const params = new URLSearchParams({
      path: relPath,
      device_name: 'web-browser',
    });
    if (baseRevision !== undefined) {
      params.set('base_revision', String(baseRevision));
    }

    const resp = await fetch(
      this.url(`/api/workspaces/${encodeURIComponent(workspaceId)}/files/upload?${params.toString()}`),
      {
        method: 'POST',
        headers: this.headers({ 'Content-Type': 'application/octet-stream' }),
        body: file,
      },
    );

    if (!resp.ok) {
      let parsed: ApiErrorResponse | null = null;
      try {
        parsed = (await resp.json()) as ApiErrorResponse;
      } catch {
        // Non-JSON error body.
      }
      throw new ApiError(
        resp.status,
        parsed?.code ?? 'UPLOAD_FAILED',
        parsed?.message ?? `Upload failed (${resp.status})`,
        parsed?.details,
      );
    }

    return (await resp.json()) as CommitFileResponse;
  }

  public async downloadFileBlob(
    workspaceId: string,
    relPath: string,
    inline = false,
  ): Promise<Blob> {
    const params = new URLSearchParams({
      path: relPath,
      inline: String(inline),
    });
    const resp = await fetch(
      this.url(
        `/api/workspaces/${encodeURIComponent(workspaceId)}/files/download?${params.toString()}`,
      ),
      {
        headers: this.headers(),
      },
    );
    if (!resp.ok) {
      throw new ApiError(resp.status, 'DOWNLOAD_FAILED', `Download failed (${resp.status})`);
    }
    return resp.blob();
  }

  public createFolder(workspaceId: string, path: string): Promise<FileEntryDto> {
    return this.requestJson<FileEntryDto>(
      `/api/workspaces/${encodeURIComponent(workspaceId)}/folders`,
      {
        method: 'POST',
        body: JSON.stringify({ path }),
      },
    );
  }

  public moveOrRename(
    workspaceId: string,
    fromPath: string,
    toPath: string,
    baseRevision?: number,
  ): Promise<FileEntryDto> {
    return this.requestJson<FileEntryDto>(
      `/api/workspaces/${encodeURIComponent(workspaceId)}/entries/move`,
      {
        method: 'POST',
        body: JSON.stringify({
          from_path: fromPath,
          to_path: toPath,
          base_revision: baseRevision ?? null,
        }),
      },
    );
  }

  public deleteEntry(
    workspaceId: string,
    path: string,
    permanent = false,
    baseRevision?: number,
  ): Promise<{ deleted: boolean; workspace_revision: number }> {
    return this.requestJson<{ deleted: boolean; workspace_revision: number }>(
      `/api/workspaces/${encodeURIComponent(workspaceId)}/entries/delete`,
      {
        method: 'POST',
        body: JSON.stringify({
          path,
          permanent,
          base_revision: baseRevision ?? null,
        }),
      },
    );
  }

  public restoreEntry(workspaceId: string, path: string): Promise<FileEntryDto> {
    return this.requestJson<FileEntryDto>(
      `/api/workspaces/${encodeURIComponent(workspaceId)}/entries/restore`,
      {
        method: 'POST',
        body: JSON.stringify({ path }),
      },
    );
  }

  public connectWebSocket(
    workspaceId: string,
    onEvent: (event: SyncEvent) => void,
    onConnectedChange?: (connected: boolean) => void,
  ): () => void {
    if (!this.token) {
      return () => undefined;
    }

    let closed = false;
    let socket: WebSocket | null = null;
    let retryTimer: number | null = null;
    let backoffMs = 1000;

    const buildWsUrl = (): string => {
      const origin =
        this.baseUrl !== ''
          ? this.baseUrl
          : typeof window !== 'undefined'
            ? window.location.origin
            : 'http://127.0.0.1:8080';
      const wsOrigin = origin.replace(/^http:/i, 'ws:').replace(/^https:/i, 'wss:');
      const qs = new URLSearchParams({
        token: this.token ?? '',
        workspace_id: workspaceId,
      });
      return `${wsOrigin}/api/ws?${qs.toString()}`;
    };

    const connect = () => {
      if (closed) {
        return;
      }
      try {
        socket = new WebSocket(buildWsUrl());
      } catch {
        scheduleReconnect();
        return;
      }

      socket.onopen = () => {
        backoffMs = 1000;
        onConnectedChange?.(true);
      };

      socket.onmessage = (msg) => {
        if (typeof msg.data !== 'string') {
          return;
        }
        try {
          const parsed = JSON.parse(msg.data) as SyncEvent;
          onEvent(parsed);
        } catch {
          // Ignore malformed frame.
        }
      };

      socket.onclose = () => {
        onConnectedChange?.(false);
        if (!closed) {
          scheduleReconnect();
        }
      };

      socket.onerror = () => {
        socket?.close();
      };
    };

    const scheduleReconnect = () => {
      if (closed) {
        return;
      }
      retryTimer = window.setTimeout(() => {
        backoffMs = Math.min(backoffMs * 2, 30_000);
        connect();
      }, backoffMs);
    };

    connect();

    return () => {
      closed = true;
      if (retryTimer !== null) {
        window.clearTimeout(retryTimer);
      }
      socket?.close();
    };
  }
}
