import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  ALWAYS_ALLOW_LABEL,
  buildApprovalBlocks,
  buildApprovalResponse,
  buildQuestionBlocks,
  buildQuestionsResponseValue,
  parseApprovalDialog,
  parseQuestionsDialog,
} from '../src/dialogs.ts';
import {
  markdownToSlackMrkdwn,
  parseInlinePromptDirectives,
  splitSlackMessage,
  summarizeToolActivity,
} from '../src/mrkdwn.ts';

describe('mrkdwn formatting & prompt directives', () => {
  it('converts markdown headings, bold, links, and strike while preserving code blocks', () => {
    const md = [
      '## Summary',
      'Fixed **auth bug** in [PR #42](https://github.com/org/repo/pull/42) and ~~removed~~ kept `**literal**`.',
      '```ts',
      'const x = "**not bold**";',
      '```',
    ].join('\n');
    const out = markdownToSlackMrkdwn(md);
    assert.ok(out.includes('*Summary*'));
    assert.ok(out.includes('*auth bug*'));
    assert.ok(out.includes('<https://github.com/org/repo/pull/42|PR #42>'));
    assert.ok(out.includes('~removed~'));
    assert.ok(out.includes('`**literal**`'));
    assert.ok(out.includes('const x = "**not bold**";'));
  });

  it('splits long messages while keeping code fences balanced across chunks', () => {
    const code = '```\n' + 'const line = 1234567890;\n'.repeat(60) + '```';
    const chunks = splitSlackMessage(code, 300);
    assert.ok(chunks.length >= 3);
    for (const c of chunks) {
      assert.ok(c.length <= 310);
      const fences = c.match(/```/g) ?? [];
      assert.equal(fences.length % 2, 0, `Unbalanced fence in chunk:\n${c}`);
    }
  });

  it('parses inline repo, mode, stop, and reset directives', () => {
    const d1 = parseInlinePromptDirectives('<@U_BOT> repo:org/payments mode:plan check latency', 'U_BOT');
    assert.equal(d1.repoOverride, 'org/payments');
    assert.equal(d1.modeOverride, 'plan');
    assert.equal(d1.prompt, 'check latency');
    assert.equal(d1.isStop, false);

    const d2 = parseInlinePromptDirectives('<@U_BOT> [repo=my-app] [mode=accept-edits] fix tests', 'U_BOT');
    assert.equal(d2.repoOverride, 'my-app');
    assert.equal(d2.modeOverride, 'acceptEdits');
    assert.equal(d2.prompt, 'fix tests');

    assert.equal(parseInlinePromptDirectives('<@U_BOT> stop', 'U_BOT').isStop, true);
    assert.equal(parseInlinePromptDirectives('<@U_BOT> reset', 'U_BOT').isReset, true);
  });

  it('summarizes tool activity concisely', () => {
    const text = summarizeToolActivity([
      { id: '1', name: 'read', args: '', output: '', failed: false, finished: true },
      { id: '2', name: 'read', args: '', output: '', failed: false, finished: true },
      { id: '3', name: 'bash', args: '', output: '', failed: false, finished: true },
      { id: '4', name: 'edit', args: '', output: '', failed: false, finished: true },
    ]);
    assert.equal(text, 'read 2 files · ran 1 command · edited 1 file');
  });
});

describe('Pui dialogs & Slack Block Kit builders', () => {
  it('parses select approvals with Always allow and builds valid Block Kit & responses', () => {
    const parsed = parseApprovalDialog({
      id: 'dlg-42',
      method: 'select',
      title: 'Allow bash?\n\nRun test suite\n{"command":"npm test"}\n\nApprove this exact action.',
      options: ['Allow once', ALWAYS_ALLOW_LABEL, 'Deny'],
    });
    assert.ok(parsed);
    assert.equal(parsed.supportsAlways, true);
    assert.deepEqual(buildApprovalResponse(parsed, 'allow_once'), { value: 'Allow once' });
    assert.deepEqual(buildApprovalResponse(parsed, 'allow_always'), { value: ALWAYS_ALLOW_LABEL });
    assert.deepEqual(buildApprovalResponse(parsed, 'deny'), { value: 'Deny' });

    const blocks = buildApprovalBlocks(parsed, 'U_ALICE');
    assert.equal(blocks.length, 3);
    const actions = blocks[1].elements as Record<string, unknown>[];
    assert.equal(actions.length, 3);
  });

  it('parses pui_ask_questions v1 dialogs and encodes exact answer payloads', () => {
    const req = parseQuestionsDialog({
      id: 'q-99',
      method: 'input',
      title: 'Pui questions',
      placeholder: JSON.stringify({
        version: 1,
        request_id: 'req-abc',
        questions: [
          {
            id: 'env',
            question: 'Target environment?',
            options: [{ label: 'Staging', description: 'Safe default' }, { label: 'Prod' }],
          },
        ],
      }),
    });
    assert.ok(req);
    const blocks = buildQuestionBlocks(req, 0, 'U_ALICE');
    assert.ok(blocks.length >= 3);

    const payload = buildQuestionsResponseValue(req, { env: { selections: ['Staging'] } }, false);
    const decoded = JSON.parse(payload.value) as {
      version: number;
      request_id: string;
      cancelled: boolean;
      answers: { id: string; answer: string; selections: string[]; skipped: boolean }[];
    };
    assert.equal(decoded.version, 1);
    assert.equal(decoded.request_id, 'req-abc');
    assert.equal(decoded.cancelled, false);
    assert.equal(decoded.answers[0].answer, 'Staging');
    assert.equal(decoded.answers[0].skipped, false);
  });
});
