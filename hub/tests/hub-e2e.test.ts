import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { describe, it } from 'node:test';
import { acceptWebSocket, type WsClient } from '../../daemon/src/ws.ts';
import { loadHubConfig } from '../src/config.ts';
import type { DeveloperSandboxSpec, SandboxDriver, SandboxEndpoint } from '../src/drivers/types.ts';
import { PuiHubServer } from '../src/server.ts';
import { SlackBridge } from '../src/slack-bridge.ts';
import { SlackSocketModeClient } from '../src/slack-socket.ts';
import type { SlackApi, SlackFileInfo, SlackThreadMessage, SlackUserInfo } from '../src/slack-api.ts';
import { ALWAYS_ALLOW_LABEL } from '../src/dialogs.ts';

class MockSlackApi implements SlackApi {
  readonly posted: { channel: string; thread_ts?: string; text: string; blocks?: Record<string, unknown>[]; ts: string }[] = [];
  readonly updated: { channel: string; ts: string; text: string; blocks?: Record<string, unknown>[] }[] = [];
  readonly ephemerals: { channel: string; user: string; thread_ts?: string; text: string }[] = [];
  readonly reactions: { op: 'add' | 'remove'; channel: string; timestamp: string; name: string }[] = [];
  threadReplies: SlackThreadMessage[] = [];
  private tsSeq = 1;

  async authTest() {
    return { user_id: 'U_BOT', team_id: 'T_TEAM', bot_id: 'B_BOT' };
  }
  async usersInfo(userId: string): Promise<SlackUserInfo> {
    const map: Record<string, SlackUserInfo> = {
      U_ALICE: { id: 'U_ALICE', name: 'alice', real_name: 'Alice Dev', email: 'alice@co.dev' },
      U_BOB: { id: 'U_BOB', name: 'bob', real_name: 'Bob Dev', email: 'bob@co.dev' },
    };
    return map[userId] ?? { id: userId, name: userId, real_name: userId, email: null };
  }
  async postMessage(input: { channel: string; thread_ts?: string; text: string; blocks?: Record<string, unknown>[] }) {
    const ts = `1700000.${String(this.tsSeq++).padStart(6, '0')}`;
    this.posted.push({ ...input, ts });
    return { ts, channel: input.channel };
  }
  async updateMessage(input: { channel: string; ts: string; text: string; blocks?: Record<string, unknown>[] }) {
    this.updated.push(input);
  }
  async postEphemeral(input: { channel: string; user: string; thread_ts?: string; text: string }) {
    this.ephemerals.push(input);
  }
  async addReaction(channel: string, timestamp: string, name: string) {
    this.reactions.push({ op: 'add', channel, timestamp, name });
  }
  async removeReaction(channel: string, timestamp: string, name: string) {
    this.reactions.push({ op: 'remove', channel, timestamp, name });
  }
  async getThreadReplies(): Promise<SlackThreadMessage[]> {
    return this.threadReplies;
  }
  async downloadFile(_file: SlackFileInfo) {
    return null;
  }
}

interface FakeDaemonState {
  server: http.Server;
  port: number;
  slug: string;
  internalToken: string;
  clients: Set<WsClient>;
  createdSessions: Record<string, unknown>[];
  dialogAnswers: { dialog_id: string; response: Record<string, unknown> }[];
  abortedPaths: string[];
  busy: boolean;
  hasPiAuth: boolean;
  lastAuthHeader: string | null;
  lastQueryToken: string | null;
  emitSessionUpdate: (sessionPath: string, detail: Record<string, unknown>) => void;
}

