import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';

export interface DeveloperRecord {
  id: string;
  slug: string;
  slack_user_id: string;
  slack_team_id: string;
  display_name: string;
  email: string | null;
  token_hash: string;
  internal_token: string;
  default_repo: string | null;
  default_permission_mode: string | null;
  created_at: number;
  last_active_at: number;
}

export interface SlackThreadRecord {
  team_id: string;
  channel_id: string;
  thread_ts: string;
  developer_id: string;
  session_path: string;
  repo: string | null;
  status_msg_ts: string | null;
  last_posted_msg_count: number;
  last_posted_text_hash: string | null;
  created_at: number;
  updated_at: number;
}

export interface ChannelBindingRecord {
  team_id: string;
  channel_id: string;
  repo: string | null;
  permission_mode: string | null;
  updated_by: string | null;
  updated_at: number;
}

export interface DialogMessageRecord {
  dialog_id: string;
  team_id: string;
  channel_id: string;
  thread_ts: string;
  message_ts: string;
  developer_id: string;
  session_path: string;
  kind: string;
  payload_json: string | null;
  state_json: string | null;
  resolved: number;
  created_at: number;
}

export function hashBearerToken(token: string): string {
  return crypto.createHash('sha256').update(token, 'utf8').digest('hex');
}

export function generateSecretToken(bytes = 24): string {
  return crypto.randomBytes(bytes).toString('hex');
}

