import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export type SandboxDriverKind = 'k8s' | 'docker' | 'process';

export interface HubConfig {
  /** Display name embedded in `pui://pair?...` URIs shown to developers. */
  hub_name: string;
  /** Listen bind host for pui-hub HTTP/WS server. */
  bind_host: string;
  /** Listen port for pui-hub HTTP/WS server. */
  port: number;
  /** Public hostname/domain developers' Pui Desktop & Mobile apps connect to. */
  public_host: string;
  /** Public port embedded in pairing URIs (443 for HTTPS Ingress, or local port in dev). */
  public_port: number;
  /** Whether pairing URIs should set `tls=1`. */
  public_tls: boolean;
  /** Directory for SQLite state DB and runtime files. */
  data_dir: string;
  /** Sandbox orchestration driver (`k8s`, `docker`, or `process`). */
  driver: SandboxDriverKind;
  /** Container image for per-developer `pui-daemon` sandboxes (`k8s` & `docker` drivers). */
  daemon_image: string;
  /** Idle timeout before scaling a developer's sandbox pod/container to zero (ms). 0 disables. */
  idle_timeout_ms: number;
  /** How often the idle reaper checks running sandboxes (ms). */
  reap_interval_ms: number;
  /** Max time to wait for a waking sandbox to pass `/v1/health` (ms). */
  wake_timeout_ms: number;
  /** Default permission mode for Slack-started sessions when channel has no override. */
  default_permission_mode: string;
  /** Slack Bot token (`xoxb-...`). Optional: if omitted, hub runs in proxy-only mode. */
  slack_bot_token: string;
  /** Slack App-Level token (`xapp-...`) for Socket Mode. */
  slack_app_token: string;
  /** Optional allowlist of Slack workspace/team IDs (empty = allow any). */
  allowed_team_ids: string[];
  /** Optional allowlist of Slack user IDs (empty = allow any workspace member). */
  allowed_user_ids: string[];
  /** Optional allowlist of Slack channel IDs (DMs still allowed if user is allowed). */
  allowed_channel_ids: string[];
  /** Kubernetes-specific settings. */
  k8s: {
    namespace: string;
    storage_class: string;
    pvc_size: string;
    cpu_request: string;
    cpu_limit: string;
    memory_request: string;
    memory_limit: string;
    service_account: string;
    runtime_class: string;
    image_pull_policy: string;
    image_pull_secret: string;
    api_url: string;
    bearer_token: string;
    ca_cert_path: string;
  };
  /** Docker-specific settings. */
  docker: {
    network: string;
    memory_limit: string;
    cpus: string;
    publish_host: string;
  };
  /** Local process driver settings (for development & integration tests). */
  process_driver: {
    daemon_entry: string;
    root_dir: string;
  };
}

