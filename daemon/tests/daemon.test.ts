import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { isAllowedCloudWorktreeGitAction } from '../../scripts/permissions.ts';
import {
  applyWorktreePatch,
  createCloudWorktree,
  discardCloudWorktree,
  inferRepoDirName,
  makeCloudBranchName,
  validateGitCloneUrl,
} from '../src/admin.ts';
import { buildPairingUri, isTailscaleIpv4, type DaemonConfig } from '../src/config.ts';
import { LiveAgent } from '../src/agent.ts';
import { PuiDaemonServer } from '../src/server.ts';
import { createEmptySessionFile, importSessionFile, parseHandoff } from '../src/sessions.ts';
import { encodeWsText, parseWsFrames } from '../src/ws.ts';

describe('pui-daemon v1 remote server', () => {
  it('validates Tailscale CGNAT IPs and builds pairing URIs', () => {
    assert.equal(isTailscaleIpv4('100.84.93.31'), true);
    assert.equal(isTailscaleIpv4('100.64.0.1'), true);
    assert.equal(isTailscaleIpv4('100.128.0.1'), false);
    assert.equal(isTailscaleIpv4('192.168.1.5'), false);

    const uri = buildPairingUri('100.84.93.31', 4817, 'tok123', 'pui-cloud', false);
    assert.ok(uri.startsWith('pui://pair?'));
    assert.ok(uri.includes('host=100.84.93.31'));
    assert.ok(uri.includes('token=tok123'));
  });

  it('roundtrips RFC 6455 text frames', () => {
    const frame = encodeWsText('{"type":"hello"}');
    const parsed = parseWsFrames(frame);
    assert.equal(parsed.messages.length, 1);
    assert.equal(parsed.messages[0].opcode, 0x1);
    assert.equal(parsed.messages[0].payload.toString('utf8'), '{"type":"hello"}');
  });

  it('enforces auth, lists sessions, enforces workspace jail, and forks sessions', async () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pui-daemon-test-'));
    const wsDir = path.join(tmp, 'workspaces');
    const proj = path.join(wsDir, 'demo-app');
    const daemonHome = path.join(tmp, 'daemon-home');
    const piDir = path.join(tmp, 'pi-agent');
    const skillsDir = path.join(tmp, 'skills');
    fs.mkdirSync(proj, { recursive: true });
    fs.mkdirSync(daemonHome, { recursive: true });
    fs.writeFileSync(path.join(proj, 'README.md'), '# Demo App\nHello cloud\n');
    const secretOutside = path.join(tmp, 'secret.txt');
    fs.writeFileSync(secretOutside, 'top-secret');

    process.env.PUI_DAEMON_HOME = daemonHome;
    process.env.PI_CODING_AGENT_DIR = piDir;
    process.env.PUI_DAEMON_SKILLS_DIR = skillsDir;
    process.env.PUI_DAEMON_HOME_DIR = tmp;

    const sessionPath = createEmptySessionFile(proj, {
      platform: 'android',
      device: 'Pixel',
      client: 'pui-mobile',
    });

    const config: DaemonConfig = {
      host_name: 'test-cloud',
      port: 0,
      bind_mode: 'localhost',
      token: 'secret-token-xyz',
      use_tls_in_qr: false,
      workspaces_dir: wsDir,
      extra_projects: [],
    };
    const srv = new PuiDaemonServer(config, '100.84.93.31');
    const addr = await srv.listen('127.0.0.1', 0);
    const base = `http://127.0.0.1:${addr.port}`;
    const authHeaders = { Authorization: `Bearer ${config.token}` };

    try {
      // Unauthenticated health works; info requires bearer token.
      const health = await fetch(`${base}/v1/health`);
      assert.equal(health.status, 200);
      const unauthInfo = await fetch(`${base}/v1/info`);
      assert.equal(unauthInfo.status, 401);

      const infoRes = await fetch(`${base}/v1/info`, { headers: authHeaders });
      assert.equal(infoRes.status, 200);
      const info = (await infoRes.json()) as { host_name: string; projects: string[] };
      assert.equal(info.host_name, 'test-cloud');
      assert.ok(info.projects.some((p) => p.endsWith('demo-app')));

      // Sessions list includes created session; rename & pin work.
      const sessRes = await fetch(`${base}/v1/sessions`, { headers: authHeaders });
      const sessJson = (await sessRes.json()) as { sessions: { path: string; pinned: boolean }[] };
      assert.equal(sessJson.sessions.length, 1);
      assert.equal(sessJson.sessions[0].path, sessionPath);

      await fetch(`${base}/v1/sessions/pin`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ path: sessionPath, pinned: true }),
      });
      await fetch(`${base}/v1/sessions/rename`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ path: sessionPath, title: 'Cloud Sprint' }),
      });
      const sessAfter = (await (
        await fetch(`${base}/v1/sessions`, { headers: authHeaders })
      ).json()) as { sessions: { title: string; pinned: boolean }[] };
      assert.equal(sessAfter.sessions[0].title, 'Cloud Sprint');
      assert.equal(sessAfter.sessions[0].pinned, true);

      // Workspace file read works; path traversal outside workspace is blocked.
      const readme = await fetch(
        `${base}/v1/files/content?cwd=${encodeURIComponent(proj)}&path=README.md`,
        { headers: authHeaders },
      );
      assert.equal(readme.status, 200);
      const readmeJson = (await readme.json()) as { content: string };
      assert.ok(readmeJson.content.includes('Hello cloud'));

      const escapeRes = await fetch(
        `${base}/v1/files/content?cwd=${encodeURIComponent(proj)}&path=${encodeURIComponent('../../secret.txt')}`,
        { headers: authHeaders },
      );
      assert.equal(escapeRes.status, 404);

      // Admin status + auth sync + git URL validation work cleanly.
      const st0 = (await (
        await fetch(`${base}/v1/admin/status`, { headers: authHeaders })
      ).json()) as { has_pi_auth: boolean; projects: string[] };
      assert.equal(st0.has_pi_auth, false);

      const syncRes = await fetch(`${base}/v1/admin/sync-auth`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ auth: { anthropic: { type: 'api_key', key: 'sk-test' } } }),
      });
      assert.equal(syncRes.status, 200);
      const st1 = (await (
        await fetch(`${base}/v1/admin/status`, { headers: authHeaders })
      ).json()) as { has_pi_auth: boolean; pi_auth_providers: string[] };
      assert.equal(st1.has_pi_auth, true);
      assert.deepEqual(st1.pi_auth_providers, ['anthropic']);

      // Sync selective MCPs and skills safely (path traversal ignored).
      const mcpRes = await fetch(`${base}/v1/admin/sync-mcps`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ mcpServers: { linear: { command: 'npx', args: ['-y', 'linear-mcp'] } } }),
      });
      assert.equal(mcpRes.status, 200);

      const skillRes = await fetch(`${base}/v1/admin/sync-skills`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          skills: [
            {
              name: 'deploy',
              files: [
                { path: 'SKILL.md', content: '# Deploy\n' },
                { path: '../evil.txt', content: 'blocked' },
              ],
            },
          ],
        }),
      });
      assert.equal(skillRes.status, 200);
      assert.equal(fs.existsSync(path.join(skillsDir, 'deploy', 'SKILL.md')), true);
      assert.equal(fs.existsSync(path.join(skillsDir, 'evil.txt')), false);

      const st2Res = await fetch(`${base}/v1/admin/status`, { headers: authHeaders });
      assert.ok(Number(st2Res.headers.get('content-length')) > 0);
      const st2 = (await st2Res.json()) as {
        skills: string[];
        mcp_servers: string[];
        service_creds: string[];
      };
      assert.deepEqual(st2.skills, ['deploy']);
      assert.deepEqual(st2.mcp_servers, ['linear']);
      assert.deepEqual(st2.service_creds, []);

      // Sync opt-in service credentials (allowlisted only; unknown IDs ignored).
      const svcRes = await fetch(`${base}/v1/admin/sync-service-creds`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          credentials: [
            { id: 'railway', content: '{"user":{"token":"rw-test"}}\n' },
            { id: '../../etc/passwd', content: 'blocked' },
          ],
        }),
      });
      assert.equal(svcRes.status, 200);
      const st3 = (await (
        await fetch(`${base}/v1/admin/status`, { headers: authHeaders })
      ).json()) as { service_creds: string[] };
      assert.deepEqual(st3.service_creds, ['railway']);
      assert.equal(fs.existsSync(path.join(tmp, '.railway', 'config.json')), true);

      // Copy existing SSH keypair via /v1/admin/git-setup (rejects malformed key, accepts valid PEM).
      process.env.PUI_DAEMON_SSH_DIR = path.join(tmp, '.ssh-test');
      const badKeyRes = await fetch(`${base}/v1/admin/git-setup`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ private_key: 'not-a-key' }),
      });
      assert.equal(badKeyRes.status, 400);

      const copyKeyRes = await fetch(`${base}/v1/admin/git-setup`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          private_key: '-----BEGIN OPENSSH PRIVATE KEY-----\ntest\n-----END OPENSSH PRIVATE KEY-----\n',
          public_key: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey mac-key',
        }),
      });
      assert.equal(copyKeyRes.status, 200);
      const copyKeyJson = (await copyKeyRes.json()) as { mode: string; public_key: string };
      assert.equal(copyKeyJson.mode, 'copied');
      assert.ok(copyKeyJson.public_key.includes('mac-key'));

      // Verify toggling off removes service creds, skills, and git key cleanly.
      const rmSvc = await fetch(`${base}/v1/admin/sync-service-creds`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ credentials: [], remove: ['railway'] }),
      });
      assert.equal(rmSvc.status, 200);
      assert.equal(fs.existsSync(path.join(tmp, '.railway', 'config.json')), false);

      const rmSkill = await fetch(`${base}/v1/admin/sync-skills`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ skills: [], remove: ['deploy'] }),
      });
      assert.equal(rmSkill.status, 200);
      assert.equal(fs.existsSync(path.join(skillsDir, 'deploy')), false);

      const rmGit = await fetch(`${base}/v1/admin/git-setup`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({ remove: true }),
      });
      assert.equal(rmGit.status, 200);

      // Sync project catalog and confirm /v1/info & /v1/admin/status advertise it cleanly.
      const projSync = await fetch(`${base}/v1/admin/sync-projects`, {
        method: 'POST',
        headers: { ...authHeaders, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          projects: [
            { name: 'pui', git_remote: 'git@github.com:RebliNk17/pui.git' },
            { name: 'demo-app', git_remote: 'RebliNk17/demo-app' },
          ],
        }),
      });
      assert.equal(projSync.status, 200);
      const infoJson = (await (
        await fetch(`${base}/v1/info`, { headers: authHeaders })
      ).json()) as { catalog_projects: { name: string; git_remote: string; cloned: boolean }[] };
      assert.equal(infoJson.catalog_projects.length, 2);
      const demoCat = infoJson.catalog_projects.find((p) => p.name === 'demo-app');
      assert.ok(demoCat);
      assert.equal(demoCat.cloned, true);
      assert.equal(demoCat.git_remote, 'git@github.com:RebliNk17/demo-app.git');

      // GET /v1/repos returns cloned workspaces first + searchable org/repo list.
      const reposRes = (await (
        await fetch(`${base}/v1/repos?q=pui`, { headers: authHeaders })
      ).json()) as { repos: { full_name: string; cloned: boolean }[] };
      assert.ok(reposRes.repos.some((r) => r.full_name === 'RebliNk17/pui'));

      assert.equal(
        validateGitCloneUrl('git@github.com:RebliNk17/pui.git'),
        'git@github.com:RebliNk17/pui.git',
      );
      assert.equal(
        validateGitCloneUrl('RebliNk17/pui'),
        'git@github.com:RebliNk17/pui.git',
      );
      assert.equal(inferRepoDirName('https://github.com/RebliNk17/pui.git'), 'pui');
      assert.throws(() => validateGitCloneUrl('--upload-pack=evil'));
      assert.throws(() => validateGitCloneUrl('file:///etc/passwd'));

      // Cloud branch naming + isolated Git worktree creation + Auto-mode Git/PR allowlist.
      const br = makeCloudBranchName('Add Dark Mode Toggle!');
      assert.match(br, /^pui_agent\/add-dark-mode-toggle-[a-f0-9]{6}$/);

      // Initialize a real temporary Git repo and verify worktree & branch match exactly.
      execFileSync('git', ['init', '-b', 'main'], { cwd: proj, stdio: 'ignore' });
      execFileSync('git', ['config', 'user.email', 'test@example.com'], { cwd: proj, stdio: 'ignore' });
      execFileSync('git', ['config', 'user.name', 'Test User'], { cwd: proj, stdio: 'ignore' });
      execFileSync('git', ['add', '.'], { cwd: proj, stdio: 'ignore' });
      execFileSync('git', ['commit', '-m', 'init'], { cwd: proj, stdio: 'ignore' });

      const wt = createCloudWorktree(config, proj, 'Fix Login Bug');
      assert.ok(wt.branch);
      assert.match(wt.branch, /^pui_agent\/fix-login-bug-[a-f0-9]{6}$/);
      assert.equal(wt.baseBranch, 'main');
      assert.ok(wt.cwd.endsWith(path.join('.worktrees', 'demo-app', wt.branch)));
      assert.equal(fs.existsSync(path.join(wt.cwd, 'README.md')), true);

      // Auto-mode cloud worktree Git & PR permissions: allow safe branch actions, block dangerous ones.
      assert.equal(isAllowedCloudWorktreeGitAction('git add -A', wt.branch), true);
      assert.equal(isAllowedCloudWorktreeGitAction('git commit -m "feat: fix login"', wt.branch), true);
      assert.equal(isAllowedCloudWorktreeGitAction(`git push -u origin ${wt.branch}`, wt.branch), true);
      assert.equal(isAllowedCloudWorktreeGitAction(`git push origin HEAD:${wt.branch}`, wt.branch), true);
      assert.equal(isAllowedCloudWorktreeGitAction('gh pr create --fill', wt.branch), true);
      assert.equal(
        isAllowedCloudWorktreeGitAction(
          `gh pr create --base master --head ${wt.branch} --title "feat(usage): ring" --body "## Summary\n- Replace \\\`Usage::footer\\\` (amber >= 75%, red >= 90%)\n## Verification\n- 6/6 passed."`,
          wt.branch,
        ),
        true,
      );
      assert.equal(
        isAllowedCloudWorktreeGitAction('git commit -m "feat: line 1\n\n- details with > sign"', wt.branch),
        true,
      );
      assert.equal(isAllowedCloudWorktreeGitAction('gh pr create --title "$(whoami)" --body "x"', wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction('gh pr create --title "`whoami`" --body "x"', wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction('gh pr create --head main --title "x" --body "y"', wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction('git push origin main', wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction(`git push --force origin ${wt.branch}`, wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction(`git push -u origin ${wt.branch} && rm -rf /`, wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction('gh pr merge 1', wt.branch), false);
      assert.equal(isAllowedCloudWorktreeGitAction('git push -u origin main', 'main'), false);
    } finally {
      await srv.close();
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it('continues a handed-off conversation from the exact commit with its uncommitted changes', () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pui-daemon-handoff-'));
    const previous = process.env.PI_CODING_AGENT_DIR;
    process.env.PI_CODING_AGENT_DIR = path.join(tmp, 'pi-agent');
    try {
      const ws = path.join(tmp, 'workspaces');
      const repo = path.join(ws, 'app');
      fs.mkdirSync(repo, { recursive: true });
      const git = (...args: string[]) =>
        execFileSync('git', args, { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
      git('init', '-b', 'main');
      git('config', 'user.email', 'test@example.com');
      git('config', 'user.name', 'Test User');
      fs.writeFileSync(path.join(repo, 'a.txt'), 'one\n');
      git('add', '.');
      git('commit', '-m', 'first');
      const first = git('rev-parse', 'HEAD').trim();
      fs.writeFileSync(path.join(repo, 'a.txt'), 'two\n');
      git('commit', '-am', 'second');

      const config = { workspaces_dir: ws } as DaemonConfig;
      const wt = createCloudWorktree(config, repo, 'Move me', first);
      assert.equal(fs.readFileSync(path.join(wt.cwd, 'a.txt'), 'utf8'), 'one\n');
      applyWorktreePatch(
        wt.cwd,
        'diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+local\n' +
          'diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hi\n',
      );
      assert.equal(fs.readFileSync(path.join(wt.cwd, 'a.txt'), 'utf8'), 'local\n');
      assert.equal(fs.readFileSync(path.join(wt.cwd, 'new.txt'), 'utf8'), 'hi\n');
      assert.throws(() => applyWorktreePatch(wt.cwd, 'not a patch\n'), /could not be applied/);

      const transcript = [
        { type: 'session', version: 3, id: 'local', cwd: '/Users/me/app', parentSession: '/Users/me/x.jsonl' },
        { type: 'message', id: 'm1', parentId: null, message: { role: 'user', content: 'hello' } },
        { type: 'message', id: 'm2', parentId: 'm1', message: { role: 'assistant', content: [] } },
      ]
        .map((entry) => JSON.stringify(entry))
        .join('\n');
      const handoff = parseHandoff({
        transcript_jsonl: transcript,
        base_commit: first,
        source_cwd: '/Users/me/app',
      });
      assert.ok(handoff);
      const file = importSessionFile(wt.cwd, { platform: 'macos' }, handoff);
      const entries = fs
        .readFileSync(file, 'utf8')
        .trim()
        .split('\n')
        .map((line) => JSON.parse(line));
      assert.equal(entries[0].cwd, wt.cwd);
      assert.notEqual(entries[0].id, 'local');
      assert.equal(entries[0].parentSession, undefined);
      // Following parentId from the last entry must reach the first message.
      const byId = new Map(entries.slice(1).map((e) => [e.id, e]));
      const chain: string[] = [];
      for (let e = entries.at(-1); e; e = byId.get(e.parentId)) chain.unshift(e.id);
      assert.deepEqual(chain.slice(0, 2), ['m1', 'm2']);
      assert.equal(chain.length, 4);
      assert.match(entries.at(-1).content, /\/Users\/me\/app/);

      discardCloudWorktree(wt);
      assert.equal(fs.existsSync(wt.cwd), false);
      assert.equal(git('branch', '--list', wt.branch!).trim(), '');
      assert.throws(() => createCloudWorktree(config, repo, 'x', 'f'.repeat(40)), /Push it/);
      assert.equal(parseHandoff(undefined), null);
      assert.throws(() => parseHandoff({ transcript_jsonl: transcript, base_commit: '--help' }), /base_commit/);
      assert.throws(
        () => importSessionFile(wt.cwd, { platform: 'macos' }, { ...handoff, transcript_jsonl: '{}' }),
        /session header/,
      );
    } finally {
      if (previous === undefined) delete process.env.PI_CODING_AGENT_DIR;
      else process.env.PI_CODING_AGENT_DIR = previous;
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it('preserves historical last-event modified_ms for idle live cloud sessions instead of pinning them to now', () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pui-daemon-activity-'));
    try {
      const oldMs = Date.now() - 3 * 3600 * 1000;
      const oldDate = new Date(oldMs);
      const sessionFile = path.join(tmp, 'old-cloud-session.jsonl');
      fs.writeFileSync(
        sessionFile,
        [
          JSON.stringify({ type: 'session', version: 3, id: 'old-1', timestamp: oldDate.toISOString(), cwd: tmp }),
          JSON.stringify({
            type: 'message',
            id: 'm1',
            timestamp: oldDate.toISOString(),
            message: { role: 'user', content: [{ type: 'text', text: 'Earlier cloud prompt' }], timestamp: oldMs },
          }),
        ].join('\n') + '\n',
      );
      fs.utimesSync(sessionFile, oldDate, oldDate);

      const agent = new LiveAgent(
        sessionFile,
        tmp,
        'Earlier cloud prompt',
        { platform: 'android', device: 'Phone', created_at: oldMs },
        'auto',
        () => {},
        () => {},
      );
      // Hydrating an idle cloud agent must keep its historical last-event timestamp,
      // not jump to Date.now() and pin it at the top of the session list.
      assert.ok(
        Math.abs(agent.lastActivityMs - oldMs) < 2000,
        `expected lastActivityMs (~${oldMs}) to stay near historical timestamp, got ${agent.lastActivityMs}`,
      );
      assert.ok(Date.now() - agent.lastActivityMs > 2 * 3600 * 1000);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
