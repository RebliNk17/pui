import fs from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import type { HubConfig } from '../config.ts';
import type { DeveloperSandboxSpec, SandboxDriver, SandboxEndpoint } from './types.ts';

export interface K8sResponse {
  status: number;
  body: Record<string, unknown> | null;
  rawText: string;
}

export type K8sRequestFn = (
  method: string,
  apiPath: string,
  body?: Record<string, unknown>,
) => Promise<K8sResponse>;

export function k8sResourceNames(slug: string): {
  pvc: string;
  secret: string;
  service: string;
  pod: string;
} {
  const safe = slug
    .toLowerCase()
    .replace(/[^a-z0-9-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 44);
  return {
    pvc: `pui-pvc-${safe}`,
    secret: `pui-sec-${safe}`,
    service: `pui-dev-${safe}`,
    pod: `pui-dev-${safe}`,
  };
}

export function buildDeveloperLabels(spec: DeveloperSandboxSpec): Record<string, string> {
  return {
    'app.kubernetes.io/name': 'pui-daemon',
    'app.kubernetes.io/component': 'developer-sandbox',
    'app.kubernetes.io/managed-by': 'pui-hub',
    'pui.dev/developer': spec.slug,
  };
}

export function buildDeveloperPvc(
  config: HubConfig,
  spec: DeveloperSandboxSpec,
): Record<string, unknown> {
  const names = k8sResourceNames(spec.slug);
  const specObj: Record<string, unknown> = {
    accessModes: ['ReadWriteOnce'],
    resources: {
      requests: { storage: config.k8s.pvc_size },
    },
  };
  if (config.k8s.storage_class) {
    specObj.storageClassName = config.k8s.storage_class;
  }
  return {
    apiVersion: 'v1',
    kind: 'PersistentVolumeClaim',
    metadata: {
      name: names.pvc,
      namespace: config.k8s.namespace,
      labels: buildDeveloperLabels(spec),
    },
    spec: specObj,
  };
}

export function buildDeveloperSecret(
  config: HubConfig,
  spec: DeveloperSandboxSpec,
): Record<string, unknown> {
  const names = k8sResourceNames(spec.slug);
  return {
    apiVersion: 'v1',
    kind: 'Secret',
    metadata: {
      name: names.secret,
      namespace: config.k8s.namespace,
      labels: buildDeveloperLabels(spec),
    },
    type: 'Opaque',
    stringData: {
      PUI_DAEMON_TOKEN: spec.internalToken,
    },
  };
}

export function buildDeveloperService(
  config: HubConfig,
  spec: DeveloperSandboxSpec,
): Record<string, unknown> {
  const names = k8sResourceNames(spec.slug);
  return {
    apiVersion: 'v1',
    kind: 'Service',
    metadata: {
      name: names.service,
      namespace: config.k8s.namespace,
      labels: buildDeveloperLabels(spec),
    },
    spec: {
      type: 'ClusterIP',
      selector: {
        'app.kubernetes.io/component': 'developer-sandbox',
        'pui.dev/developer': spec.slug,
      },
      ports: [
        {
          name: 'http',
          port: 4817,
          targetPort: 4817,
          protocol: 'TCP',
        },
      ],
    },
  };
}

export function buildDeveloperPod(
  config: HubConfig,
  spec: DeveloperSandboxSpec,
): Record<string, unknown> {
  const names = k8sResourceNames(spec.slug);
  const podSpec: Record<string, unknown> = {
    restartPolicy: 'Always',
    automountServiceAccountToken: false,
    securityContext: {
      runAsNonRoot: true,
      runAsUser: 1000,
      runAsGroup: 1000,
      fsGroup: 1000,
      seccompProfile: { type: 'RuntimeDefault' },
    },
    containers: [
      {
        name: 'pui-daemon',
        image: config.daemon_image,
        imagePullPolicy: config.k8s.image_pull_policy,
        ports: [{ name: 'http', containerPort: 4817 }],
        env: [
          { name: 'HOME', value: '/home/pui' },
          { name: 'PUI_DAEMON_HOME', value: '/home/pui/.pui-daemon' },
          { name: 'PI_CODING_AGENT_DIR', value: '/home/pui/.pi/agent' },
          { name: 'PUI_DAEMON_WORKSPACES', value: '/home/pui/workspaces' },
          { name: 'PUI_DAEMON_BIND', value: 'all' },
          { name: 'PORT', value: '4817' },
          { name: 'PUI_DAEMON_NAME', value: `${spec.displayName || spec.slug} (Cloud)` },
          {
            name: 'PUI_DAEMON_TOKEN',
            valueFrom: {
              secretKeyRef: {
                name: names.secret,
                key: 'PUI_DAEMON_TOKEN',
              },
            },
          },
        ],
        volumeMounts: [{ name: 'dev-home', mountPath: '/home/pui' }],
        resources: {
          requests: {
            cpu: config.k8s.cpu_request,
            memory: config.k8s.memory_request,
          },
          limits: {
            cpu: config.k8s.cpu_limit,
            memory: config.k8s.memory_limit,
          },
        },
        securityContext: {
          allowPrivilegeEscalation: false,
          capabilities: { drop: ['ALL'] },
        },
        readinessProbe: {
          httpGet: { path: '/v1/health', port: 4817 },
          initialDelaySeconds: 1,
          periodSeconds: 2,
          failureThreshold: 30,
        },
        livenessProbe: {
          httpGet: { path: '/v1/health', port: 4817 },
          initialDelaySeconds: 10,
          periodSeconds: 15,
        },
      },
    ],
    volumes: [
      {
        name: 'dev-home',
        persistentVolumeClaim: { claimName: names.pvc },
      },
    ],
  };

  if (config.k8s.service_account) {
    podSpec.serviceAccountName = config.k8s.service_account;
  }
  if (config.k8s.runtime_class) {
    podSpec.runtimeClassName = config.k8s.runtime_class;
  }
  if (config.k8s.image_pull_secret) {
    podSpec.imagePullSecrets = [{ name: config.k8s.image_pull_secret }];
  }

  return {
    apiVersion: 'v1',
    kind: 'Pod',
    metadata: {
      name: names.pod,
      namespace: config.k8s.namespace,
      labels: buildDeveloperLabels(spec),
      annotations: {
        'pui.dev/developer-id': spec.developerId,
      },
    },
    spec: podSpec,
  };
}

function defaultK8sRequester(config: HubConfig): K8sRequestFn {
  const tokenPath = '/var/run/secrets/kubernetes.io/serviceaccount/token';
  const loadToken = (): string => {
    if (config.k8s.bearer_token) return config.k8s.bearer_token;
    try {
      return fs.readFileSync(tokenPath, 'utf8').trim();
    } catch {
      return '';
    }
  };
  let ca: Buffer | undefined;
  try {
    if (config.k8s.ca_cert_path && fs.existsSync(config.k8s.ca_cert_path)) {
      ca = fs.readFileSync(config.k8s.ca_cert_path);
    }
  } catch {
    ca = undefined;
  }

  return (method, apiPath, body) =>
    new Promise<K8sResponse>((resolve, reject) => {
      const target = new URL(apiPath, config.k8s.api_url.replace(/\/+$/, '') + '/');
      const isHttps = target.protocol === 'https:';
      const payload = body ? Buffer.from(JSON.stringify(body), 'utf8') : null;
      const headers: Record<string, string> = {
        Accept: 'application/json',
      };
      const token = loadToken();
      if (token) headers.Authorization = `Bearer ${token}`;
      if (payload) {
        headers['Content-Type'] = 'application/json';
        headers['Content-Length'] = String(payload.length);
      }

      const lib = isHttps ? https : http;
      const req = lib.request(
        {
          hostname: target.hostname,
          port: target.port || (isHttps ? 443 : 80),
          path: target.pathname + target.search,
          method,
          headers,
          ...(isHttps && ca ? { ca } : {}),
        },
        (res) => {
          const chunks: Buffer[] = [];
          res.on('data', (c: Buffer) => chunks.push(c));
          res.on('end', () => {
            const rawText = Buffer.concat(chunks).toString('utf8');
            let parsed: Record<string, unknown> | null = null;
            try {
              parsed = rawText ? (JSON.parse(rawText) as Record<string, unknown>) : null;
            } catch {
              parsed = null;
            }
            resolve({ status: res.statusCode || 500, body: parsed, rawText });
          });
        },
      );
      req.on('error', reject);
      if (payload) req.write(payload);
      req.end();
    });
}

export class KubernetesSandboxDriver implements SandboxDriver {
  readonly name = 'k8s';
  private readonly config: HubConfig;
  private readonly request: K8sRequestFn;

  constructor(config: HubConfig, request?: K8sRequestFn) {
    this.config = config;
    this.request = request ?? defaultK8sRequester(config);
  }

  private nsPath(resource: string, name?: string): string {
    const ns = encodeURIComponent(this.config.k8s.namespace);
    return name
      ? `/api/v1/namespaces/${ns}/${resource}/${encodeURIComponent(name)}`
      : `/api/v1/namespaces/${ns}/${resource}`;
  }

  private endpointFor(spec: DeveloperSandboxSpec): SandboxEndpoint {
    const names = k8sResourceNames(spec.slug);
    const host = `${names.service}.${this.config.k8s.namespace}.svc.cluster.local`;
    const port = 4817;
    return {
      host,
      port,
      baseUrl: `http://${host}:${port}`,
      wsUrl: `ws://${host}:${port}`,
      internalToken: spec.internalToken,
      instanceName: names.pod,
    };
  }

  private async ensureResource(
    resource: string,
    name: string,
    manifest: Record<string, unknown>,
  ): Promise<void> {
    const getRes = await this.request('GET', this.nsPath(resource, name));
    if (getRes.status === 200) return;
    if (getRes.status !== 404) {
      throw new Error(`K8s GET ${resource}/${name} failed (${getRes.status}): ${getRes.rawText}`);
    }
    const createRes = await this.request('POST', this.nsPath(resource), manifest);
    if (createRes.status !== 200 && createRes.status !== 201 && createRes.status !== 409) {
      throw new Error(
        `K8s POST ${resource}/${name} failed (${createRes.status}): ${createRes.rawText}`,
      );
    }
  }

  async ensureStarted(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint> {
    const names = k8sResourceNames(spec.slug);
    await this.ensureResource('persistentvolumeclaims', names.pvc, buildDeveloperPvc(this.config, spec));
    await this.ensureResource('secrets', names.secret, buildDeveloperSecret(this.config, spec));
    await this.ensureResource('services', names.service, buildDeveloperService(this.config, spec));

    const podGet = await this.request('GET', this.nsPath('pods', names.pod));
    if (podGet.status === 200) {
      const phase = String(
        ((podGet.body?.status as Record<string, unknown> | undefined)?.phase as string | undefined) || '',
      );
      const deleting = Boolean(
        (podGet.body?.metadata as Record<string, unknown> | undefined)?.deletionTimestamp,
      );
      if (deleting || phase === 'Failed' || phase === 'Succeeded') {
        if (!deleting) {
          await this.request('DELETE', this.nsPath('pods', names.pod));
        }
        await this.waitPodDeleted(names.pod);
        await this.createPod(spec);
      }
    } else if (podGet.status === 404) {
      await this.createPod(spec);
    } else {
      throw new Error(`K8s GET pods/${names.pod} failed (${podGet.status}): ${podGet.rawText}`);
    }

    return this.endpointFor(spec);
  }

  private async createPod(spec: DeveloperSandboxSpec): Promise<void> {
    const res = await this.request('POST', this.nsPath('pods'), buildDeveloperPod(this.config, spec));
    if (res.status !== 200 && res.status !== 201 && res.status !== 409) {
      throw new Error(`K8s POST pod failed (${res.status}): ${res.rawText}`);
    }
  }

  private async waitPodDeleted(podName: string, timeoutMs = 20_000): Promise<void> {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const res = await this.request('GET', this.nsPath('pods', podName));
      if (res.status === 404) return;
      await new Promise((r) => setTimeout(r, 400));
    }
  }

  async getRunning(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint | null> {
    const names = k8sResourceNames(spec.slug);
    const res = await this.request('GET', this.nsPath('pods', names.pod));
    if (res.status !== 200) return null;
    const phase = String(
      ((res.body?.status as Record<string, unknown> | undefined)?.phase as string | undefined) || '',
    );
    const deleting = Boolean(
      (res.body?.metadata as Record<string, unknown> | undefined)?.deletionTimestamp,
    );
    if (deleting || (phase !== 'Running' && phase !== 'Pending')) return null;
    return this.endpointFor(spec);
  }

  async stop(spec: DeveloperSandboxSpec): Promise<void> {
    const names = k8sResourceNames(spec.slug);
    const res = await this.request('DELETE', this.nsPath('pods', names.pod));
    if (res.status !== 200 && res.status !== 202 && res.status !== 404) {
      throw new Error(`K8s DELETE pods/${names.pod} failed (${res.status}): ${res.rawText}`);
    }
  }
}