function splitCsv(raw: string | undefined): string[] {
  if (!raw) return [];
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

function parseBool(raw: string | undefined, fallback: boolean): boolean {
  if (raw == null || raw.trim() === '') return fallback;
  const v = raw.trim().toLowerCase();
  return v === '1' || v === 'true' || v === 'yes';
}

function parseIntEnv(raw: string | undefined, fallback: number): number {
  if (!raw) return fallback;
  const n = Number(raw);
  return Number.isFinite(n) && n >= 0 ? Math.floor(n) : fallback;
}

export function loadHubConfig(env: NodeJS.ProcessEnv = process.env): HubConfig {
  const data_dir = env.PUI_HUB_DATA_DIR?.trim() || path.join(os.homedir(), '.pui-hub');
  fs.mkdirSync(data_dir, { recursive: true });

  const rawDriver = (env.PUI_HUB_DRIVER || '').trim().toLowerCase();
  const inK8s = Boolean(env.KUBERNETES_SERVICE_HOST);
  const driver: SandboxDriverKind =
    rawDriver === 'k8s' || rawDriver === 'kubernetes'
      ? 'k8s'
      : rawDriver === 'docker'
        ? 'docker'
        : rawDriver === 'process'
          ? 'process'
          : inK8s
            ? 'k8s'
            : 'docker';

  const port = parseIntEnv(env.PORT || env.PUI_HUB_PORT, 4820);
  const public_host = env.PUI_HUB_PUBLIC_HOST?.trim() || '127.0.0.1';
  const public_tls = parseBool(env.PUI_HUB_PUBLIC_TLS, public_host !== '127.0.0.1' && public_host !== 'localhost');
  const public_port = parseIntEnv(env.PUI_HUB_PUBLIC_PORT, public_tls ? 443 : port);

  const k8sHost = env.KUBERNETES_SERVICE_HOST;
  const k8sPort = env.KUBERNETES_SERVICE_PORT || '443';
  const defaultK8sApi = k8sHost ? `https://${k8sHost}:${k8sPort}` : 'http://127.0.0.1:8001';
  const defaultDaemonEntry = path.resolve(import.meta.dirname, '../../daemon/src/index.ts');

  return {
    hub_name: env.PUI_HUB_NAME?.trim() || 'Pui Cloud',
    bind_host: env.PUI_HUB_BIND_HOST?.trim() || '0.0.0.0',
    port,
    public_host,
    public_port,
    public_tls,
    data_dir,
    driver,
    daemon_image: env.PUI_DAEMON_IMAGE?.trim() || 'pui-daemon:latest',
    idle_timeout_ms: parseIntEnv(env.PUI_HUB_IDLE_TIMEOUT_SEC, 30 * 60) * 1000,
    reap_interval_ms: parseIntEnv(env.PUI_HUB_REAP_INTERVAL_SEC, 60) * 1000,
    wake_timeout_ms: parseIntEnv(env.PUI_HUB_WAKE_TIMEOUT_SEC, 60) * 1000,
    default_permission_mode: env.PUI_HUB_DEFAULT_PERMISSION_MODE?.trim() || 'auto',
    slack_bot_token: env.SLACK_BOT_TOKEN?.trim() || '',
    slack_app_token: env.SLACK_APP_TOKEN?.trim() || '',
    allowed_team_ids: splitCsv(env.PUI_SLACK_ALLOWED_TEAMS),
    allowed_user_ids: splitCsv(env.PUI_SLACK_ALLOWED_USERS),
    allowed_channel_ids: splitCsv(env.PUI_SLACK_ALLOWED_CHANNELS),
    k8s: {
      namespace: env.PUI_K8S_NAMESPACE?.trim() || 'pui-cloud',
      storage_class: env.PUI_K8S_STORAGE_CLASS?.trim() || '',
      pvc_size: env.PUI_K8S_PVC_SIZE?.trim() || '20Gi',
      cpu_request: env.PUI_K8S_CPU_REQUEST?.trim() || '500m',
      cpu_limit: env.PUI_K8S_CPU_LIMIT?.trim() || '2',
      memory_request: env.PUI_K8S_MEMORY_REQUEST?.trim() || '1Gi',
      memory_limit: env.PUI_K8S_MEMORY_LIMIT?.trim() || '4Gi',
      service_account: env.PUI_K8S_SANDBOX_SERVICE_ACCOUNT?.trim() || '',
      runtime_class: env.PUI_K8S_RUNTIME_CLASS?.trim() || '',
      image_pull_policy: env.PUI_K8S_IMAGE_PULL_POLICY?.trim() || 'IfNotPresent',
      image_pull_secret: env.PUI_K8S_IMAGE_PULL_SECRET?.trim() || '',
      api_url: env.PUI_K8S_API_URL?.trim() || defaultK8sApi,
      bearer_token: env.PUI_K8S_BEARER_TOKEN?.trim() || '',
      ca_cert_path:
        env.PUI_K8S_CA_CERT_PATH?.trim() ||
        '/var/run/secrets/kubernetes.io/serviceaccount/ca.crt',
    },
    docker: {
      network: env.PUI_DOCKER_NETWORK?.trim() || '',
      memory_limit: env.PUI_DOCKER_MEMORY?.trim() || '4g',
      cpus: env.PUI_DOCKER_CPUS?.trim() || '2',
      publish_host: env.PUI_DOCKER_PUBLISH_HOST?.trim() || '127.0.0.1',
    },
    process_driver: {
      daemon_entry: env.PUI_PROCESS_DAEMON_ENTRY?.trim() || defaultDaemonEntry,
      root_dir: env.PUI_PROCESS_SANDBOX_DIR?.trim() || path.join(data_dir, 'sandboxes'),
    },
  };
}

export function buildDeveloperPairingUri(config: HubConfig, token: string): string {
  const params = new URLSearchParams({
    v: '1',
    host: config.public_host,
    port: String(config.public_port),
    token,
    name: config.hub_name,
    tls: config.public_tls ? '1' : '0',
  });
  return `pui://pair?${params.toString()}`;
}
