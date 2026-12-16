import { spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import type { HubConfig } from '../config.ts';
import type { DeveloperSandboxSpec, SandboxDriver, SandboxEndpoint } from './types.ts';

function pickFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (!addr || typeof addr === 'string') {
        srv.close(() => reject(new Error('Failed to pick free port')));
        return;
      }
      const { port } = addr;
      srv.close(() => resolve(port));
    });
    srv.on('error', reject);
  });
}

interface RunningProcess {
  proc: ChildProcess;
  endpoint: SandboxEndpoint;
}

/**
 * Local child-process sandbox driver for macOS/Linux development and automated integration tests.
 * Spawns one isolated `pui-daemon` Node process per developer with its own home/pi/workspaces dirs.
 * Note: For production multi-developer security, use `k8s` or `docker` for OS container isolation.
 */
export class ProcessSandboxDriver implements SandboxDriver {
  readonly name = 'process';
  private readonly config: HubConfig;
  private readonly running = new Map<string, RunningProcess>();

  constructor(config: HubConfig) {
    this.config = config;
    fs.mkdirSync(config.process_driver.root_dir, { recursive: true });
  }

  async ensureStarted(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint> {
    const existing = this.running.get(spec.slug);
    if (existing && existing.proc.exitCode === null && !existing.proc.killed) {
      return existing.endpoint;
    }

    const baseDir = path.join(this.config.process_driver.root_dir, spec.slug);
    const daemonHome = path.join(baseDir, '.pui-daemon');
    const piDir = path.join(baseDir, '.pi', 'agent');
    const workspaces = path.join(baseDir, 'workspaces');
    fs.mkdirSync(daemonHome, { recursive: true });
    fs.mkdirSync(piDir, { recursive: true });
    fs.mkdirSync(workspaces, { recursive: true });

    const port = await pickFreePort();
    const proc = spawn(
      process.execPath,
      ['--experimental-strip-types', this.config.process_driver.daemon_entry],
      {
        cwd: path.dirname(path.dirname(this.config.process_driver.daemon_entry)),
        env: {
          ...process.env,
          PUI_DAEMON_HOME: daemonHome,
          PUI_DAEMON_HOME_DIR: baseDir,
          PI_CODING_AGENT_DIR: piDir,
          PUI_DAEMON_WORKSPACES: workspaces,
          PUI_DAEMON_BIND: 'localhost',
          PUI_DAEMON_PORT: String(port),
          PORT: String(port),
          PUI_DAEMON_NAME: `${spec.displayName || spec.slug} (Cloud)`,
          PUI_DAEMON_TOKEN: spec.internalToken,
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      },
    );

    const endpoint: SandboxEndpoint = {
      host: '127.0.0.1',
      port,
      baseUrl: `http://127.0.0.1:${port}`,
      wsUrl: `ws://127.0.0.1:${port}`,
      internalToken: spec.internalToken,
      instanceName: `pui-proc-${spec.slug}`,
    };

    this.running.set(spec.slug, { proc, endpoint });
    proc.on('exit', () => {
      const cur = this.running.get(spec.slug);
      if (cur && cur.proc === proc) {
        this.running.delete(spec.slug);
      }
    });

    return endpoint;
  }

  async getRunning(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint | null> {
    const existing = this.running.get(spec.slug);
    if (!existing || existing.proc.exitCode !== null || existing.proc.killed) {
      return null;
    }
    return existing.endpoint;
  }

  async stop(spec: DeveloperSandboxSpec): Promise<void> {
    const existing = this.running.get(spec.slug);
    if (!existing) return;
    this.running.delete(spec.slug);
    if (existing.proc.exitCode !== null) return;
    await new Promise<void>((resolve) => {
      const timer = setTimeout(() => {
        try {
          existing.proc.kill('SIGKILL');
        } catch {
          // ignore
        }
        resolve();
      }, 3000);
      existing.proc.once('exit', () => {
        clearTimeout(timer);
        resolve();
      });
      try {
        existing.proc.kill('SIGTERM');
      } catch {
        clearTimeout(timer);
        resolve();
      }
    });
  }

  async closeAll(): Promise<void> {
    const slugs = Array.from(this.running.keys());
    await Promise.all(
      slugs.map((slug) =>
        this.stop({
          developerId: slug,
          slug,
          displayName: slug,
          internalToken: '',
        }),
      ),
    );
  }
}