async function startFakeDaemon(slug: string, internalToken: string): Promise<FakeDaemonState> {
  const clients = new Set<WsClient>();
  const state: FakeDaemonState = {
    server: null as unknown as http.Server,
    port: 0,
    slug,
    internalToken,
    clients,
    createdSessions: [],
    dialogAnswers: [],
    abortedPaths: [],
    busy: false,
    hasPiAuth: true,
    lastAuthHeader: null,
    lastQueryToken: null,
    emitSessionUpdate(sessionPath, detail) {
      for (const c of clients) {
        if (c.subscribedPath === sessionPath) {
          c.sendJson({ type: 'session_updated', revision: detail.revision ?? 1, path: sessionPath, detail });
        }
      }
    },
  };

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url || '/', 'http://127.0.0.1');
    if (url.pathname === '/v1/health') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true }));
      return;
    }

    state.lastAuthHeader = req.headers.authorization || null;
    state.lastQueryToken = url.searchParams.get('token');
    if (req.headers.authorization !== `Bearer ${internalToken}`) {
      res.writeHead(401, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: 'Unauthorized' }));
      return;
    }

    const chunks: Buffer[] = [];
    for await (const c of req) chunks.push(c as Buffer);
    const bodyText = Buffer.concat(chunks).toString('utf8');
    const body = bodyText ? (JSON.parse(bodyText) as Record<string, unknown>) : {};

    if (req.method === 'GET' && url.pathname === '/v1/info') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ host_name: `${slug}-pod`, projects: ['/home/pui/workspaces/app'] }));
      return;
    }
    if (req.method === 'GET' && url.pathname === '/v1/admin/status') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          has_pi_auth: state.hasPiAuth,
          pi_auth_providers: state.hasPiAuth ? ['anthropic'] : [],
          has_git_ssh_key: true,
          github_ssh_ok: true,
          skills: ['review'],
          mcp_servers: ['playwright'],
          service_creds: [],
        }),
      );
      return;
    }
    if (req.method === 'GET' && url.pathname === '/v1/sessions') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          revision: 1,
          sessions: state.createdSessions.map((s, i) => ({
            path: `/sessions/${slug}-${i}.jsonl`,
            title: String(s.title || 'session'),
            busy: state.busy,
            has_pending_dialog: false,
          })),
        }),
      );
      return;
    }
    if (req.method === 'POST' && url.pathname === '/v1/sessions') {
      state.createdSessions.push(body);
      const sessionPath = `/sessions/${slug}-${state.createdSessions.length - 1}.jsonl`;
      res.writeHead(201, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true, path: sessionPath, cwd: '/home/pui/workspaces/app', branch: 'pui_agent/slack-task', base_branch: 'main' }));
      return;
    }
    if (req.method === 'POST' && url.pathname === '/v1/sessions/dialog') {
      state.dialogAnswers.push({
        dialog_id: String(body.dialog_id || ''),
        response: (body.response || {}) as Record<string, unknown>,
      });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true }));
      return;
    }
    if (req.method === 'POST' && url.pathname === '/v1/sessions/abort') {
      state.abortedPaths.push(String(body.path || ''));
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true }));
      return;
    }

    res.writeHead(404);
    res.end();
  });

  server.on('upgrade', (req, socket, head) => {
    const url = new URL(req.url || '/', 'http://127.0.0.1');
    const authOk =
      req.headers.authorization === `Bearer ${internalToken}` ||
      url.searchParams.get('token') === internalToken;
    if (!authOk) {
      socket.write('HTTP/1.1 401 Unauthorized\r\n\r\n');
      socket.destroy();
      return;
    }
    const client = acceptWebSocket(
      req,
      socket,
      head,
      (c, msg) => {
        if (msg.type === 'subscribe' && typeof msg.path === 'string') {
          c.subscribedPath = msg.path;
        }
      },
      (c) => clients.delete(c),
    );
    if (client) {
      clients.add(client);
      client.sendJson({ type: 'hello', protocol_version: 1, host_name: `${slug}-pod` });
    }
  });

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const addr = server.address() as { port: number };
  state.server = server;
  state.port = addr.port;
  return state;
}

