import crypto from 'node:crypto';
import { buildDeveloperPairingUri, type HubConfig } from './config.ts';
import {
  DaemonClient,
  type DaemonSessionDetail,
  type DaemonToolRecord,
} from './daemon-client.ts';
import {
  buildApprovalBlocks,
  buildApprovalResponse,
  buildGenericDialogBlocks,
  buildQuestionBlocks,
  buildQuestionsResponseValue,
  buildResolvedDialogBlocks,
  parseApprovalDialog,
  parseQuestionsDialog,
  type ParsedApproval,
  type ParsedQuestionsRequest,
  type SlackDialogActionPayload,
} from './dialogs.ts';
import {
  markdownToSlackMrkdwn,
  normalizePermissionMode,
  parseInlinePromptDirectives,
  splitSlackMessage,
  summarizeToolActivity,
} from './mrkdwn.ts';
import type { SandboxManager } from './orchestrator.ts';
import type { SlackApi, SlackFileInfo } from './slack-api.ts';
import type { DeveloperRecord, HubStore, SlackThreadRecord } from './store.ts';

interface CachedDialogState {
  dialogId: string;
  developerId: string;
  ownerSlackUserId: string;
  sessionPath: string;
  channel: string;
  threadTs: string;
  messageTs: string;
  approval?: ParsedApproval;
  questions?: ParsedQuestionsRequest;
  questionStep: number;
  questionAnswers: Record<string, { selections: string[]; skipped?: boolean }>;
  rawDialog: Record<string, unknown>;
}

interface ActiveSessionWatch {
  close: () => void;
  teamId: string;
  channelId: string;
  threadTs: string;
  userMessageTs: string;
  statusMsgTs: string | null;
  developer: DeveloperRecord;
  sessionPath: string;
  initialAssistantCount: number;
  sawBusy: boolean;
  lastStatusText: string;
  lastStatusUpdateAt: number;
  settled: boolean;
  safetyTimer: ReturnType<typeof setTimeout>;
}

function sha1(text: string): string {
  return crypto.createHash('sha1').update(text, 'utf8').digest('hex');
}

function isDmChannel(channelId: string, channelType?: string): boolean {
  return channelType === 'im' || channelId.startsWith('D');
}

function countAssistantMessages(detail: DaemonSessionDetail): number {
  return detail.messages.filter((m) => m.role === 'assistant' && m.text.trim().length > 0).length;
}

function latestAssistantMessage(detail: DaemonSessionDetail): {
  text: string;
  tools: DaemonToolRecord[];
  cost: number;
} | null {
  for (let i = detail.messages.length - 1; i >= 0; i -= 1) {
    const m = detail.messages[i];
    if (m.role === 'assistant') {
      return { text: m.text || '', tools: m.tools || [], cost: m.cost || 0 };
    }
  }
  return null;
}

function collectTurnTools(detail: DaemonSessionDetail, sinceMsgIndex: number): DaemonToolRecord[] {
  const tools: DaemonToolRecord[] = [];
  for (let i = Math.max(0, sinceMsgIndex); i < detail.messages.length; i += 1) {
    const m = detail.messages[i];
    if (m.role === 'assistant' && Array.isArray(m.tools)) {
      tools.push(...m.tools);
    }
  }
  return tools;
}

export class SlackBridge {
  private readonly config: HubConfig;
  private readonly store: HubStore;
  private readonly sandboxes: SandboxManager;
  private readonly slack: SlackApi;
  private readonly log: (msg: string) => void;

  private botUserId: string | null = null;
  private botTeamId: string | null = null;
  private readonly watches = new Map<string, ActiveSessionWatch>();
  private readonly dialogStates = new Map<string, CachedDialogState>();

  constructor(opts: {
    config: HubConfig;
    store: HubStore;
    sandboxes: SandboxManager;
    slack: SlackApi;
    botUserId?: string;
    botTeamId?: string;
    onLog?: (msg: string) => void;
  }) {
    this.config = opts.config;
    this.store = opts.store;
    this.sandboxes = opts.sandboxes;
    this.slack = opts.slack;
    this.botUserId = opts.botUserId ?? null;
    this.botTeamId = opts.botTeamId ?? null;
    this.log = opts.onLog ?? (() => {});
  }

  async init(): Promise<void> {
    if (!this.botUserId) {
      const auth = await this.slack.authTest();
      this.botUserId = auth.user_id;
      this.botTeamId = auth.team_id;
      this.log(`Slack authenticated as bot user ${this.botUserId} (team ${this.botTeamId}).`);
    }
  }

  close(): void {
    for (const w of this.watches.values()) {
      clearTimeout(w.safetyTimer);
      w.close();
    }
    this.watches.clear();
  }

  private isAllowed(teamId: string, userId: string, channelId: string, channelType?: string): boolean {
    if (this.config.allowed_team_ids.length > 0 && !this.config.allowed_team_ids.includes(teamId)) {
      return false;
    }
    if (this.config.allowed_user_ids.length > 0 && !this.config.allowed_user_ids.includes(userId)) {
      return false;
    }
    if (
      this.config.allowed_channel_ids.length > 0 &&
      !isDmChannel(channelId, channelType) &&
      !this.config.allowed_channel_ids.includes(channelId)
    ) {
      return false;
    }
    return true;
  }

