import http from 'node:http';
import path from 'node:path';
import type { Duplex } from 'node:stream';
import type { HubConfig } from './config.ts';
import { DockerSandboxDriver } from './drivers/docker.ts';
import { KubernetesSandboxDriver } from './drivers/k8s.ts';
import { ProcessSandboxDriver } from './drivers/process.ts';
import type { SandboxDriver } from './drivers/types.ts';
import { SandboxManager } from './orchestrator.ts';
import {
  authenticateDeveloper,
  proxyHttpToDeveloper,
  proxyWebSocketToDeveloper,
} from './proxy.ts';
import { SlackWebApiClient, type SlackApi } from './slack-api.ts';
import { SlackBridge } from './slack-bridge.ts';
import { SlackSocketModeClient } from './slack-socket.ts';
import { HubStore } from './store.ts';

function sendJson(res: http.ServerResponse, status: number, payload: unknown): void {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': String(Buffer.byteLength(body, 'utf8')),
    'Cache-Control': 'no-store',
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Headers': 'Authorization, Content-Type',
    'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
  });
  res.end(body);
}

export function createSandboxDriver(config: HubConfig): SandboxDriver {
  if (config.driver === 'k8s') return new KubernetesSandboxDriver(config);
  if (config.driver === 'docker') return new DockerSandboxDriver(config);
  return new ProcessSandboxDriver(config);
}

export class PuiHubServer {
  readonly config: HubConfig;
  readonly store: HubStore;
  readonly sandboxes: SandboxManager;
  readonly slackBridge: SlackBridge | null;
  private socketClient: SlackSocketModeClient | null = null;
  private readonly server: http.Server;
  private readonly log: (msg: string) => void;

  constructor(opts: {
    config: HubConfig;
    store?: HubStore;
    driver?: SandboxDriver;
    slackApi?: SlackApi;
    disableSocketMode?: boolean;
    onLog?: (msg: string) => void;
  }) {
    this.config = opts.config;
    this.log = opts.onLog ?? ((msg) => console.log(`[pui-hub] ${msg}`));
    this.store = opts.store ?? new HubStore(path.join(opts.config.data_dir, 'hub.sqlite'));
    const driver = opts.driver ?? createSandboxDriver(opts.config);
    this.sandboxes = new SandboxManager(opts.config, this.store, driver);

    const slackApi =
      opts.slackApi ??
      (opts.config.slack_bot_token ? new SlackWebApiClient(opts.config.slack_bot_token) : null);

    if (slackApi) {
      this.slackBridge = new SlackBridge({
        config: opts.config,
        store: this.store,
        sandboxes: this.sandboxes,
        slack: slackApi,
        onLog: this.log,
      });
      if (!opts.disableSocketMode && opts.config.slack_app_token) {
        this.socketClient = new SlackSocketModeClient(opts.config.slack_app_token, {
          onEvent: (p) => this.slackBridge!.handleEvent(p),
          onSlashCommand: (p) => this.slackBridge!.handleSlashCommand(p),
          onInteractive: (p) => this.slackBridge!.handleInteractive(p),
          onLog: this.log,
        });
      }
    } else {
      this.slackBridge = null;
    }

    this.server = http.createServer((req, res) => {
      void this.handleHttp(req, res);
    });
    this.server.on('upgrade', (req, socket, head) => {
      void this.handleUpgrade(req, socket, head);
    });
  }

  async listen(host = this.config.bind_host, port = this.config.port): Promise<{ host: string; port: number }> {
    await new Promise<void>((resolve, reject) => {
      this.server.once('error', reject);
      this.server.listen(port, host, () => {
        this.server.off('error', reject);
        resolve();
      });
    });

    this.sandboxes.startReaper();

    if (this.slackBridge && this.socketClient) {
      await this.slackBridge.init();
      await this.socketClient.start();
    }

    const addr = this.server.address();
    if (!addr || typeof addr === 'string') {
      return { host, port };
    }
    return { host: addr.address, port: addr.port };
  }

  async close(): Promise<void> {
    this.socketClient?.stop();
    this.slackBridge?.close();
    await new Promise<void>((resolve) => {
      this.server.close(() => resolve());
    });
    await this.sandboxes.close();
    this.store.close();
  }

  private async handleHttp(req: http.IncomingMessage, res: http.ServerResponse): Promise<void> {
    if (req.method === 'OPTIONS') {
      res.writeHead(204, {
        'Access-Control-Allow-Origin': '*',
        'Access-Control-Allow-Headers': 'Authorization, Content-Type',
        'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
      });
      res.end();
      return;
    }

    const url = new URL(req.url || '/', `http://localhost:${this.config.port}`);
    const method = (req.method || 'GET').toUpperCase();

    // Kubernetes liveness / readiness probes & Remote v1 unauthenticated health check.
    if (
      method === 'GET' &&
      (url.pathname === '/healthz' || url.pathname === '/readyz' || url.pathname === '/v1/health')
    ) {
      sendJson(res, 200, {
        ok: true,
        protocol_version: 1,
        host_type: 'cloud_hub',
        driver: this.config.driver,
        slack_enabled: Boolean(this.slackBridge),
      });
      return;
    }

    if (!url.pathname.startsWith('/v1/')) {
      sendJson(res, 404, { error: 'Not found' });
      return;
    }

    const dev = authenticateDeveloper(this.store, req, url);
    if (!dev) {
      sendJson(res, 401, { error: 'Unauthorized' });
      return;
    }

    try {
      await proxyHttpToDeveloper(req, res, url, dev, this.sandboxes);
    } catch (err) {
      if (!res.headersSent) {
        sendJson(res, 502, {
          error: err instanceof Error ? err.message : String(err),
        });
      }
    }
  }

  private async handleUpgrade(
    req: http.IncomingMessage,
    socket: Duplex,
    head: Buffer,
  ): Promise<void> {
    const url = new URL(req.url || '/', `http://localhost:${this.config.port}`);
    if (url.pathname !== '/v1/ws' && url.pathname !== '/v1/rpc') {
      socket.write('HTTP/1.1 404 Not Found\r\n\r\n');
      socket.destroy();
      return;
    }

    const dev = authenticateDeveloper(this.store, req, url);
    if (!dev) {
      socket.write('HTTP/1.1 401 Unauthorized\r\n\r\n');
      socket.destroy();
      return;
    }

    await proxyWebSocketToDeveloper(req, socket, head, url, dev, this.sandboxes);
  }
}