class InMemoryFakeSandboxDriver implements SandboxDriver {
  readonly name = 'fake';
  readonly daemons = new Map<string, FakeDaemonState>();
  readonly stoppedSlugs: string[] = [];

  async ensureStarted(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint> {
    let d = this.daemons.get(spec.slug);
    if (!d) {
      d = await startFakeDaemon(spec.slug, spec.internalToken);
      this.daemons.set(spec.slug, d);
    }
    return {
      host: '127.0.0.1',
      port: d.port,
      baseUrl: `http://127.0.0.1:${d.port}`,
      wsUrl: `ws://127.0.0.1:${d.port}`,
      internalToken: spec.internalToken,
      instanceName: `fake-${spec.slug}`,
    };
  }

  async getRunning(spec: DeveloperSandboxSpec): Promise<SandboxEndpoint | null> {
    const d = this.daemons.get(spec.slug);
    if (!d) return null;
    return {
      host: '127.0.0.1',
      port: d.port,
      baseUrl: `http://127.0.0.1:${d.port}`,
      wsUrl: `ws://127.0.0.1:${d.port}`,
      internalToken: spec.internalToken,
      instanceName: `fake-${spec.slug}`,
    };
  }

  async stop(spec: DeveloperSandboxSpec): Promise<void> {
    const d = this.daemons.get(spec.slug);
    if (!d) return;
    this.daemons.delete(spec.slug);
    this.stoppedSlugs.push(spec.slug);
    for (const c of d.clients) c.close();
    await new Promise<void>((r) => d.server.close(() => r()));
  }

  async closeAll(): Promise<void> {
    for (const d of this.daemons.values()) {
      for (const c of d.clients) c.close();
      await new Promise<void>((r) => d.server.close(() => r()));
    }
    this.daemons.clear();
  }
}

async function waitFor(fn: () => boolean, timeoutMs = 4000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (fn()) return;
    await new Promise((r) => setTimeout(r, 30));
  }
  throw new Error('Timed out waiting for condition');
}

