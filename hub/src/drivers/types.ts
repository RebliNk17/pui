export interface DeveloperSandboxSpec {
  developerId: string;
  slug: string;
  displayName: string;
  internalToken: string;
}

export interface SandboxEndpoint {
  host: string;
  port: number;
  baseUrl: string;
  wsUrl: string;
  internalToken: string;
  instanceName: string;
}

export interface SandboxDriver {
  readonly name: string;
  /** Ensures persistent storage + running `pui-daemon` sandbox exist and returns its internal endpoint. */
  ensureStarted(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint>;
  /** Returns the endpoint if the sandbox is currently running, or null if scaled to zero. */
  getRunning(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint | null>;
  /** Stops the running sandbox compute (Pod/container/process) while preserving persistent state. */
  stop(spec: DeveloperSandboxSpec): Promise<void>;
  /** Optional cleanup hook when `pui-hub` shuts down. */
  closeAll?(): Promise<void>;
}