  private pairingInstructions(pairUri: string, rotated: boolean): string {
    const header = rotated
      ? '*Your Pui Cloud pairing token has been rotated.*'
      : '*Connect your Pui Desktop to your personal Cloud Sandbox*';
    return [
      header,
      '',
      '1. Open *Pui Desktop* → *Settings → Cloud Host*.',
      '2. Paste this personal pairing link and click *Connect*:',
      `\`\`\`\n${pairUri}\n\`\`\``,
      '3. Click *Sync to Cloud* to share your AI provider logins, GitHub identity, skills, MCPs, and repos into your isolated Kubernetes pod.',
      '',
      '_Keep this link private — it authenticates your personal cloud sandbox. Any session you start here in Slack will also appear live in your Pui Desktop and Mobile sidebars._',
    ].join('\n');
  }

  // ---- Slash Commands (`/pui ...`) ----

  async handleSlashCommand(payload: Record<string, unknown>): Promise<Record<string, unknown>> {
    const teamId = String(payload.team_id || this.botTeamId || 'default');
    const userId = String(payload.user_id || '');
    const channelId = String(payload.channel_id || '');
    const channelName = String(payload.channel_name || '');
    const text = String(payload.text || '').trim();
    const isDm = isDmChannel(channelId, channelName === 'directmessage' ? 'im' : undefined);

    if (!userId || !this.isAllowed(teamId, userId, channelId, isDm ? 'im' : undefined)) {
      return {
        response_type: 'ephemeral',
        text: 'You are not authorized to use Pui Cloud in this workspace or channel.',
      };
    }

    const parts = text.split(/\s+/).filter(Boolean);
    const sub = (parts[0] || 'help').toLowerCase();
    const arg = parts.slice(1).join(' ').trim();

    if (sub === 'connect' || sub === 'pair' || sub === 'login') {
      const rotate = arg.toLowerCase() === 'rotate' || arg.toLowerCase() === 'reset';
      const userInfo = await this.slack.usersInfo(userId);
      const existing = this.store.getDeveloperBySlack(teamId, userId);
      // Always issue a fresh token if newly created, explicitly rotating, or re-requesting connect
      // (since we only store sha256(token) in the DB).
      const { plainToken } = this.store.provisionDeveloper({
        slackTeamId: teamId,
        slackUserId: userId,
        displayName: userInfo.real_name || userInfo.name,
        email: userInfo.email,
        rotateToken: Boolean(existing) || rotate,
      });
      const uri = buildDeveloperPairingUri(this.config, plainToken!);
      return {
        response_type: 'ephemeral',
        text: this.pairingInstructions(uri, Boolean(existing)),
      };
    }

    if (sub === 'repo') {
      if (!arg) {
        const binding = this.store.getChannelBinding(teamId, channelId);
        const dev = this.store.getDeveloperBySlack(teamId, userId);
        const current = isDm ? dev?.default_repo : binding?.repo;
        return {
          response_type: 'ephemeral',
          text: current
            ? `Current default repo: \`${current}\`. Run \`/pui repo org/name\` to change or \`/pui repo clear\` to unset.`
            : 'No default repo configured here. Run `/pui repo org/name` (or pass `repo:org/name` in any message).',
        };
      }
      const nextRepo = arg.toLowerCase() === 'clear' || arg.toLowerCase() === 'none' ? null : arg;
      if (isDm) {
        const userInfo = await this.slack.usersInfo(userId);
        const { developer } = this.store.provisionDeveloper({
          slackTeamId: teamId,
          slackUserId: userId,
          displayName: userInfo.real_name || userInfo.name,
          email: userInfo.email,
        });
        this.store.updateDeveloperDefaults(developer.id, { default_repo: nextRepo });
        return {
          response_type: 'ephemeral',
          text: nextRepo
            ? `Your personal default DM repo is now \`${nextRepo}\`.`
            : 'Cleared your personal default DM repo.',
        };
      }
      this.store.upsertChannelBinding({
        teamId,
        channelId,
        repo: nextRepo,
        updatedBy: userId,
      });
      return {
        response_type: 'ephemeral',
        text: nextRepo
          ? `Channel default repo set to \`${nextRepo}\`.`
          : 'Cleared channel default repo.',
      };
    }

    if (sub === 'mode') {
      if (!arg) {
        const binding = this.store.getChannelBinding(teamId, channelId);
        const dev = this.store.getDeveloperBySlack(teamId, userId);
        const effective =
          (isDm ? dev?.default_permission_mode : binding?.permission_mode) ||
          this.config.default_permission_mode;
        return {
          response_type: 'ephemeral',
          text: `Current permission mode: \`${effective}\`. Valid modes: \`auto\`, \`manual\`, \`acceptEdits\`, \`plan\`, \`dontAsk\`.`,
        };
      }
      const norm = normalizePermissionMode(arg);
      if (!norm) {
        return {
          response_type: 'ephemeral',
          text: `Unknown permission mode \`${arg}\`. Choose one of: \`auto\`, \`manual\`, \`acceptEdits\`, \`plan\`, \`dontAsk\`.`,
        };
      }
      if (isDm) {
        const userInfo = await this.slack.usersInfo(userId);
        const { developer } = this.store.provisionDeveloper({
          slackTeamId: teamId,
          slackUserId: userId,
          displayName: userInfo.real_name || userInfo.name,
          email: userInfo.email,
        });
        this.store.updateDeveloperDefaults(developer.id, { default_permission_mode: norm });
      } else {
        this.store.upsertChannelBinding({
          teamId,
          channelId,
          permissionMode: norm,
          updatedBy: userId,
        });
      }
      return {
        response_type: 'ephemeral',
        text: `Default permission mode set to \`${norm}\`.`,
      };
    }

    if (sub === 'status') {
      const dev = this.store.getDeveloperBySlack(teamId, userId);
      if (!dev) {
        return {
          response_type: 'ephemeral',
          text: 'You have not connected a Pui Cloud sandbox yet. Run `/pui connect` to get your pairing link.',
        };
      }
      const running = await this.sandboxes.getRunning(dev);
      const binding = this.store.getChannelBinding(teamId, channelId);
      const lines = [
        `*Pui Cloud Sandbox:* \`${dev.slug}\` (${running ? 'Running' : 'Scaled to zero'})`,
        `*Driver:* \`${this.config.driver}\``,
        `*Channel repo:* ${binding?.repo ? `\`${binding.repo}\`` : '_none_'}`,
        `*Personal DM repo:* ${dev.default_repo ? `\`${dev.default_repo}\`` : '_none_'}`,
        `*Permission mode:* \`${binding?.permission_mode || dev.default_permission_mode || this.config.default_permission_mode}\``,
      ];
      if (running) {
        try {
          const client = new DaemonClient(running);
          const status = await client.getAdminStatus();
          const providers =
            status.pi_auth_providers && status.pi_auth_providers.length > 0
              ? status.pi_auth_providers.join(', ')
              : 'none synced yet';
          const gitInfo = !status.has_git_ssh_key
            ? 'not configured'
            : status.github_ssh_ok === false
              ? 'SSH key present (not yet added to GitHub)'
              : 'SSH key ready';
          lines.push(`*Synced providers:* ${providers}`);
          lines.push(`*Git / GitHub:* ${gitInfo}`);
          if (Array.isArray(status.skills) || Array.isArray(status.mcp_servers)) {
            lines.push(
              `*Skills / MCPs:* ${status.skills?.length ?? 0} skills · ${status.mcp_servers?.length ?? 0} MCP servers`,
            );
          }
        } catch {
          lines.push('_Sandbox is starting up…_');
        }
      }
      return { response_type: 'ephemeral', text: lines.join('\n') };
    }