describe('PuiHubServer end-to-end (Remote v1 proxy + Slack bridge + per-dev isolation)', () => {
  it('routes Desktop/Mobile HTTP+WS per developer, runs Slack threads with Block Kit approvals, enforces thread ownership, and reaps idle pods', async () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pui-hub-e2e-'));
    const config = loadHubConfig({
      PUI_HUB_DATA_DIR: tmp,
      PUI_HUB_PUBLIC_HOST: 'pui.company.internal',
      PUI_HUB_PUBLIC_PORT: '443',
      PUI_HUB_PUBLIC_TLS: '1',
      PUI_HUB_IDLE_TIMEOUT_SEC: '1',
      PUI_HUB_REAP_INTERVAL_SEC: '3600',
    });

    const driver = new InMemoryFakeSandboxDriver();
    const slackApi = new MockSlackApi();
    const hub = new PuiHubServer({
      config,
      driver,
      slackApi,
      disableSocketMode: true,
      onLog: () => {},
    });

    const addr = await hub.listen('127.0.0.1', 0);
    const hubBase = `http://127.0.0.1:${addr.port}`;

    try {
      await hub.slackBridge!.init();

      // 1. Alice and Bob each run `/pui connect` to get their personal pairing URIs.
      const aliceConn = await hub.slackBridge!.handleSlashCommand({
        team_id: 'T_TEAM',
        user_id: 'U_ALICE',
        channel_id: 'C_ENG',
        text: 'connect',
      });
      const bobConn = await hub.slackBridge!.handleSlashCommand({
        team_id: 'T_TEAM',
        user_id: 'U_BOB',
        channel_id: 'C_ENG',
        text: 'connect',
      });

      const extractToken = (txt: string) => {
        const m = txt.match(/token=([a-f0-9]+)/);
        assert.ok(m, `Expected pairing token in: ${txt}`);
        return m[1];
      };
      const aliceToken = extractToken(String(aliceConn.text));
      const bobToken = extractToken(String(bobConn.text));
      assert.notEqual(aliceToken, bobToken);

      // 2. Remote v1 HTTP proxy routes Alice and Bob to their own isolated sandboxes
      //    and strips external query tokens before forwarding.
      const unauth = await fetch(`${hubBase}/v1/info`);
      assert.equal(unauth.status, 401);

      const aliceInfoRes = await fetch(`${hubBase}/v1/info?token=${aliceToken}`);
      assert.equal(aliceInfoRes.status, 200);
      const aliceInfo = (await aliceInfoRes.json()) as { host_name: string };
      assert.ok(aliceInfo.host_name.includes('alice'));

      const bobInfoRes = await fetch(`${hubBase}/v1/info`, {
        headers: { Authorization: `Bearer ${bobToken}` },
      });
      assert.equal(bobInfoRes.status, 200);
      const bobInfo = (await bobInfoRes.json()) as { host_name: string };
      assert.ok(bobInfo.host_name.includes('bob'));

      const aliceDev = hub.store.getDeveloperBySlack('T_TEAM', 'U_ALICE')!;
      const aliceDaemon = driver.daemons.get(aliceDev.slug)!;
      assert.equal(aliceDaemon.lastQueryToken, null, 'External token must be stripped');
      assert.equal(aliceDaemon.lastAuthHeader, `Bearer ${aliceDev.internal_token}`);

      // 3. Remote v1 WebSocket proxy (`/v1/ws`) connects Alice's Desktop/Mobile to Alice's pod!
      const wsHello = await new Promise<Record<string, unknown>>((resolve, reject) => {
        const ws = new WebSocket(`ws://127.0.0.1:${addr.port}/v1/ws?token=${aliceToken}`);
        ws.addEventListener('message', (ev) => {
          resolve(JSON.parse(String(ev.data)) as Record<string, unknown>);
          ws.close();
        });
        ws.addEventListener('error', () => reject(new Error('WS proxy failed')));
      });
      assert.equal(wsHello.type, 'hello');
      assert.ok(String(wsHello.host_name).includes('alice'));

      // 4. Bind channel repo & permission mode via `/pui repo` and `/pui mode`.
      await hub.slackBridge!.handleSlashCommand({
        team_id: 'T_TEAM',
        user_id: 'U_ALICE',
        channel_id: 'C_ENG',
        text: 'repo org/payments',
      });
      await hub.slackBridge!.handleSlashCommand({
        team_id: 'T_TEAM',
        user_id: 'U_ALICE',
        channel_id: 'C_ENG',
        text: 'mode manual',
      });

      // 5. Alice @mentions the bot inside a Slack thread with prior messages -> backfills context!
      slackApi.threadReplies = [
        { ts: '1700.001', user: 'U_BOB', text: 'Latency spiked on /checkout' },
        { ts: '1700.002', user: 'U_ALICE', text: '<@U_BOT> investigate checkout latency' },
      ];
      await hub.slackBridge!.handleEvent({
        team_id: 'T_TEAM',
        event_id: 'Ev1',
        event: {
          type: 'app_mention',
          user: 'U_ALICE',
          channel: 'C_ENG',
          ts: '1700.002',
          thread_ts: '1700.001',
          text: '<@U_BOT> investigate checkout latency',
        },
      });

      assert.equal(aliceDaemon.createdSessions.length, 1);
      const createdReq = aliceDaemon.createdSessions[0];
      assert.equal(createdReq.cwd, 'org/payments');
      assert.equal(createdReq.permission_mode, 'manual');
      assert.ok(String(createdReq.prompt).includes('Latency spiked on /checkout'));
      assert.ok(String(createdReq.prompt).includes('investigate checkout latency'));

      const sessionPath = `/sessions/${aliceDev.slug}-0.jsonl`;
      await waitFor(() => Array.from(aliceDaemon.clients).some((c) => c.subscribedPath === sessionPath));

      // 6. Security check: Bob tries to @mention in Alice's thread -> refused ephemerally!
      await hub.slackBridge!.handleEvent({
        team_id: 'T_TEAM',
        event_id: 'Ev2',
        event: {
          type: 'app_mention',
          user: 'U_BOB',
          channel: 'C_ENG',
          ts: '1700.003',
          thread_ts: '1700.001',
          text: '<@U_BOT> run rm -rf /',
        },
      });
      assert.ok(
        slackApi.ephemerals.some((e) => e.user === 'U_BOB' && e.text.includes('belongs to <@U_ALICE>')),
      );

      // 7. Alice's cloud agent requests a tool approval dialog -> Slack posts Block Kit buttons!
      aliceDaemon.busy = true;
      aliceDaemon.emitSessionUpdate(sessionPath, {
        path: sessionPath,
        busy: true,
        error: null,
        model_name: 'claude-sonnet',
        cost: 0.01,
        messages: [
          {
            role: 'assistant',
            text: '',
            tools: [{ id: 't1', name: 'read', args: '', output: '', failed: false, finished: true }],
          },
        ],
        dialogs: [
          {
            id: 'dlg-approve-1',
            method: 'select',
            title: 'Allow bash?\n\nRun checkout benchmark\n{"command":"npm run bench"}\n\nApprove this exact action.',
            options: ['Allow once', ALWAYS_ALLOW_LABEL, 'Deny'],
          },
        ],
        revision: 2,
      });

      await waitFor(() => slackApi.posted.some((m) => Array.isArray(m.blocks)));
      const dialogPost = slackApi.posted.find((m) => Array.isArray(m.blocks))!;
      const allowBtn = (dialogPost.blocks![1].elements as Record<string, unknown>[])[0];

      // 7a. Bob tries to click Alice's Approve button -> blocked!
      await hub.slackBridge!.handleInteractive({
        type: 'block_actions',
        user: { id: 'U_BOB' },
        channel: { id: 'C_ENG' },
        actions: [{ value: allowBtn.value }],
      });
      assert.equal(aliceDaemon.dialogAnswers.length, 0);
      assert.ok(slackApi.ephemerals.some((e) => e.user === 'U_BOB' && e.text.includes('Only <@U_ALICE>')));

      // 7b. Alice clicks "Allow once" -> forwarded to Alice's daemon!
      await hub.slackBridge!.handleInteractive({
        type: 'block_actions',
        user: { id: 'U_ALICE' },
        channel: { id: 'C_ENG' },
        actions: [{ value: allowBtn.value }],
      });
      assert.equal(aliceDaemon.dialogAnswers.length, 1);
      assert.deepEqual(aliceDaemon.dialogAnswers[0], {
        dialog_id: 'dlg-approve-1',
        response: { value: 'Allow once' },
      });

      // 7c. Multi-step `pui_ask_questions` dialog -> step 1 -> step 2 -> exact JSON answer payload!
      aliceDaemon.emitSessionUpdate(sessionPath, {
        path: sessionPath,
        busy: true,
        error: null,
        model_name: 'claude-sonnet',
        cost: 0.015,
        messages: [],
        dialogs: [
          {
            id: 'dlg-q-1',
            method: 'input',
            title: 'Pui questions',
            placeholder: JSON.stringify({
              version: 1,
              request_id: 'req-77',
              questions: [
                {
                  id: 'db',
                  question: 'Which cache?',
                  options: [{ label: 'Redis' }, { label: 'In-memory' }],
                },
                {
                  id: 'rollout',
                  question: 'Rollout strategy?',
                  options: [{ label: 'Canary' }, { label: 'All at once' }],
                },
              ],
            }),
          },
        ],
        revision: 3,
      });

      await waitFor(() => slackApi.posted.some((m) => m.text === 'Which cache?'));
      const qPost = slackApi.posted.find((m) => m.text === 'Which cache?')!;
      const q1Btn = (qPost.blocks![1].elements as Record<string, unknown>[])[0]; // Redis
      await hub.slackBridge!.handleInteractive({
        type: 'block_actions',
        user: { id: 'U_ALICE' },
        channel: { id: 'C_ENG' },
        actions: [{ value: q1Btn.value }],
      });
      // After step 1, message updates to step 2 (Rollout strategy?) without submitting yet.
      assert.equal(aliceDaemon.dialogAnswers.length, 1);
      const q2Update = slackApi.updated.find((u) => u.ts === qPost.ts && u.text === 'Rollout strategy?');
      assert.ok(q2Update && Array.isArray(q2Update.blocks));
      const q2Btn = (q2Update.blocks[1].elements as Record<string, unknown>[])[0]; // Canary
      await hub.slackBridge!.handleInteractive({
        type: 'block_actions',
        user: { id: 'U_ALICE' },
        channel: { id: 'C_ENG' },
        actions: [{ value: q2Btn.value }],
      });
      assert.equal(aliceDaemon.dialogAnswers.length, 2);
      assert.equal(aliceDaemon.dialogAnswers[1].dialog_id, 'dlg-q-1');
      const qPayload = JSON.parse(String(aliceDaemon.dialogAnswers[1].response.value)) as {
        version: number;
        request_id: string;
        cancelled: boolean;
        answers: { id: string; answer: string }[];
      };
      assert.equal(qPayload.version, 1);
      assert.equal(qPayload.request_id, 'req-77');
      assert.equal(qPayload.cancelled, false);
      assert.deepEqual(
        qPayload.answers.map((a) => [a.id, a.answer]),
        [
          ['db', 'Redis'],
          ['rollout', 'Canary'],
        ],
      );

      // 8. Agent completes turn -> mrkdwn reply posted in Slack thread + checkmark reaction!
      aliceDaemon.busy = false;
      aliceDaemon.emitSessionUpdate(sessionPath, {
        path: sessionPath,
        busy: false,
        error: null,
        model_name: 'claude-sonnet',
        cost: 0.024,
        messages: [
          {
            role: 'assistant',
            text: '## Root cause\nFound **N+1 query** in `checkout.ts`.',
            tools: [{ id: 't1', name: 'read', args: '', output: '', failed: false, finished: true }],
          },
        ],
        dialogs: [],
        revision: 3,
      });

      await waitFor(() => slackApi.posted.some((m) => m.text.includes('*Root cause*')));
      assert.ok(slackApi.posted.some((m) => m.text.includes('*N+1 query*')));
      assert.ok(
        slackApi.reactions.some((r) => r.op === 'add' && r.name === 'white_check_mark'),
      );

      // 9. Idle reaper scales idle sandboxes to zero once past idle_timeout_ms.
      const reaped = await hub.sandboxes.reapIdle(Date.now() + 5_000);
      assert.ok(reaped.includes(aliceDev.slug));
      assert.equal(driver.daemons.has(aliceDev.slug), false);
    } finally {
      await hub.close();
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it('guards unsynced sandboxes cleanly and recovers open Block Kit dialogs after a hub restart', async () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pui-hub-restart-'));
    const config = loadHubConfig({ PUI_HUB_DATA_DIR: tmp, PUI_HUB_IDLE_TIMEOUT_SEC: '0' });
    const driver = new InMemoryFakeSandboxDriver();
    const slackApi = new MockSlackApi();
    const hub = new PuiHubServer({
      config,
      driver,
      slackApi,
      disableSocketMode: true,
      onLog: () => {},
    });
    await hub.listen('127.0.0.1', 0);

    try {
      await hub.slackBridge!.init();
      await hub.slackBridge!.handleSlashCommand({
        team_id: 'T_TEAM',
        user_id: 'U_ALICE',
        channel_id: 'D_ALICE',
        channel_name: 'directmessage',
        text: 'connect',
      });
      const aliceDev = hub.store.getDeveloperBySlack('T_TEAM', 'U_ALICE')!;
      await hub.sandboxes.ensureReady(aliceDev);
      const aliceDaemon = driver.daemons.get(aliceDev.slug)!;

      // 1. When has_pi_auth is false, Slack replies with Sync-from-Mac hint and skips creating a session.
      aliceDaemon.hasPiAuth = false;
      await hub.slackBridge!.handleEvent({
        team_id: 'T_TEAM',
        event_id: 'EvUnsynced',
        event: {
          type: 'message',
          user: 'U_ALICE',
          channel: 'D_ALICE',
          channel_type: 'im',
          ts: '1800.001',
          text: 'hello cloud',
        },
      });
      assert.equal(aliceDaemon.createdSessions.length, 0);
      assert.ok(
        slackApi.updated.some((u) => u.text.includes('no AI providers synced yet')),
        'Expected friendly unsynced-providers hint',
      );

      // 2. Once synced, launch a session, emit an approval dialog, and simulate a hub restart!
      aliceDaemon.hasPiAuth = true;
      await hub.slackBridge!.handleEvent({
        team_id: 'T_TEAM',
        event_id: 'EvSynced',
        event: {
          type: 'message',
          user: 'U_ALICE',
          channel: 'D_ALICE',
          channel_type: 'im',
          ts: '1800.002',
          text: 'run migration check',
        },
      });
      assert.equal(aliceDaemon.createdSessions.length, 1);
      const sessionPath = `/sessions/${aliceDev.slug}-0.jsonl`;
      await waitFor(() => Array.from(aliceDaemon.clients).some((c) => c.subscribedPath === sessionPath));

      aliceDaemon.busy = true;
      aliceDaemon.emitSessionUpdate(sessionPath, {
        path: sessionPath,
        busy: true,
        error: null,
        model_name: 'claude-sonnet',
        cost: 0,
        messages: [],
        dialogs: [
          {
            id: 'dlg-restart-1',
            method: 'confirm',
            title: 'Allow bash?',
            message: 'Check DB schema\n{"command":"psql -c \\\\dt"}\n\nApprove this call only.',
          },
        ],
        revision: 2,
      });
      await waitFor(() => slackApi.posted.some((m) => Array.isArray(m.blocks)));
      const dialogMsg = slackApi.posted.find((m) => Array.isArray(m.blocks))!;
      const allowBtn = (dialogMsg.blocks![1].elements as Record<string, unknown>[])[0];

      // Simulate `pui-hub` process restart: close old bridge (empty in-memory maps), create fresh SlackBridge on same SQLite store!
      hub.slackBridge!.close();
      const restartedBridge = new SlackBridge({
        config,
        store: hub.store,
        sandboxes: hub.sandboxes,
        slack: slackApi,
        botUserId: 'U_BOT',
        botTeamId: 'T_TEAM',
      });

      try {
        await restartedBridge.handleInteractive({
          type: 'block_actions',
          user: { id: 'U_ALICE' },
          channel: { id: 'D_ALICE' },
          actions: [{ value: allowBtn.value }],
        });
        assert.equal(aliceDaemon.dialogAnswers.length, 1);
        assert.deepEqual(aliceDaemon.dialogAnswers[0], {
          dialog_id: 'dlg-restart-1',
          response: { confirmed: true },
        });

        // Freshly re-attached watcher should receive the final reply after restart!
        await waitFor(() => Array.from(aliceDaemon.clients).some((c) => c.subscribedPath === sessionPath));
        aliceDaemon.busy = false;
        aliceDaemon.emitSessionUpdate(sessionPath, {
          path: sessionPath,
          busy: false,
          error: null,
          model_name: 'claude-sonnet',
          cost: 0.01,
          messages: [{ role: 'assistant', text: 'Schema looks healthy after restart!', tools: [] }],
          dialogs: [],
          revision: 3,
        });
        await waitFor(() => slackApi.posted.some((m) => m.text.includes('Schema looks healthy after restart!')));
      } finally {
        restartedBridge.close();
      }
    } finally {
      await hub.close();
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it('spawns a real pui-daemon via ProcessSandboxDriver and proxies /v1/info per developer', async () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pui-hub-proc-'));
    const config = loadHubConfig({
      PUI_HUB_DATA_DIR: tmp,
      PUI_HUB_DRIVER: 'process',
      PUI_HUB_WAKE_TIMEOUT_SEC: '15',
    });
    const hub = new PuiHubServer({ config, disableSocketMode: true, onLog: () => {} });
    const addr = await hub.listen('127.0.0.1', 0);

    try {
      const { plainToken } = hub.store.provisionDeveloper({
        slackTeamId: 'T_PROC',
        slackUserId: 'U_DEV1',
        displayName: 'Real Proc Dev',
      });
      const res = await fetch(`http://127.0.0.1:${addr.port}/v1/info`, {
        headers: { Authorization: `Bearer ${plainToken}` },
      });
      assert.equal(res.status, 200);
      const info = (await res.json()) as { host_name: string; protocol_version: number };
      assert.equal(info.protocol_version, 1);
      assert.ok(info.host_name.includes('Real Proc Dev'));
    } finally {
      await hub.close();
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it('connects SlackSocketModeClient, ACKs slash_commands with payload, and ACKs events_api', async () => {
    const receivedAcks: Record<string, unknown>[] = [];
    const seenEvents: Record<string, unknown>[] = [];
    const socketRef: { current: WsClient | null } = { current: null };

    const mockSlackServer = http.createServer((req, res) => {
      if (req.method === 'POST' && req.url === '/apps.connections.open') {
        const port = (mockSlackServer.address() as { port: number }).port;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true, url: `ws://127.0.0.1:${port}/link` }));
        return;
      }
      res.writeHead(404);
      res.end();
    });
    mockSlackServer.on('upgrade', (req, socket, head) => {
      socketRef.current = acceptWebSocket(
        req,
        socket,
        head,
        (_c, msg) => receivedAcks.push(msg),
        () => {},
      );
    });
    await new Promise<void>((r) => mockSlackServer.listen(0, '127.0.0.1', r));
    const port = (mockSlackServer.address() as { port: number }).port;

    const client = new SlackSocketModeClient(
      'xapp-test-token',
      {
        onEvent: async (p) => {
          seenEvents.push(p);
        },
        onSlashCommand: async (p) => ({ response_type: 'ephemeral', text: `echo:${String(p.text)}` }),
        onInteractive: async () => {},
      },
      `http://127.0.0.1:${port}`,
    );

    try {
      await client.start();
      await waitFor(() => socketRef.current !== null);
      socketRef.current!.sendJson({
        envelope_id: 'env-cmd-1',
        type: 'slash_commands',
        payload: { text: 'status' },
      });
      socketRef.current!.sendJson({
        envelope_id: 'env-evt-2',
        type: 'events_api',
        payload: { event: { type: 'app_mention' } },
      });

      await waitFor(() => receivedAcks.length >= 2 && seenEvents.length >= 1);
      const cmdAck = receivedAcks.find((a) => a.envelope_id === 'env-cmd-1');
      assert.deepEqual(cmdAck, {
        envelope_id: 'env-cmd-1',
        payload: { response_type: 'ephemeral', text: 'echo:status' },
      });
      const evtAck = receivedAcks.find((a) => a.envelope_id === 'env-evt-2');
      assert.deepEqual(evtAck, { envelope_id: 'env-evt-2' });
    } finally {
      client.stop();
      socketRef.current?.close();
      await new Promise<void>((r) => mockSlackServer.close(() => r()));
    }
  });
});
