export interface SlackUserInfo {
  id: string;
  name: string;
  real_name: string;
  email: string | null;
}

export interface SlackThreadMessage {
  ts: string;
  user?: string;
  bot_id?: string;
  text: string;
}

export interface SlackFileInfo {
  id?: string;
  name?: string;
  mimetype?: string;
  size?: number;
  url_private_download?: string;
  url_private?: string;
}

export interface SlackApi {
  authTest(): Promise<{ user_id: string; team_id: string; bot_id?: string }>;
  usersInfo(userId: string): Promise<SlackUserInfo>;
  postMessage(input: {
    channel: string;
    thread_ts?: string;
    text: string;
    blocks?: Record<string, unknown>[];
  }): Promise<{ ts: string; channel: string }>;
  updateMessage(input: {
    channel: string;
    ts: string;
    text: string;
    blocks?: Record<string, unknown>[];
  }): Promise<void>;
  postEphemeral(input: {
    channel: string;
    user: string;
    thread_ts?: string;
    text: string;
    blocks?: Record<string, unknown>[];
  }): Promise<void>;
  addReaction(channel: string, timestamp: string, name: string): Promise<void>;
  removeReaction(channel: string, timestamp: string, name: string): Promise<void>;
  getThreadReplies(channel: string, threadTs: string, limit?: number): Promise<SlackThreadMessage[]>;
  downloadFile(file: SlackFileInfo): Promise<{ data_base64: string; mime: string; name: string } | null>;
}

const SUPPORTED_IMAGE_MIMES = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp']);
const MAX_ATTACHMENT_BYTES = 8 * 1024 * 1024;
const USER_CACHE_TTL_MS = 60 * 60 * 1000;

export class SlackWebApiClient implements SlackApi {
  private readonly botToken: string;
  private readonly apiBase: string;
  private readonly userCache = new Map<string, { at: number; info: SlackUserInfo }>();

  constructor(botToken: string, apiBase = 'https://slack.com/api') {
    this.botToken = botToken;
    this.apiBase = apiBase.replace(/\/+$/, '');
  }

  private async call<T extends Record<string, unknown>>(
    method: string,
    payload: Record<string, unknown>,
    maxRetries = 3,
  ): Promise<T> {
    let attempt = 0;
    while (true) {
      attempt += 1;
      const res = await fetch(`${this.apiBase}/${method}`, {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${this.botToken}`,
          'Content-Type': 'application/json; charset=utf-8',
        },
        body: JSON.stringify(payload),
        signal: AbortSignal.timeout(15_000),
      });

      if (res.status === 429 && attempt <= maxRetries) {
        const retrySec = Number(res.headers.get('retry-after') || '2');
        const waitMs = Math.min(15_000, Math.max(500, Math.ceil(retrySec * 1000)));
        await new Promise((r) => setTimeout(r, waitMs));
        continue;
      }

      const json = (await res.json()) as { ok?: boolean; error?: string } & T;
      if (!res.ok || !json.ok) {
        const err = new Error(`Slack ${method} failed: ${json.error || `HTTP ${res.status}`}`);
        (err as Error & { slackError?: string }).slackError = json.error;
        throw err;
      }
      return json;
    }
  }

  async authTest(): Promise<{ user_id: string; team_id: string; bot_id?: string }> {
    const res = await this.call<{ user_id: string; team_id: string; bot_id?: string }>(
      'auth.test',
      {},
    );
    return { user_id: res.user_id, team_id: res.team_id, bot_id: res.bot_id };
  }

  async usersInfo(userId: string): Promise<SlackUserInfo> {
    const cached = this.userCache.get(userId);
    if (cached && Date.now() - cached.at < USER_CACHE_TTL_MS) {
      return cached.info;
    }
    try {
      const res = await this.call<{
        user?: {
          id?: string;
          name?: string;
          real_name?: string;
          profile?: { display_name?: string; real_name?: string; email?: string };
        };
      }>('users.info', { user: userId });
      const u = res.user;
      const info: SlackUserInfo = {
        id: u?.id || userId,
        name: u?.profile?.display_name || u?.name || userId,
        real_name: u?.profile?.real_name || u?.real_name || u?.name || userId,
        email: u?.profile?.email || null,
      };
      this.userCache.set(userId, { at: Date.now(), info });
      return info;
    } catch {
      return { id: userId, name: userId, real_name: userId, email: null };
    }
  }

  async postMessage(input: {
    channel: string;
    thread_ts?: string;
    text: string;
    blocks?: Record<string, unknown>[];
  }): Promise<{ ts: string; channel: string }> {
    const res = await this.call<{ ts: string; channel: string }>('chat.postMessage', {
      channel: input.channel,
      ...(input.thread_ts ? { thread_ts: input.thread_ts } : {}),
      text: input.text,
      ...(input.blocks ? { blocks: input.blocks } : {}),
      unfurl_links: false,
      unfurl_media: false,
    });
    return { ts: res.ts, channel: res.channel || input.channel };
  }

  async updateMessage(input: {
    channel: string;
    ts: string;
    text: string;
    blocks?: Record<string, unknown>[];
  }): Promise<void> {
    await this.call('chat.update', {
      channel: input.channel,
      ts: input.ts,
      text: input.text,
      ...(input.blocks ? { blocks: input.blocks } : {}),
    });
  }

  async postEphemeral(input: {
    channel: string;
    user: string;
    thread_ts?: string;
    text: string;
    blocks?: Record<string, unknown>[];
  }): Promise<void> {
    await this.call('chat.postEphemeral', {
      channel: input.channel,
      user: input.user,
      ...(input.thread_ts ? { thread_ts: input.thread_ts } : {}),
      text: input.text,
      ...(input.blocks ? { blocks: input.blocks } : {}),
    });
  }

  async addReaction(channel: string, timestamp: string, name: string): Promise<void> {
    try {
      await this.call('reactions.add', { channel, timestamp, name });
    } catch (err) {
      if ((err as { slackError?: string }).slackError !== 'already_reacted') {
        // non-fatal best-effort
      }
    }
  }

  async removeReaction(channel: string, timestamp: string, name: string): Promise<void> {
    try {
      await this.call('reactions.remove', { channel, timestamp, name });
    } catch {
      // ignore missing reaction
    }
  }

  async getThreadReplies(
    channel: string,
    threadTs: string,
    limit = 30,
  ): Promise<SlackThreadMessage[]> {
    try {
      const res = await this.call<{ messages?: SlackThreadMessage[] }>('conversations.replies', {
        channel,
        ts: threadTs,
        limit,
      });
      return res.messages ?? [];
    } catch {
      return [];
    }
  }

  async downloadFile(
    file: SlackFileInfo,
  ): Promise<{ data_base64: string; mime: string; name: string } | null> {
    const mime = (file.mimetype || '').toLowerCase();
    if (!SUPPORTED_IMAGE_MIMES.has(mime)) return null;
    if (typeof file.size === 'number' && file.size > MAX_ATTACHMENT_BYTES) return null;
    const url = file.url_private_download || file.url_private;
    if (!url || !url.startsWith('https://')) return null;

    try {
      const res = await fetch(url, {
        headers: { Authorization: `Bearer ${this.botToken}` },
        signal: AbortSignal.timeout(15_000),
      });
      if (!res.ok) return null;
      const buf = Buffer.from(await res.arrayBuffer());
      if (buf.length === 0 || buf.length > MAX_ATTACHMENT_BYTES) return null;
      return {
        data_base64: buf.toString('base64'),
        mime,
        name: file.name || 'attachment',
      };
    } catch {
      return null;
    }
  }
}
