import type { HubConfig } from './config.ts';
import type { DeveloperSandboxSpec, SandboxDriver, SandboxEndpoint } from './drivers/types.ts';
import type { DeveloperRecord, HubStore } from './store.ts';

export class SandboxManager {
  private readonly config: HubConfig;
  private readonly store: HubStore;
  private readonly driver: SandboxDriver;
  private readonly inflightWakes = new Map<string, Promise<SandboxEndpoint>>();
  private readonly activeProxyClients = new Map<string, number>();
  private readonly cachedEndpoints = new Map<string, SandboxEndpoint>();
  private reapTimer: ReturnType<typeof setInterval> | null = null;

  constructor(config: HubConfig, store: HubStore, driver: SandboxDriver) {
    this.config = config;
    this.store = store;
    this.driver = driver;
  }

  specFor(dev: DeveloperRecord): DeveloperSandboxSpec {
    return {
      developerId: dev.id,
      slug: dev.slug,
      displayName: dev.display_name,
      internalToken: dev.internal_token,
    };
  }

  touch(developerId: string): void {
    this.store.touchDeveloper(developerId, Date.now());
  }

  incProxyClient(developerId: string): void {
    this.activeProxyClients.set(developerId, (this.activeProxyClients.get(developerId) ?? 0) + 1);
    this.touch(developerId);
  }

  decProxyClient(developerId: string): void {
    const next = Math.max(0, (this.activeProxyClients.get(developerId) ?? 0) - 1);
    if (next === 0) this.activeProxyClients.delete(developerId);
    else this.activeProxyClients.set(developerId, next);
    this.touch(developerId);
  }

  /**
   * Ensures the developer's sandbox is started and passing `/v1/health`.
   * Coalesces concurrent wake calls for the same developer.
   */
  async ensureReady(dev: DeveloperRecord): Promise<SandboxEndpoint> {
    this.touch(dev.id);

    const existing = this.inflightWakes.get(dev.id);
    if (existing) return existing;

    const promise = (async () => {
      const spec = this.specFor(dev);
      const endpoint = await this.driver.ensureStarted(spec);
      await this.waitHealthy(endpoint);
      this.cachedEndpoints.set(dev.id, endpoint);
      return endpoint;
    })();

    this.inflightWakes.set(dev.id, promise);
    try {
      return await promise;
    } finally {
      this.inflightWakes.delete(dev.id);
    }
  }

  async getRunning(dev: DeveloperRecord): Promise<SandboxEndpoint | null> {
    const ep = await this.driver.getRunning(this.specFor(dev));
    if (ep) this.cachedEndpoints.set(dev.id, ep);
    else this.cachedEndpoints.delete(dev.id);
    return ep;
  }

  async stopDeveloperSandbox(dev: DeveloperRecord): Promise<void> {
    this.cachedEndpoints.delete(dev.id);
    await this.driver.stop(this.specFor(dev));
  }

  private async waitHealthy(endpoint: SandboxEndpoint): Promise<void> {
    const deadline = Date.now() + this.config.wake_timeout_ms;
    let lastError = 'not ready';
    while (Date.now() < deadline) {
      try {
        const res = await fetch(`${endpoint.baseUrl}/v1/health`, {
          signal: AbortSignal.timeout(2000),
        });
        if (res.ok) return;
        lastError = `HTTP ${res.status}`;
      } catch (err) {
        lastError = err instanceof Error ? err.message : String(err);
      }
      await new Promise((r) => setTimeout(r, 250));
    }
    throw new Error(
      `Sandbox ${endpoint.instanceName} did not become healthy within ${this.config.wake_timeout_ms}ms (${lastError})`,
    );
  }

  /** Checks whether a running sandbox currently has busy agents or open approval dialogs. */
  private async hasActiveSessions(endpoint: SandboxEndpoint): Promise<boolean> {
    try {
      const res = await fetch(`${endpoint.baseUrl}/v1/sessions`, {
        headers: { Authorization: `Bearer ${endpoint.internalToken}` },
        signal: AbortSignal.timeout(3000),
      });
      if (!res.ok) return false;
      const body = (await res.json()) as {
        sessions?: { busy?: boolean; has_pending_dialog?: boolean }[];
      };
      return Boolean(body.sessions?.some((s) => s.busy || s.has_pending_dialog));
    } catch {
      return false;
    }
  }

  /** Stops any developer sandboxes idle past `idle_timeout_ms` with no active clients or busy runs. */
  async reapIdle(now = Date.now()): Promise<string[]> {
    if (this.config.idle_timeout_ms <= 0) return [];
    const stopped: string[] = [];
    for (const dev of this.store.listDevelopers()) {
      if ((this.activeProxyClients.get(dev.id) ?? 0) > 0) continue;
      if (this.inflightWakes.has(dev.id)) continue;
      if (now - dev.last_active_at < this.config.idle_timeout_ms) continue;

      const ep = await this.getRunning(dev);
      if (!ep) continue;
      if (await this.hasActiveSessions(ep)) {
        this.touch(dev.id);
        continue;
      }
      await this.stopDeveloperSandbox(dev);
      stopped.push(dev.slug);
    }
    return stopped;
  }

  startReaper(): void {
    if (this.reapTimer || this.config.idle_timeout_ms <= 0) return;
    this.reapTimer = setInterval(() => {
      void this.reapIdle().catch(() => {});
    }, Math.max(5_000, this.config.reap_interval_ms));
    this.reapTimer.unref();
  }

  async close(): Promise<void> {
    if (this.reapTimer) {
      clearInterval(this.reapTimer);
      this.reapTimer = null;
    }
    if (this.driver.closeAll) {
      await this.driver.closeAll();
    }
  }
}