export function slugifyDeveloper(slackUserId: string, displayName?: string): string {
  const base = (displayName || '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 18);
  const suffix = slackUserId.toLowerCase().replace(/[^a-z0-9]+/g, '').slice(-8) || 'dev';
  const combined = base ? `${base}-${suffix}` : `dev-${suffix}`;
  // Valid DNS-1123 label (<= 40 chars so `pui-dev-<slug>` stays <= 63 chars).
  return combined.slice(0, 40).replace(/-+$/g, '');
}

export class HubStore {
  private readonly db: DatabaseSync;

  constructor(dbPath: string) {
    if (dbPath !== ':memory:') {
      fs.mkdirSync(path.dirname(dbPath), { recursive: true });
    }
    this.db = new DatabaseSync(dbPath);
    this.db.exec('PRAGMA journal_mode = WAL;');
    this.db.exec('PRAGMA foreign_keys = ON;');
    this.migrate();
  }

  close(): void {
    this.db.close();
  }

  private migrate(): void {
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS developers (
        id TEXT PRIMARY KEY,
        slug TEXT NOT NULL UNIQUE,
        slack_user_id TEXT NOT NULL,
        slack_team_id TEXT NOT NULL,
        display_name TEXT NOT NULL,
        email TEXT,
        token_hash TEXT NOT NULL UNIQUE,
        internal_token TEXT NOT NULL,
        default_repo TEXT,
        default_permission_mode TEXT,
        created_at INTEGER NOT NULL,
        last_active_at INTEGER NOT NULL,
        UNIQUE(slack_team_id, slack_user_id)
      );

      CREATE TABLE IF NOT EXISTS slack_threads (
        team_id TEXT NOT NULL,
        channel_id TEXT NOT NULL,
        thread_ts TEXT NOT NULL,
        developer_id TEXT NOT NULL REFERENCES developers(id) ON DELETE CASCADE,
        session_path TEXT NOT NULL,
        repo TEXT,
        status_msg_ts TEXT,
        last_posted_msg_count INTEGER NOT NULL DEFAULT 0,
        last_posted_text_hash TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (team_id, channel_id, thread_ts)
      );

      CREATE INDEX IF NOT EXISTS idx_slack_threads_session
        ON slack_threads (developer_id, session_path);

      CREATE TABLE IF NOT EXISTS channel_bindings (
        team_id TEXT NOT NULL,
        channel_id TEXT NOT NULL,
        repo TEXT,
        permission_mode TEXT,
        updated_by TEXT,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (team_id, channel_id)
      );

      CREATE TABLE IF NOT EXISTS dialog_messages (
        dialog_id TEXT PRIMARY KEY,
        team_id TEXT NOT NULL,
        channel_id TEXT NOT NULL,
        thread_ts TEXT NOT NULL,
        message_ts TEXT NOT NULL,
        developer_id TEXT NOT NULL REFERENCES developers(id) ON DELETE CASCADE,
        session_path TEXT NOT NULL,
        kind TEXT NOT NULL,
        payload_json TEXT,
        state_json TEXT,
        resolved INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
      );

      CREATE TABLE IF NOT EXISTS processed_events (
        event_key TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL
      );
    `);

    // Safe additive migrations for pre-existing hub SQLite databases.
    const cols = this.db
      .prepare('PRAGMA table_info(dialog_messages)')
      .all() as unknown as { name: string }[];
    const colNames = new Set(cols.map((c) => c.name));
    if (!colNames.has('payload_json')) {
      this.db.exec('ALTER TABLE dialog_messages ADD COLUMN payload_json TEXT;');
    }
    if (!colNames.has('state_json')) {
      this.db.exec('ALTER TABLE dialog_messages ADD COLUMN state_json TEXT;');
    }
  }

  // ---- Developers ----

  getDeveloperById(id: string): DeveloperRecord | null {
    const row = this.db.prepare('SELECT * FROM developers WHERE id = ?').get(id);
    return (row as DeveloperRecord | undefined) ?? null;
  }

  getDeveloperBySlack(teamId: string, slackUserId: string): DeveloperRecord | null {
    const row = this.db
      .prepare('SELECT * FROM developers WHERE slack_team_id = ? AND slack_user_id = ?')
      .get(teamId, slackUserId);
    return (row as DeveloperRecord | undefined) ?? null;
  }

  getDeveloperByToken(rawToken: string): DeveloperRecord | null {
    if (!rawToken) return null;
    const hash = hashBearerToken(rawToken);
    const row = this.db.prepare('SELECT * FROM developers WHERE token_hash = ?').get(hash);
    return (row as DeveloperRecord | undefined) ?? null;
  }

  listDevelopers(): DeveloperRecord[] {
    return this.db
      .prepare('SELECT * FROM developers ORDER BY last_active_at DESC')
      .all() as unknown as DeveloperRecord[];
  }

  /**
   * Provisions a new developer or rotates their external bearer token if `rotateToken` is true.
   * Returns `{ developer, plainToken }` where `plainToken` is only returned when newly created or rotated.
   */
  provisionDeveloper(input: {
    slackTeamId: string;
    slackUserId: string;
    displayName: string;
    email?: string | null;
    rotateToken?: boolean;
  }): { developer: DeveloperRecord; plainToken: string | null; created: boolean } {
    const now = Date.now();
    const existing = this.getDeveloperBySlack(input.slackTeamId, input.slackUserId);
    if (existing) {
      let plainToken: string | null = null;
      let tokenHash = existing.token_hash;
      if (input.rotateToken) {
        plainToken = generateSecretToken(24);
        tokenHash = hashBearerToken(plainToken);
      }
      this.db
        .prepare(
          `UPDATE developers
           SET display_name = ?, email = COALESCE(?, email), token_hash = ?, last_active_at = ?
           WHERE id = ?`,
        )
        .run(input.displayName || existing.display_name, input.email ?? null, tokenHash, now, existing.id);
      return {
        developer: this.getDeveloperById(existing.id)!,
        plainToken,
        created: false,
      };
    }

    const id = crypto.randomUUID();
    const plainToken = generateSecretToken(24);
    const tokenHash = hashBearerToken(plainToken);
    const internalToken = generateSecretToken(24);
    let slug = slugifyDeveloper(input.slackUserId, input.displayName);
    const collision = this.db.prepare('SELECT 1 FROM developers WHERE slug = ?').get(slug);
    if (collision) {
      slug = `${slug.slice(0, 33)}-${crypto.randomBytes(3).toString('hex')}`;
    }

    this.db
      .prepare(
        `INSERT INTO developers (
          id, slug, slack_user_id, slack_team_id, display_name, email,
          token_hash, internal_token, default_repo, default_permission_mode,
          created_at, last_active_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?)`,
      )
      .run(
        id,
        slug,
        input.slackUserId,
        input.slackTeamId,
        input.displayName || input.slackUserId,
        input.email ?? null,
        tokenHash,
        internalToken,
        now,
        now,
      );

    return {
      developer: this.getDeveloperById(id)!,
      plainToken,
      created: true,
    };
  }

  touchDeveloper(developerId: string, now = Date.now()): void {
    this.db.prepare('UPDATE developers SET last_active_at = ? WHERE id = ?').run(now, developerId);
  }

  updateDeveloperDefaults(
    developerId: string,
    patch: { default_repo?: string | null; default_permission_mode?: string | null },
  ): void {
    const dev = this.getDeveloperById(developerId);
    if (!dev) return;
    const repo = patch.default_repo !== undefined ? patch.default_repo : dev.default_repo;
    const perm =
      patch.default_permission_mode !== undefined
        ? patch.default_permission_mode
        : dev.default_permission_mode;
    this.db
      .prepare('UPDATE developers SET default_repo = ?, default_permission_mode = ? WHERE id = ?')
      .run(repo, perm, developerId);
  }

  // ---- Slack threads ----

  getThread(teamId: string, channelId: string, threadTs: string): SlackThreadRecord | null {
    const row = this.db
      .prepare('SELECT * FROM slack_threads WHERE team_id = ? AND channel_id = ? AND thread_ts = ?')
      .get(teamId, channelId, threadTs);
    return (row as SlackThreadRecord | undefined) ?? null;
  }

  getThreadBySession(developerId: string, sessionPath: string): SlackThreadRecord | null {
    const row = this.db
      .prepare(
        'SELECT * FROM slack_threads WHERE developer_id = ? AND session_path = ? ORDER BY updated_at DESC LIMIT 1',
      )
      .get(developerId, sessionPath);
    return (row as SlackThreadRecord | undefined) ?? null;
  }

  upsertThread(input: {
    teamId: string;
    channelId: string;
    threadTs: string;
    developerId: string;
    sessionPath: string;
    repo?: string | null;
    statusMsgTs?: string | null;
  }): SlackThreadRecord {
    const now = Date.now();
    this.db
      .prepare(
        `INSERT INTO slack_threads (
          team_id, channel_id, thread_ts, developer_id, session_path, repo, status_msg_ts,
          last_posted_msg_count, last_posted_text_hash, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, NULL, ?, ?)
        ON CONFLICT(team_id, channel_id, thread_ts) DO UPDATE SET
          session_path = excluded.session_path,
          repo = COALESCE(excluded.repo, slack_threads.repo),
          status_msg_ts = COALESCE(excluded.status_msg_ts, slack_threads.status_msg_ts),
          updated_at = excluded.updated_at`,
      )
      .run(
        input.teamId,
        input.channelId,
        input.threadTs,
        input.developerId,
        input.sessionPath,
        input.repo ?? null,
        input.statusMsgTs ?? null,
        now,
        now,
      );
    return this.getThread(input.teamId, input.channelId, input.threadTs)!;
  }

  updateThreadProgress(
    teamId: string,
    channelId: string,
    threadTs: string,
    patch: {
      statusMsgTs?: string | null;
      lastPostedMsgCount?: number;
      lastPostedTextHash?: string | null;
    },
  ): void {
    const existing = this.getThread(teamId, channelId, threadTs);
    if (!existing) return;
    this.db
      .prepare(
        `UPDATE slack_threads
         SET status_msg_ts = ?, last_posted_msg_count = ?, last_posted_text_hash = ?, updated_at = ?
         WHERE team_id = ? AND channel_id = ? AND thread_ts = ?`,
      )
      .run(
        patch.statusMsgTs !== undefined ? patch.statusMsgTs : existing.status_msg_ts,
        patch.lastPostedMsgCount !== undefined
          ? patch.lastPostedMsgCount
          : existing.last_posted_msg_count,
        patch.lastPostedTextHash !== undefined
          ? patch.lastPostedTextHash
          : existing.last_posted_text_hash,
        Date.now(),
        teamId,
        channelId,
        threadTs,
      );
  }

  deleteThread(teamId: string, channelId: string, threadTs: string): void {
    this.db
      .prepare('DELETE FROM slack_threads WHERE team_id = ? AND channel_id = ? AND thread_ts = ?')
      .run(teamId, channelId, threadTs);
  }

  // ---- Channel bindings ----

  getChannelBinding(teamId: string, channelId: string): ChannelBindingRecord | null {
    const row = this.db
      .prepare('SELECT * FROM channel_bindings WHERE team_id = ? AND channel_id = ?')
      .get(teamId, channelId);
    return (row as ChannelBindingRecord | undefined) ?? null;
  }

  upsertChannelBinding(input: {
    teamId: string;
    channelId: string;
    repo?: string | null;
    permissionMode?: string | null;
    updatedBy?: string | null;
  }): ChannelBindingRecord {
    const existing = this.getChannelBinding(input.teamId, input.channelId);
    const repo = input.repo !== undefined ? input.repo : existing?.repo ?? null;
    const perm =
      input.permissionMode !== undefined ? input.permissionMode : existing?.permission_mode ?? null;
    const now = Date.now();
    this.db
      .prepare(
        `INSERT INTO channel_bindings (team_id, channel_id, repo, permission_mode, updated_by, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(team_id, channel_id) DO UPDATE SET
           repo = excluded.repo,
           permission_mode = excluded.permission_mode,
           updated_by = excluded.updated_by,
           updated_at = excluded.updated_at`,
      )
      .run(input.teamId, input.channelId, repo, perm, input.updatedBy ?? null, now);
    return this.getChannelBinding(input.teamId, input.channelId)!;
  }

  // ---- Dialog messages ----

  getDialogMessage(dialogId: string): DialogMessageRecord | null {
    const row = this.db
      .prepare('SELECT * FROM dialog_messages WHERE dialog_id = ?')
      .get(dialogId);
    return (row as DialogMessageRecord | undefined) ?? null;
  }

  listOpenDialogsForSession(developerId: string, sessionPath: string): DialogMessageRecord[] {
    return this.db
      .prepare(
        'SELECT * FROM dialog_messages WHERE developer_id = ? AND session_path = ? AND resolved = 0',
      )
      .all(developerId, sessionPath) as unknown as DialogMessageRecord[];
  }

  recordDialogMessage(input: {
    dialogId: string;
    teamId: string;
    channelId: string;
    threadTs: string;
    messageTs: string;
    developerId: string;
    sessionPath: string;
    kind: string;
    payloadJson?: string | null;
    stateJson?: string | null;
  }): void {
    this.db
      .prepare(
        `INSERT OR REPLACE INTO dialog_messages (
          dialog_id, team_id, channel_id, thread_ts, message_ts, developer_id, session_path, kind,
          payload_json, state_json, resolved, created_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)`,
      )
      .run(
        input.dialogId,
        input.teamId,
        input.channelId,
        input.threadTs,
        input.messageTs,
        input.developerId,
        input.sessionPath,
        input.kind,
        input.payloadJson ?? null,
        input.stateJson ?? null,
        Date.now(),
      );
  }

  updateDialogState(dialogId: string, stateJson: string): void {
    this.db
      .prepare('UPDATE dialog_messages SET state_json = ? WHERE dialog_id = ?')
      .run(stateJson, dialogId);
  }

  markDialogResolved(dialogId: string): void {
    this.db.prepare('UPDATE dialog_messages SET resolved = 1 WHERE dialog_id = ?').run(dialogId);
  }

  // ---- Event deduplication ----

  /** Returns true if this event key is new and has been recorded; false if already seen. */
  claimEvent(eventKey: string, ttlMs = 24 * 60 * 60 * 1000): boolean {
    const now = Date.now();
    this.db.prepare('DELETE FROM processed_events WHERE created_at < ?').run(now - ttlMs);
    const res = this.db
      .prepare('INSERT OR IGNORE INTO processed_events (event_key, created_at) VALUES (?, ?)')
      .run(eventKey, now);
    return Number(res.changes) > 0;
  }
}