    if (sub === 'wake') {
      const dev = this.store.getDeveloperBySlack(teamId, userId);
      if (!dev) {
        return {
          response_type: 'ephemeral',
          text: 'Run `/pui connect` first to provision your personal cloud sandbox.',
        };
      }
      void this.sandboxes.ensureReady(dev).catch((err) => {
        this.log(`Manual wake failed for ${dev.slug}: ${err instanceof Error ? err.message : String(err)}`);
      });
      return {
        response_type: 'ephemeral',
        text: `Waking your cloud sandbox \`${dev.slug}\`…`,
      };
    }

    if (sub === 'sleep') {
      const dev = this.store.getDeveloperBySlack(teamId, userId);
      if (!dev) {
        return { response_type: 'ephemeral', text: 'No cloud sandbox found for your account.' };
      }
      await this.sandboxes.stopDeveloperSandbox(dev);
      return {
        response_type: 'ephemeral',
        text: `Scaled your cloud sandbox \`${dev.slug}\` to zero. Your repos and synced credentials remain safely stored on your volume.`,
      };
    }

    if (sub === 'stop') {
      const dev = this.store.getDeveloperBySlack(teamId, userId);
      if (!dev) {
        return { response_type: 'ephemeral', text: 'No active cloud sandbox found.' };
      }
      const running = await this.sandboxes.getRunning(dev);
      if (!running) {
        return { response_type: 'ephemeral', text: 'Your cloud sandbox is already asleep.' };
      }
      const client = new DaemonClient(running);
      const sessions = await client.listSessions();
      const busy = sessions.filter((s) => s.busy);
      for (const s of busy) {
        await client.abortSession(s.path).catch(() => {});
      }
      return {
        response_type: 'ephemeral',
        text:
          busy.length > 0
            ? `Aborted ${busy.length} running cloud agent session(s).`
            : 'No busy cloud agent sessions to stop.',
      };
    }

