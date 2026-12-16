import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import type { HubConfig } from '../config.ts';
import type { DeveloperSandboxSpec, SandboxDriver, SandboxEndpoint } from './types.ts';

const execFileAsync = promisify(execFile);

export type DockerExecFn = (args: string[]) => Promise<{ stdout: string; stderr: string }>;

function defaultDockerExec(args: string[]): Promise<{ stdout: string; stderr: string }> {
  return execFileAsync('docker', args, { timeout: 30_000 });
}

export function dockerResourceNames(slug: string): { container: string; volume: string } {
  const safe = slug.toLowerCase().replace(/[^a-z0-9-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 44);
  return {
    container: `pui-dev-${safe}`,
    volume: `pui-vol-${safe}`,
  };
}

export class DockerSandboxDriver implements SandboxDriver {
  readonly name = 'docker';
  private readonly config: HubConfig;
  private readonly exec: DockerExecFn;

  constructor(config: HubConfig, exec: DockerExecFn = defaultDockerExec) {
    this.config = config;
    this.exec = exec;
  }

  private async resolveEndpoint(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint | null> {
    const names = dockerResourceNames(spec.slug);
    try {
      const inspect = await this.exec([
        'inspect',
        '-f',
        '{{.State.Running}}',
        names.container,
      ]);
      if (inspect.stdout.trim() !== 'true') return null;
    } catch {
      return null;
    }

    if (this.config.docker.network) {
      const host = names.container;
      const port = 4817;
      return {
        host,
        port,
        baseUrl: `http://${host}:${port}`,
        wsUrl: `ws://${host}:${port}`,
        internalToken: spec.internalToken,
        instanceName: names.container,
      };
    }

    const portOut = await this.exec(['port', names.container, '4817/tcp']);
    const line = portOut.stdout.trim().split('\n')[0] || '';
    const match = line.match(/:(\d+)$/);
    if (!match) {
      throw new Error(`Could not resolve published port for container ${names.container}: ${line}`);
    }
    const host = this.config.docker.publish_host || '127.0.0.1';
    const port = Number(match[1]);
    return {
      host,
      port,
      baseUrl: `http://${host}:${port}`,
      wsUrl: `ws://${host}:${port}`,
      internalToken: spec.internalToken,
      instanceName: names.container,
    };
  }

  async ensureStarted(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint> {
    const existing = await this.resolveEndpoint(spec);
    if (existing) return existing;

    const names = dockerResourceNames(spec.slug);
    // Ensure persistent named volume exists.
    await this.exec(['volume', 'create', names.volume]);
    // Remove any exited container with the same name so we can cleanly recreate it.
    await this.exec(['rm', '-f', names.container]).catch(() => {});

    const runArgs = [
      'run',
      '-d',
      '--name',
      names.container,
      '--restart',
      'unless-stopped',
      '--cap-drop=ALL',
      '--security-opt=no-new-privileges:true',
      '--memory',
      this.config.docker.memory_limit,
      '--cpus',
      this.config.docker.cpus,
      '-v',
      `${names.volume}:/home/pui`,
      '-e',
      'HOME=/home/pui',
      '-e',
      'PUI_DAEMON_HOME=/home/pui/.pui-daemon',
      '-e',
      'PI_CODING_AGENT_DIR=/home/pui/.pi/agent',
      '-e',
      'PUI_DAEMON_WORKSPACES=/home/pui/workspaces',
      '-e',
      'PUI_DAEMON_BIND=all',
      '-e',
      'PORT=4817',
      '-e',
      `PUI_DAEMON_NAME=${spec.displayName || spec.slug} (Cloud)`,
      '-e',
      `PUI_DAEMON_TOKEN=${spec.internalToken}`,
      '--label',
      'pui.managed-by=pui-hub',
      '--label',
      `pui.developer=${spec.slug}`,
    ];

    if (this.config.docker.network) {
      runArgs.push('--network', this.config.docker.network);
    } else {
      runArgs.push('-p', `${this.config.docker.publish_host}:0:4817`);
    }

    runArgs.push(this.config.daemon_image);
    await this.exec(runArgs);

    const endpoint = await this.resolveEndpoint(spec);
    if (!endpoint) {
      throw new Error(`Docker container ${names.container} failed to stay running.`);
    }
    return endpoint;
  }

  async getRunning(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint | null> {
    return this.resolveEndpoint(spec);
  }

  async stop(spec: DeveloperSandboxSpec): Promise<void> {
    const names = dockerResourceNames(spec.slug);
    await this.exec(['rm', '-f', names.container]).catch(() => {});
  }
}
