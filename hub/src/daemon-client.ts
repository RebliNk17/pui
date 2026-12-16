import type { SandboxEndpoint } from './drivers/types.ts';

export interface DaemonToolRecord {
  id: string;
  name: string;
  args: string;
  output: string;
  failed: boolean;
  finished: boolean;
  path?: string;
  command?: string;
}

export interface DaemonMessageRecord {
  role: string;
  text: string;
  thinking: string;
  provider: string;
  model: string;
  tools: DaemonToolRecord[];
  timestamp: number;
  cost: number;
  error?: string;
  revision: number;
}

export interface DaemonSessionDetail {
  path: string;
  title: string;
  cwd: string;
  project: string;
  status: string;
  busy: boolean;
  ready: boolean;
  model: string;
  model_name: string;
  provider: string;
  permission_mode: string;
  cost: number;
  error: string | null;
  notice: string | null;
  messages: DaemonMessageRecord[];
  dialogs: Record<string, unknown>[];
  revision: number;
}

export interface DaemonSessionSummary {
  path: string;
  title: string;
  project: string;
  project_name: string;
  cwd: string;
  branch?: string | null;
  status: string;
  busy: boolean;
  has_pending_dialog: boolean;
  model: string;
  modified_ms: number;
}

export interface DaemonRepoItem {
  full_name: string;
  name: string;
  git_remote: string;
  private: boolean;
  cloned: boolean;
  path: string | null;
}

export interface DaemonAdminStatus {
  has_pi_auth?: boolean;
  pi_auth_providers?: string[];
  has_git_ssh_key?: boolean;
  git_key_mode?: string | null;
  github_ssh_ok?: boolean | null;
  git_user_name?: string | null;
  git_user_email?: string | null;
  skills?: string[];
  mcp_servers?: string[];
  service_creds?: string[];
  [key: string]: unknown;
}

export interface DaemonNotificationEvent {
  id: string;
  kind: 'finished' | 'approval' | 'question';
  path: string;
  title: string;
  body: string;
  timestamp: number;
  dialog_id?: string;
  dialog_method?: string;
}

export class DaemonClient {
  private readonly endpoint: SandboxEndpoint;

  constructor(endpoint: SandboxEndpoint) {
    this.endpoint = endpoint;
  }

  private async requestJson<T>(
    method: string,
    apiPath: string,
    body?: Record<string, unknown>,
  ): Promise<T> {
    const res = await fetch(`${this.endpoint.baseUrl}${apiPath}`, {
      method,
      headers: {
        Authorization: `Bearer ${this.endpoint.internalToken}`,
        ...(body ? { 'Content-Type': 'application/json' } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
      signal: AbortSignal.timeout(30_000),
    });
    const text = await res.text();
    let parsed: unknown = null;
    try {
      parsed = text ? JSON.parse(text) : null;
    } catch {
      parsed = null;
    }
    if (!res.ok) {
      const errMsg =
        (parsed && typeof parsed === 'object' && 'error' in parsed && typeof (parsed as { error?: unknown }).error === 'string'
          ? (parsed as { error: string }).error
          : text) || `HTTP ${res.status}`;
      throw new Error(`Daemon ${method} ${apiPath} failed (${res.status}): ${errMsg}`);
    }
    return parsed as T;
  }

  async getAdminStatus(): Promise<DaemonAdminStatus> {
    return this.requestJson<DaemonAdminStatus>('GET', '/v1/admin/status');
  }

  async listRepos(query?: string): Promise<DaemonRepoItem[]> {
    const qs = query ? `?q=${encodeURIComponent(query)}` : '';
    const res = await this.requestJson<{ repos: DaemonRepoItem[] }>('GET', `/v1/repos${qs}`);
    return res.repos || [];
  }

  async listSessions(): Promise<DaemonSessionSummary[]> {
    const res = await this.requestJson<{ sessions: DaemonSessionSummary[] }>('GET', '/v1/sessions');
    return res.sessions || [];
  }

  async getSessionDetail(sessionPath: string): Promise<DaemonSessionDetail> {
    return this.requestJson<DaemonSessionDetail>(
      'GET',
      `/v1/sessions/detail?path=${encodeURIComponent(sessionPath)}`,
    );
  }

  async createSession(input: {
    cwd?: string;
    git_remote?: string;
    repo_name?: string;
    branch?: string;
    title?: string;
    prompt?: string;
    permission_mode?: string;
    origin?: { platform: string; device?: string; client?: string; created_at?: number };
    images?: { data_base64: string; mime: string; name?: string }[];
  }): Promise<{ ok: boolean; path: string; cwd: string; branch: string | null; base_branch: string | null }> {
    return this.requestJson('POST', '/v1/sessions', input as Record<string, unknown>);
  }

  async sendMessage(input: {
    path: string;
    text: string;
    mode?: 'steer' | 'queue';
    images?: { data_base64: string; mime: string; name?: string }[];
  }): Promise<{ ok: boolean }> {
    return this.requestJson('POST', '/v1/sessions/send', {
      path: input.path,
      text: input.text,
      mode: input.mode ?? 'steer',
      images: input.images ?? [],
    });
  }

  async abortSession(sessionPath: string): Promise<{ ok: boolean }> {
    return this.requestJson('POST', '/v1/sessions/abort', { path: sessionPath });
  }

  async answerDialog(
    sessionPath: string,
    dialogId: string,
    response: Record<string, unknown>,
  ): Promise<{ ok: boolean }> {
    return this.requestJson('POST', '/v1/sessions/dialog', {
      path: sessionPath,
      dialog_id: dialogId,
      response,
    });
  }

  /**
   * Opens a `/v1/ws` WebSocket subscription for a single session path on the developer's daemon.
   */
  watchSession(
    sessionPath: string,
    handlers: {
      onUpdate: (detail: DaemonSessionDetail) => void;
      onNotification?: (event: DaemonNotificationEvent) => void;
      onClose?: (reason?: string) => void;
    },
  ): { close: () => void } {
    const wsUrl = `${this.endpoint.wsUrl}/v1/ws?token=${encodeURIComponent(this.endpoint.internalToken)}`;
    const ws = new WebSocket(wsUrl);
    let closed = false;

    ws.addEventListener('open', () => {
      if (closed) return;
      ws.send(
        JSON.stringify({
          type: 'hello',
          device: 'Pui Cloud Hub',
          platform: 'slack',
        }),
      );
      ws.send(JSON.stringify({ type: 'subscribe', path: sessionPath }));
    });

    ws.addEventListener('message', (ev) => {
      if (closed) return;
      try {
        const msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
        if (msg.type === 'session_updated' && msg.path === sessionPath && msg.detail) {
          handlers.onUpdate(msg.detail as DaemonSessionDetail);
        } else if (msg.type === 'notification' && msg.event) {
          const notif = msg.event as DaemonNotificationEvent;
          if (notif.path === sessionPath) {
            handlers.onNotification?.(notif);
          }
        }
      } catch {
        // ignore malformed frames
      }
    });

    const finish = (reason?: string) => {
      if (closed) return;
      closed = true;
      handlers.onClose?.(reason);
    };

    ws.addEventListener('close', () => finish('closed'));
    ws.addEventListener('error', () => finish('error'));

    return {
      close() {
        if (closed) return;
        closed = true;
        try {
          ws.close();
        } catch {
          // ignore
        }
      },
    };
  }
}
