import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { HubStore, hashBearerToken, slugifyDeveloper } from '../src/store.ts';

describe('HubStore (SQLite)', () => {
  it('provisions developers, authenticates via hashed tokens, and rotates tokens cleanly', () => {
    const store = new HubStore(':memory:');
    try {
      const first = store.provisionDeveloper({
        slackTeamId: 'T1',
        slackUserId: 'U_ALICE',
        displayName: 'Alice Cohen',
        email: 'alice@example.com',
      });
      assert.equal(first.created, true);
      assert.ok(first.plainToken && first.plainToken.length >= 32);
      assert.equal(first.developer.token_hash, hashBearerToken(first.plainToken));
      assert.ok(first.developer.slug.startsWith('alice-cohen-'));

      // Lookup by raw token works; wrong token returns null.
      assert.equal(store.getDeveloperByToken(first.plainToken)?.id, first.developer.id);
      assert.equal(store.getDeveloperByToken('wrong-token'), null);

      // Rotating invalidates the old token and activates the new one.
      const rotated = store.provisionDeveloper({
        slackTeamId: 'T1',
        slackUserId: 'U_ALICE',
        displayName: 'Alice C.',
        rotateToken: true,
      });
      assert.equal(rotated.created, false);
      assert.ok(rotated.plainToken && rotated.plainToken !== first.plainToken);
      assert.equal(store.getDeveloperByToken(first.plainToken), null);
      assert.equal(store.getDeveloperByToken(rotated.plainToken)?.id, first.developer.id);
      assert.equal(rotated.developer.email, 'alice@example.com');
    } finally {
      store.close();
    }
  });

  it('produces valid DNS-1123 slugs for arbitrary Slack display names', () => {
    const slug = slugifyDeveloper('U08ABCD1234', 'Shai (DevOps / Platform)!!');
    assert.match(slug, /^[a-z0-9][a-z0-9-]*[a-z0-9]$/);
    assert.ok(slug.length <= 40);
  });

  it('persists Slack thread mappings, channel bindings, dialog records, and dedup keys', () => {
    const store = new HubStore(':memory:');
    try {
      const { developer } = store.provisionDeveloper({
        slackTeamId: 'T1',
        slackUserId: 'U1',
        displayName: 'Dev One',
      });

      const binding = store.upsertChannelBinding({
        teamId: 'T1',
        channelId: 'C_ENG',
        repo: 'org/payments',
        permissionMode: 'plan',
        updatedBy: 'U1',
      });
      assert.equal(binding.repo, 'org/payments');
      assert.equal(binding.permission_mode, 'plan');

      const thread = store.upsertThread({
        teamId: 'T1',
        channelId: 'C_ENG',
        threadTs: '1700000000.000100',
        developerId: developer.id,
        sessionPath: '/home/pui/.pi/agent/sessions/s1.jsonl',
        repo: 'org/payments',
        statusMsgTs: '1700000000.000200',
      });
      assert.equal(thread.session_path, '/home/pui/.pi/agent/sessions/s1.jsonl');
      assert.equal(
        store.getThreadBySession(developer.id, thread.session_path)?.thread_ts,
        '1700000000.000100',
      );

      store.recordDialogMessage({
        dialogId: 'dlg-1',
        teamId: 'T1',
        channelId: 'C_ENG',
        threadTs: '1700000000.000100',
        messageTs: '1700000000.000300',
        developerId: developer.id,
        sessionPath: thread.session_path,
        kind: 'approval',
      });
      assert.equal(store.listOpenDialogsForSession(developer.id, thread.session_path).length, 1);
      store.markDialogResolved('dlg-1');
      assert.equal(store.listOpenDialogsForSession(developer.id, thread.session_path).length, 0);

      assert.equal(store.claimEvent('msg:T1:C_ENG:1.0'), true);
      assert.equal(store.claimEvent('msg:T1:C_ENG:1.0'), false);
    } finally {
      store.close();
    }
  });
});