    return {
      response_type: 'ephemeral',
      text: [
        '*Pui Cloud Bot Commands*',
        '• `/pui connect` — get your personal `pui://pair?...` link to sync Pui Desktop to your cloud pod',
        '• `/pui status` — check your sandbox state, synced providers, and repo defaults',
        '• `/pui repo <org/repo | clear>` — set default repo for this channel (or your DM)',
        '• `/pui mode <auto|manual|acceptEdits|plan|dontAsk>` — set default permission mode',
        '• `/pui stop` — abort any busy agent runs in your sandbox',
        '• `/pui wake` / `/pui sleep` — manually wake or scale your sandbox to zero',
        '',
        'In channels, mention `@Pui <prompt>` (optionally with `repo:org/name` or `mode:plan`), or DM me directly.',
      ].join('\n'),
    };
  }

  // ---- Slack Events API (via Socket Mode) ----

  async handleEvent(payload: Record<string, unknown>): Promise<void> {
    const teamId = String(payload.team_id || this.botTeamId || 'default');
    const eventId = typeof payload.event_id === 'string' ? payload.event_id : '';
    const event = (payload.event || {}) as Record<string, unknown>;
    const eventType = String(event.type || '');

    if (eventType !== 'app_mention' && eventType !== 'message') return;

    // Ignore bot messages and non-content subtypes (allow `file_share`).
    const subtype = typeof event.subtype === 'string' ? event.subtype : '';
    if (event.bot_id || (subtype && subtype !== 'file_share')) return;

    const userId = typeof event.user === 'string' ? event.user : '';
    const channelId = typeof event.channel === 'string' ? event.channel : '';
    const channelType = typeof event.channel_type === 'string' ? event.channel_type : '';
    const msgTs = typeof event.ts === 'string' ? event.ts : '';
    const threadTs = typeof event.thread_ts === 'string' ? event.thread_ts : msgTs;
    const rawText = typeof event.text === 'string' ? event.text : '';

    if (!userId || !channelId || !msgTs) return;
    if (this.botUserId && userId === this.botUserId) return;

    // Deduplicate across `app_mention` + `message` double-delivery for the same Slack message.
    const dedupKey = `msg:${teamId}:${channelId}:${msgTs}`;
    const isDm = isDmChannel(channelId, channelType);
    const mentionsBot =
      eventType === 'app_mention' ||
      Boolean(this.botUserId && rawText.includes(`<@${this.botUserId}>`));

    // In channels, only respond to `@Pui` mentions OR follow-up replies inside an existing thread owned by this user.
    const existingThread = this.store.getThread(teamId, channelId, threadTs);
    if (!isDm && !mentionsBot) {
      if (!existingThread) return;
      const owner = this.store.getDeveloperById(existingThread.developer_id);
      if (!owner || owner.slack_user_id !== userId) {
        // Another teammate talking in the thread without @mentioning the bot -> stay quiet.
        return;
      }
    }

    if (!this.store.claimEvent(dedupKey)) return;
    if (eventId) this.store.claimEvent(`evt:${eventId}`);

    if (!this.isAllowed(teamId, userId, channelId, channelType)) {
      if (isDm || mentionsBot) {
        await this.slack
          .postEphemeral({
            channel: channelId,
            user: userId,
            thread_ts: isDm ? undefined : threadTs,
            text: 'You are not authorized to run Pui Cloud agents in this channel.',
          })
          .catch(() => {});
      }
      return;
    }

    // Security boundary: never let user B steer user A's personal cloud sandbox.
    if (existingThread) {
      const owner = this.store.getDeveloperById(existingThread.developer_id);
      if (owner && owner.slack_user_id !== userId) {
        await this.slack
          .postEphemeral({
            channel: channelId,
            user: userId,
            thread_ts: threadTs,
            text: `This thread's cloud agent belongs to <@${owner.slack_user_id}> (running with their personal GitHub & AI provider credentials). Start a new thread or DM me to launch your own cloud agent.`,
          })
          .catch(() => {});
        return;
      }
    }

    const directives = parseInlinePromptDirectives(rawText, this.botUserId ?? undefined);

    // Ensure developer is linked/provisioned.
    let dev = this.store.getDeveloperBySlack(teamId, userId);
    if (!dev) {
      const userInfo = await this.slack.usersInfo(userId);
      const provisioned = this.store.provisionDeveloper({
        slackTeamId: teamId,
        slackUserId: userId,
        displayName: userInfo.real_name || userInfo.name,
        email: userInfo.email,
      });
      dev = provisioned.developer;
      const uri = buildDeveloperPairingUri(this.config, provisioned.plainToken!);
      const onboardingText = this.pairingInstructions(uri, false);
      if (isDm) {
        await this.slack.postMessage({ channel: channelId, text: onboardingText });
      } else {
        await this.slack.postEphemeral({
          channel: channelId,
          user: userId,
          thread_ts: threadTs,
          text: onboardingText,
        });
      }
      return;
    }

    // Inline `stop` / `reset` directives.
    if (directives.isStop) {
      await this.handleThreadStop(dev, existingThread, channelId, threadTs, msgTs);
      return;
    }
    if (directives.isReset) {
      if (existingThread) {
        this.closeWatch(dev.id, existingThread.session_path);
        this.store.deleteThread(teamId, channelId, threadTs);
      }
      await this.slack.postMessage({
        channel: channelId,
        thread_ts: isDm ? undefined : threadTs,
        text: 'Cleared this thread mapping. Your next message will launch a fresh cloud agent session and worktree.',
      });
      return;
    }

    // Download any attached images.
    const files = Array.isArray(event.files) ? (event.files as SlackFileInfo[]) : [];
    const images: { data_base64: string; mime: string; name?: string }[] = [];
    for (const f of files.slice(0, 4)) {
      const downloaded = await this.slack.downloadFile(f);
      if (downloaded) images.push(downloaded);
    }

    if (!directives.prompt && images.length === 0) {
      await this.slack.postMessage({
        channel: channelId,
        thread_ts: isDm ? undefined : threadTs,
        text: 'Send a prompt (for example `@Pui fix the failing test in repo:org/app`), or run `/pui help`.',
      });
      return;
    }

    // Acknowledge receipt immediately.
    await this.slack.addReaction(channelId, msgTs, 'eyes');

    const wasRunning = Boolean(await this.sandboxes.getRunning(dev));
    const statusMsg = await this.slack.postMessage({
      channel: channelId,
      thread_ts: isDm ? (event.thread_ts ? threadTs : undefined) : threadTs,
      text: wasRunning
        ? '_Working on it…_'
        : `_Waking your personal cloud sandbox (\`${dev.slug}\`)…_`,
    });

    try {
      const endpoint = await this.sandboxes.ensureReady(dev);
      const client = new DaemonClient(endpoint);

      // Guard: if the developer hasn't synced any AI provider credentials into their cloud
      // sandbox yet, keep the pod awake and give them an actionable one-step prompt.
      try {
        const adminStatus = await client.getAdminStatus();
        if (adminStatus.has_pi_auth === false) {
          await this.slack.removeReaction(channelId, msgTs, 'eyes');
          await this.slack.addReaction(channelId, msgTs, 'warning');
          await this.slack
            .updateMessage({
              channel: channelId,
              ts: statusMsg.ts,
              text: [
                `*Your cloud sandbox (\`${dev.slug}\`) has no AI providers synced yet.*`,
                'Open *Pui Desktop → Settings → Cloud Host* and click *Sync from Mac…* to sync your AI provider logins & GitHub key (or run `/pui connect` if you need a fresh pairing link), then send your message again.',
              ].join('\n'),
            })
            .catch(() => {});
          return;
        }
      } catch {
        // Non-fatal: proceed even if /v1/admin/status is unavailable on a custom backend.
      }

      if (existingThread) {
        // Send follow-up into existing cloud session.
        let detailBefore: DaemonSessionDetail | null = null;
        try {
          detailBefore = await client.getSessionDetail(existingThread.session_path);
        } catch {
          detailBefore = null;
        }

        if (detailBefore) {
          this.startWatch({
            client,
            teamId,
            channelId,
            threadTs: isDm && !event.thread_ts ? msgTs : threadTs,
            userMessageTs: msgTs,
            statusMsgTs: statusMsg.ts,
            developer: dev,
            sessionPath: existingThread.session_path,
            initialAssistantCount: countAssistantMessages(detailBefore),
          });
          await client.sendMessage({
            path: existingThread.session_path,
            text: directives.prompt,
            mode: 'steer',
            images,
          });
          return;
        }
        // Session file no longer exists on disk -> fall through and create a fresh session.
      }

      // First turn in this thread: optionally backfill prior Slack thread context.
      let prompt = directives.prompt;
      if (event.thread_ts && !isDm) {
        const history = await this.buildThreadBackfillPrompt(channelId, threadTs, msgTs);
        if (history) {
          prompt = `${history}\n\n${prompt}`;
        }
      }

      const binding = this.store.getChannelBinding(teamId, channelId);
      const repo =
        directives.repoOverride ||
        (isDm ? dev.default_repo : binding?.repo || dev.default_repo) ||
        undefined;
      const permissionMode =
        directives.modeOverride ||
        (isDm ? dev.default_permission_mode : binding?.permission_mode || dev.default_permission_mode) ||
        this.config.default_permission_mode;

      const created = await client.createSession({
        cwd: repo,
        title: directives.prompt.slice(0, 72) || 'Slack cloud task',
        prompt,
        permission_mode: permissionMode,
        images,
        origin: {
          platform: 'slack',
          device: `Slack (${isDm ? 'DM' : `#${channelId}`})`,
          client: 'pui-slack-hub',
          created_at: Date.now(),
        },
      });

      const effectiveThreadTs = isDm && !event.thread_ts ? msgTs : threadTs;
      this.store.upsertThread({
        teamId,
        channelId,
        threadTs: effectiveThreadTs,
        developerId: dev.id,
        sessionPath: created.path,
        repo: repo ?? null,
        statusMsgTs: statusMsg.ts,
      });

      const branchNote = created.branch ? ` on branch \`${created.branch}\`` : '';
      await this.slack
        .updateMessage({
          channel: channelId,
          ts: statusMsg.ts,
          text: `_Working${branchNote}…_`,
        })
        .catch(() => {});

      this.startWatch({
        client,
        teamId,
        channelId,
        threadTs: effectiveThreadTs,
        userMessageTs: msgTs,
        statusMsgTs: statusMsg.ts,
        developer: dev,
        sessionPath: created.path,
        initialAssistantCount: 0,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      await this.slack.removeReaction(channelId, msgTs, 'eyes');
      await this.slack.addReaction(channelId, msgTs, 'x');
      await this.slack
        .updateMessage({
          channel: channelId,
          ts: statusMsg.ts,
          text: `Failed to launch cloud agent: ${msg}`,
        })
        .catch(() => {});
    }
  }

  private async handleThreadStop(
    dev: DeveloperRecord,
    thread: SlackThreadRecord | null,
    channelId: string,
    threadTs: string,
    msgTs: string,
  ): Promise<void> {
    const ep = await this.sandboxes.getRunning(dev);
    if (!ep || !thread) {
      await this.slack.postMessage({
        channel: channelId,
        thread_ts: threadTs,
        text: 'No active cloud agent is running in this thread.',
      });
      return;
    }
    const client = new DaemonClient(ep);
    await client.abortSession(thread.session_path);
    this.closeWatch(dev.id, thread.session_path);
    await this.slack.addReaction(channelId, msgTs, 'octagonal_sign');
    await this.slack.postMessage({
      channel: channelId,
      thread_ts: threadTs,
      text: 'Stopped the running cloud agent.',
    });
  }

  private async buildThreadBackfillPrompt(
    channelId: string,
    threadTs: string,
    currentMsgTs: string,
  ): Promise<string | null> {
    const replies = await this.slack.getThreadReplies(channelId, threadTs, 20);
    const prior = replies.filter((m) => m.ts !== currentMsgTs && m.text.trim().length > 0).slice(-12);
    if (prior.length === 0) return null;

    const lines: string[] = ['<slack_thread_context>'];
    for (const m of prior) {
      const speaker = m.user ? (await this.slack.usersInfo(m.user)).name : m.bot_id ? 'bot' : 'unknown';
      const cleaned = m.text.replace(/\s+/g, ' ').trim().slice(0, 600);
      lines.push(`${speaker}: ${cleaned}`);
    }
    lines.push('</slack_thread_context>');
    return lines.join('\n');
  }

  // ---- Session Watcher (live progress, dialogs, final reply) ----

  private watchKey(developerId: string, sessionPath: string): string {
    return `${developerId}:${sessionPath}`;
  }

  private closeWatch(developerId: string, sessionPath: string): void {
    const key = this.watchKey(developerId, sessionPath);
    const existing = this.watches.get(key);
    if (existing) {
      clearTimeout(existing.safetyTimer);
      existing.close();
      this.watches.delete(key);
    }
  }

  private startWatch(input: {
    client: DaemonClient;
    teamId: string;
    channelId: string;
    threadTs: string;
    userMessageTs: string;
    statusMsgTs: string | null;
    developer: DeveloperRecord;
    sessionPath: string;
    initialAssistantCount: number;
  }): void {
    const key = this.watchKey(input.developer.id, input.sessionPath);
    this.closeWatch(input.developer.id, input.sessionPath);

    const handle = input.client.watchSession(input.sessionPath, {
      onUpdate: (detail) => {
        void this.handleSessionUpdate(key, detail);
      },
      onClose: () => {
        const cur = this.watches.get(key);
        if (cur && cur.close === handle.close) {
          clearTimeout(cur.safetyTimer);
          this.watches.delete(key);
        }
      },
    });

    // Safety cap: close watch after 30 minutes of inactivity.
    const safetyTimer = setTimeout(() => {
      this.closeWatch(input.developer.id, input.sessionPath);
    }, 30 * 60 * 1000);
    safetyTimer.unref();

    this.watches.set(key, {
      close: handle.close,
      teamId: input.teamId,
      channelId: input.channelId,
      threadTs: input.threadTs,
      userMessageTs: input.userMessageTs,
      statusMsgTs: input.statusMsgTs,
      developer: input.developer,
      sessionPath: input.sessionPath,
      initialAssistantCount: input.initialAssistantCount,
      sawBusy: false,
      lastStatusText: '',
      lastStatusUpdateAt: 0,
      settled: false,
      safetyTimer,
    });
  }

  private async handleSessionUpdate(key: string, detail: DaemonSessionDetail): Promise<void> {
    const watch = this.watches.get(key);
    if (!watch || watch.settled) return;

    this.sandboxes.touch(watch.developer.id);
    if (detail.busy) watch.sawBusy = true;

    // 1. Sync open / resolved dialogs to Slack Block Kit.
    await this.syncDialogs(watch, detail);

    // 2. Throttled live status message update while busy.
    const tools = collectTurnTools(detail, watch.initialAssistantCount);
    const activity = summarizeToolActivity(tools);
    if (detail.busy && watch.statusMsgTs) {
      const nextStatus =
        detail.dialogs.length > 0
          ? '_Waiting for your approval / answer below…_'
          : activity
            ? `_Working… · ${activity}_`
            : '_Working…_';
      const now = Date.now();
      if (nextStatus !== watch.lastStatusText && now - watch.lastStatusUpdateAt >= 1200) {
        watch.lastStatusText = nextStatus;
        watch.lastStatusUpdateAt = now;
        await this.slack
          .updateMessage({
            channel: watch.channelId,
            ts: watch.statusMsgTs,
            text: nextStatus,
          })
          .catch(() => {});
      }
      return;
    }

    // 3. Turn completion check.
    const assistantCount = countAssistantMessages(detail);
    const hasNewAssistantReply = assistantCount > watch.initialAssistantCount;
    const hasError = Boolean(detail.error);
    if (detail.busy || detail.dialogs.length > 0) return;
    if (!watch.sawBusy && !hasNewAssistantReply && !hasError) return;

    watch.settled = true;

    const latest = latestAssistantMessage(detail);
    const thread = this.store.getThread(watch.teamId, watch.channelId, watch.threadTs);
    const replyText = latest?.text?.trim() || '';
    const replyHash = replyText ? sha1(`${assistantCount}:${replyText}`) : null;

    if (replyText && replyHash !== thread?.last_posted_text_hash) {
      const mrkdwn = markdownToSlackMrkdwn(replyText);
      const chunks = splitSlackMessage(mrkdwn, 3500);
      for (const chunk of chunks) {
        await this.slack.postMessage({
          channel: watch.channelId,
          thread_ts: watch.threadTs,
          text: chunk,
        });
      }
      this.store.updateThreadProgress(watch.teamId, watch.channelId, watch.threadTs, {
        lastPostedMsgCount: assistantCount,
        lastPostedTextHash: replyHash,
      });
    } else if (hasError) {
      await this.slack.postMessage({
        channel: watch.channelId,
        thread_ts: watch.threadTs,
        text: `Agent error: ${detail.error}`,
      });
    }

    if (watch.statusMsgTs) {
      const summaryParts: string[] = [hasError ? 'Finished with error' : 'Done'];
      if (activity) summaryParts.push(activity);
      if (detail.model_name || detail.model) summaryParts.push(detail.model_name || detail.model);
      if (detail.cost > 0) summaryParts.push(`$${detail.cost.toFixed(3)}`);
      await this.slack
        .updateMessage({
          channel: watch.channelId,
          ts: watch.statusMsgTs,
          text: `_${summaryParts.join(' · ')}_`,
        })
        .catch(() => {});
    }

    await this.slack.removeReaction(watch.channelId, watch.userMessageTs, 'eyes');
    await this.slack.addReaction(
      watch.channelId,
      watch.userMessageTs,
      hasError ? 'warning' : 'white_check_mark',
    );

    this.closeWatch(watch.developer.id, watch.sessionPath);
  }

  private async syncDialogs(watch: ActiveSessionWatch, detail: DaemonSessionDetail): Promise<void> {
    const activeIds = new Set<string>();
    for (const rawDialog of detail.dialogs) {
      const dialogId = typeof rawDialog.id === 'string' ? rawDialog.id : '';
      if (!dialogId) continue;
      activeIds.add(dialogId);

      if (this.store.getDialogMessage(dialogId) || this.dialogStates.has(dialogId)) {
        continue;
      }

      const approval = parseApprovalDialog(rawDialog);
      const questions = approval ? null : parseQuestionsDialog(rawDialog);
      const kind = approval ? 'approval' : questions ? 'questions' : 'generic';
      const blocks = approval
        ? buildApprovalBlocks(approval, watch.developer.slack_user_id)
        : questions
          ? buildQuestionBlocks(questions, 0, watch.developer.slack_user_id)
          : buildGenericDialogBlocks(rawDialog, watch.developer.slack_user_id);
      const fallbackText = approval
        ? approval.title
        : questions
          ? questions.questions[0].question
          : String(rawDialog.title || 'Agent needs input');

      const posted = await this.slack.postMessage({
        channel: watch.channelId,
        thread_ts: watch.threadTs,
        text: fallbackText,
        blocks,
      });

      this.store.recordDialogMessage({
        dialogId,
        teamId: watch.teamId,
        channelId: watch.channelId,
        threadTs: watch.threadTs,
        messageTs: posted.ts,
        developerId: watch.developer.id,
        sessionPath: watch.sessionPath,
        kind,
        payloadJson: JSON.stringify(rawDialog),
        stateJson: JSON.stringify({ step: 0, answers: {} }),
      });

      this.dialogStates.set(dialogId, {
        dialogId,
        developerId: watch.developer.id,
        ownerSlackUserId: watch.developer.slack_user_id,
        sessionPath: watch.sessionPath,
        channel: watch.channelId,
        threadTs: watch.threadTs,
        messageTs: posted.ts,
        approval: approval ?? undefined,
        questions: questions ?? undefined,
        questionStep: 0,
        questionAnswers: {},
        rawDialog,
      });
    }

    // Mark any previously posted dialogs that are no longer pending (e.g. answered from Desktop/Mobile).
    const openInDb = this.store.listOpenDialogsForSession(watch.developer.id, watch.sessionPath);
    for (const rec of openInDb) {
      if (activeIds.has(rec.dialog_id)) continue;
      this.store.markDialogResolved(rec.dialog_id);
      this.dialogStates.delete(rec.dialog_id);
      await this.slack
        .updateMessage({
          channel: rec.channel_id,
          ts: rec.message_ts,
          text: 'Resolved in Pui.',
          blocks: buildResolvedDialogBlocks('_Resolved in Pui Desktop / Mobile._'),
        })
        .catch(() => {});
    }
  }

  // ---- Slack Interactive Actions (Block Kit buttons) ----

  async handleInteractive(payload: Record<string, unknown>): Promise<void> {
    if (payload.type !== 'block_actions') return;
    const actions = Array.isArray(payload.actions)
      ? (payload.actions as Record<string, unknown>[])
      : [];
    const action = actions[0];
    if (!action || typeof action.value !== 'string') return;

    const actorUserId = String(((payload.user as Record<string, unknown> | undefined)?.id) || '');
    const channelId = String(((payload.channel as Record<string, unknown> | undefined)?.id) || '');
    if (!actorUserId || !channelId) return;

    let parsed: SlackDialogActionPayload;
    try {
      parsed = JSON.parse(action.value) as SlackDialogActionPayload;
    } catch {
      return;
    }

    const dbRec = this.store.getDialogMessage(parsed.dialogId);
    if (!dbRec || dbRec.resolved) {
      await this.slack
        .postEphemeral({
          channel: channelId,
          user: actorUserId,
          thread_ts: dbRec?.thread_ts,
          text: 'This prompt has already been resolved.',
        })
        .catch(() => {});
      return;
    }

    const dev = this.store.getDeveloperById(dbRec.developer_id);
    if (!dev) return;

    // Security check: only the session owner can answer dialogs in their sandbox.
    if (actorUserId !== dev.slack_user_id) {
      await this.slack
        .postEphemeral({
          channel: channelId,
          user: actorUserId,
          thread_ts: dbRec.thread_ts,
          text: `Only <@${dev.slack_user_id}> can approve or answer prompts in their cloud sandbox.`,
        })
        .catch(() => {});
      return;
    }

    const endpoint = await this.sandboxes.ensureReady(dev);
    const client = new DaemonClient(endpoint);

    // Rehydrate dialog state from SQLite (or live daemon) if `pui-hub` restarted while open.
    let state = this.dialogStates.get(parsed.dialogId);
    if (!state) {
      let rawDialog: Record<string, unknown> | null = null;
      if (dbRec.payload_json) {
        try {
          rawDialog = JSON.parse(dbRec.payload_json) as Record<string, unknown>;
        } catch {
          rawDialog = null;
        }
      }
      if (!rawDialog) {
        try {
          const detail = await client.getSessionDetail(dbRec.session_path);
          rawDialog =
            detail.dialogs.find((d) => typeof d.id === 'string' && d.id === parsed.dialogId) ?? null;
        } catch {
          rawDialog = null;
        }
      }
      if (!rawDialog) {
        this.store.markDialogResolved(parsed.dialogId);
        await this.slack
          .postEphemeral({
            channel: channelId,
            user: actorUserId,
            thread_ts: dbRec.thread_ts,
            text: 'This prompt has already expired or been resolved.',
          })
          .catch(() => {});
        return;
      }

      let persistedStep = 0;
      let persistedAnswers: Record<string, { selections: string[]; skipped?: boolean }> = {};
      if (dbRec.state_json) {
        try {
          const st = JSON.parse(dbRec.state_json) as {
            step?: number;
            answers?: Record<string, { selections: string[]; skipped?: boolean }>;
          };
          if (typeof st.step === 'number' && st.step >= 0) persistedStep = st.step;
          if (st.answers && typeof st.answers === 'object') persistedAnswers = st.answers;
        } catch {
          // ignore malformed state
        }
      }

      const approval = parseApprovalDialog(rawDialog);
      const questions = approval ? null : parseQuestionsDialog(rawDialog);
      state = {
        dialogId: parsed.dialogId,
        developerId: dev.id,
        ownerSlackUserId: dev.slack_user_id,
        sessionPath: dbRec.session_path,
        channel: dbRec.channel_id,
        threadTs: dbRec.thread_ts,
        messageTs: dbRec.message_ts,
        approval: approval ?? undefined,
        questions: questions ?? undefined,
        questionStep: persistedStep,
        questionAnswers: persistedAnswers,
        rawDialog,
      };
      this.dialogStates.set(parsed.dialogId, state);

      // Re-attach a session watcher after restart so the final reply still streams to Slack.
      const key = this.watchKey(dev.id, dbRec.session_path);
      if (!this.watches.has(key)) {
        const threadRec = this.store.getThread(dbRec.team_id, dbRec.channel_id, dbRec.thread_ts);
        this.startWatch({
          client,
          teamId: dbRec.team_id,
          channelId: dbRec.channel_id,
          threadTs: dbRec.thread_ts,
          userMessageTs: dbRec.thread_ts,
          statusMsgTs: threadRec?.status_msg_ts ?? null,
          developer: dev,
          sessionPath: dbRec.session_path,
          initialAssistantCount: threadRec?.last_posted_msg_count ?? 0,
        });
      }
    }

    if (parsed.kind === 'approval' && state.approval) {
      const response = buildApprovalResponse(state.approval, parsed.decision);
      await client.answerDialog(state.sessionPath, state.dialogId, response);
      this.store.markDialogResolved(state.dialogId);
      this.dialogStates.delete(state.dialogId);
      const label =
        parsed.decision === 'allow_always'
          ? 'Always allowed (this chat)'
          : parsed.decision === 'allow_once'
            ? 'Allowed once'
            : 'Denied';
      await this.slack.updateMessage({
        channel: state.channel,
        ts: state.messageTs,
        text: `${state.approval.title} — ${label}`,
        blocks: buildResolvedDialogBlocks(`*${state.approval.title}* — *${label}* by <@${actorUserId}>`),
      });
      return;
    }

    if (parsed.kind === 'question_choice' && state.questions) {
      const req = state.questions;
      if (parsed.choiceIndex === -2) {
        // Cancel whole question dialog.
        await client.answerDialog(
          state.sessionPath,
          state.dialogId,
          buildQuestionsResponseValue(req, state.questionAnswers, true),
        );
        this.store.markDialogResolved(state.dialogId);
        this.dialogStates.delete(state.dialogId);
        await this.slack.updateMessage({
          channel: state.channel,
          ts: state.messageTs,
          text: 'Questions cancelled.',
          blocks: buildResolvedDialogBlocks(`_Questions cancelled by <@${actorUserId}>._`),
        });
        return;
      }

      const q = req.questions.find((item) => item.id === parsed.questionId);
      if (q) {
        if (parsed.choiceIndex === -1) {
          state.questionAnswers[q.id] = { selections: [], skipped: true };
        } else {
          const opt = q.options[parsed.choiceIndex];
          if (opt) {
            state.questionAnswers[q.id] = { selections: [opt.label], skipped: false };
          }
        }
      }

      if (state.questionStep < req.questions.length - 1) {
        state.questionStep += 1;
        this.store.updateDialogState(
          state.dialogId,
          JSON.stringify({ step: state.questionStep, answers: state.questionAnswers }),
        );
        await this.slack.updateMessage({
          channel: state.channel,
          ts: state.messageTs,
          text: req.questions[state.questionStep].question,
          blocks: buildQuestionBlocks(req, state.questionStep, state.ownerSlackUserId),
        });
        return;
      }

      await client.answerDialog(
        state.sessionPath,
        state.dialogId,
        buildQuestionsResponseValue(req, state.questionAnswers, false),
      );
      this.store.markDialogResolved(state.dialogId);
      this.dialogStates.delete(state.dialogId);
      const summary = req.questions
        .map((item) => {
          const ans = state.questionAnswers[item.id];
          const text = ans?.selections?.length ? ans.selections.join(', ') : '_skipped_';
          return `• *${item.question}* → ${text}`;
        })
        .join('\n');
      await this.slack.updateMessage({
        channel: state.channel,
        ts: state.messageTs,
        text: 'Answered agent questions.',
        blocks: buildResolvedDialogBlocks(`Answered by <@${actorUserId}>:\n${summary}`),
      });
      return;
    }

    if (parsed.kind === 'generic_confirm') {
      await client.answerDialog(state.sessionPath, state.dialogId, {
        confirmed: parsed.confirmed,
      });
      this.store.markDialogResolved(state.dialogId);
      this.dialogStates.delete(state.dialogId);
      await this.slack.updateMessage({
        channel: state.channel,
        ts: state.messageTs,
        text: parsed.confirmed ? 'Confirmed' : 'Cancelled',
        blocks: buildResolvedDialogBlocks(
          `${parsed.confirmed ? '*Confirmed*' : '*Cancelled*'} by <@${actorUserId}>`,
        ),
      });
      return;
    }

    if (parsed.kind === 'generic_select') {
      const options = Array.isArray(state.rawDialog.options)
        ? state.rawDialog.options.filter((o): o is string => typeof o === 'string')
        : [];
      const chosen = options[parsed.optionIndex] ?? '';
      await client.answerDialog(state.sessionPath, state.dialogId, { value: chosen });
      this.store.markDialogResolved(state.dialogId);
      this.dialogStates.delete(state.dialogId);
      await this.slack.updateMessage({
        channel: state.channel,
        ts: state.messageTs,
        text: `Selected: ${chosen}`,
        blocks: buildResolvedDialogBlocks(`Selected *${chosen}* by <@${actorUserId}>`),
      });
    }
  }
}
