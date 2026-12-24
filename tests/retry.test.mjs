import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
import { installRetry, withoutRetries } from '../scripts/retry.ts';

const user = { role: 'user', content: 'hi' };
const error = { role: 'assistant', stopReason: 'error', content: [] };
const answer = { role: 'assistant', stopReason: 'stop', content: [] };
const mark = { role: 'custom', customType: 'pui-retry', content: 'Continue' };
const system = { role: 'system', content: 'patch' };

test('requests omit the marker and the failure it replaces, now and later', () => {
  assert.equal(withoutRetries([user, error]), undefined, 'other chats are untouched');
  assert.deepEqual(withoutRetries([user, error, mark]), [user]);
  assert.deepEqual(withoutRetries([user, error, mark, error, mark]), [user]);
  assert.deepEqual(withoutRetries([user, error, system, mark]), [user, system]);
  assert.deepEqual(withoutRetries([user, error, mark, answer, user]), [user, answer, user]);
  const tool = { role: 'toolResult', content: 'done' };
  assert.deepEqual(withoutRetries([user, answer, tool, error, mark]), [user, answer, tool], 'completed work is kept');
  assert.deepEqual(withoutRetries([user, answer, mark]), [user, answer, mark], 'a request never ends on an answer');
});

test('retry does nothing while running or when the last response did not fail', () => {
  const sent = [], notes = [];
  let command;
  installRetry({ registerCommand: (_n, c) => { command = c; }, on() {}, sendMessage: m => sent.push(m) });
  const run = (idle, ...messages) => command.handler('', {
    isIdle: () => idle, ui: { notify: m => notes.push(m) },
    sessionManager: { getBranch: () => messages.map(message => ({ type: 'message', message })) },
  });
  run(false, user, error);
  run(true, user, error, user);
  run(true, user, answer);
  assert.equal(sent.length, 0);
  assert.equal(notes.length, 2);
  run(true, user, error);
  assert.equal(sent.length, 1);
  assert.equal(sent[0].display, false);
});

test('real Pi sends the identical request again and adds no user message', async t => {
  const sdk = process.env.PUI_PI_SDK;
  if (!sdk) return t.skip('PUI_PI_SDK is not set');
  const dir = await mkdtemp(join(tmpdir(), 'pui-retry-'));
  const bodies = [];
  const server = createServer(async (req, res) => {
    let body = ''; for await (const chunk of req) body += chunk;
    bodies.push(JSON.parse(body));
    if (bodies.length <= 2) { res.writeHead(400, { 'content-type': 'application/json' }); return res.end('{"error":{"message":"fixture failure"}}'); }
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    const chunk = (delta, finish_reason = null) => res.write(`data: ${JSON.stringify({ id: 'x', object: 'chat.completion.chunk', created: 1, model: 'm', choices: [{ index: 0, delta, finish_reason }] })}\n\n`);
    chunk({ role: 'assistant', content: 'Recovered' }); chunk({}, 'stop');
    res.end('data: [DONE]\n\n');
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  let child;
  try {
    await mkdir(join(dir, 'agent'));
    await writeFile(join(dir, 'agent/models.json'), JSON.stringify({ providers: { local: { baseUrl: `http://127.0.0.1:${server.address().port}/v1`, api: 'openai-completions', apiKey: 'x', models: [{ id: 'm' }] } } }));
    await writeFile(join(dir, 'ext.ts'), `import { installRetry } from ${JSON.stringify(new URL('../scripts/retry.ts', import.meta.url).pathname)};\nexport default pi => installRetry(pi);`);
    const env = { PATH: process.env.PATH, HOME: dir, PI_CODING_AGENT_DIR: join(dir, 'agent') };
    child = spawn(process.execPath, [new URL('./cli.js', pathToFileURL(sdk)).pathname, '--mode', 'rpc', '--no-extensions', '--no-skills', '--no-prompt-templates', '--no-themes', '--extension', join(dir, 'ext.ts'), '--session-dir', join(dir, 'sessions'), '--provider', 'local', '--model', 'm'], { cwd: dir, env, stdio: ['pipe', 'pipe', 'pipe'] });
    child.stderr.resume();
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    const send = r => child.stdin.write(JSON.stringify(r) + '\n');
    const until = async done => {
      const timer = setTimeout(() => child.kill(), 60000);
      try { for (;;) { const n = await lines.next(); assert.ok(!n.done, 'Pi exited'); const r = JSON.parse(n.value); if (done(r)) return r; } } finally { clearTimeout(timer); }
    };
    const settled = r => r.type === 'agent_settled';
    send({ type: 'get_commands', id: 'c' });
    const listed = await until(r => r.id === 'c');
    assert.ok(listed.data.commands.some(c => c.name === 'pui-retry'), 'Pui detects support from this list');
    send({ type: 'prompt', id: '1', message: 'alteryamvp pr merged' }); await until(settled);
    send({ type: 'prompt', id: '2', message: '/pui-retry' }); await until(settled);
    send({ type: 'prompt', id: '3', message: '/pui-retry' }); await until(settled);
    assert.equal(bodies.length, 3);
    assert.deepEqual(bodies[1], bodies[0], 'first retry');
    assert.deepEqual(bodies[2], bodies[0], 'second retry');
    send({ type: 'get_messages', id: 'm' });
    const { messages } = (await until(r => r.id === 'm')).data;
    assert.equal(messages.filter(m => m.role === 'user').length, 1);
    assert.equal(messages.at(-1).content[0].text, 'Recovered');
    send({ type: 'prompt', id: '4', message: 'next' }); await until(settled);
    assert.deepEqual(bodies[3].messages.slice(0, bodies[0].messages.length), bodies[0].messages, 'later requests keep the same prefix');
    assert.doesNotMatch(JSON.stringify(bodies[3]), /previous request/);
  } finally {
    server.close(); server.closeAllConnections();
    if (child && child.exitCode === null) { child.kill(); await once(child, 'exit'); }
    await rm(dir, { recursive: true, force: true });
  }
});

test('the bundle ships the retry adapter', async () => {
  for (const f of ['bundle-macos.sh', 'smoke-runtime-macos.py']) assert.match(await readFile(new URL(`../scripts/${f}`, import.meta.url), 'utf8'), /retry\.ts/);
});
