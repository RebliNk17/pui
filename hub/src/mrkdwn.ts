import type { DaemonToolRecord } from './daemon-client.ts';

/**
 * Converts standard GitHub-flavored Markdown into Slack `mrkdwn` while preserving
 * fenced code blocks and inline code spans verbatim.
 */
export function markdownToSlackMrkdwn(markdown: string): string {
  if (!markdown) return '';
  const codeBlocks: string[] = [];
  // 1. Stash fenced code blocks so regexes never mangle code.
  let out = markdown.replace(/```[^\n]*\n([\s\S]*?)```/g, (_match, body: string) => {
    const idx = codeBlocks.push(`\`\`\`\n${body}\`\`\``) - 1;
    return `\u0000CODEBLOCK_${idx}\u0000`;
  });

  // 2. Stash inline code spans.
  const inlineCodes: string[] = [];
  out = out.replace(/`([^`\n]+)`/g, (match) => {
    const idx = inlineCodes.push(match) - 1;
    return `\u0000INLINE_${idx}\u0000`;
  });

  // 3. Convert Markdown links [label](https://...) -> <https://...|label>.
  out = out.replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<$2|$1>');

  // 4. Headings (# Title) -> *Title*
  out = out.replace(/^[ \t]*#{1,6}[ \t]+(.+?)[ \t]*#*$/gm, '*$1*');

  // 5. Bold (**text** or __text__) -> *text*
  out = out.replace(/\*\*([^\n*]+?)\*\*/g, '*$1*');
  out = out.replace(/__([^\n_]+?)__/g, '*$1*');

  // 6. Strikethrough (~~text~~) -> ~text~
  out = out.replace(/~~([^\n~]+?)~~/g, '~$1~');

  // 7. Restore inline codes and fenced blocks.
  out = out.replace(/\u0000INLINE_(\d+)\u0000/g, (_m, i: string) => inlineCodes[Number(i)] ?? '');
  out = out.replace(/\u0000CODEBLOCK_(\d+)\u0000/g, (_m, i: string) => codeBlocks[Number(i)] ?? '');

  return out.trim();
}

/**
 * Splits a Slack message into chunks <= `maxChars`, preferring paragraph/line boundaries
 * and balancing triple-backtick code fences across chunks.
 */
export function splitSlackMessage(text: string, maxChars = 3500): string[] {
  const clean = text.trim();
  if (!clean) return [];
  if (clean.length <= maxChars) return [clean];

  const chunks: string[] = [];
  let remaining = clean;
  let inFence = false;

  while (remaining.length > 0) {
    const prefix = inFence ? '```\n' : '';
    const budget = maxChars - prefix.length - 6; // reserve room for optional closing ```
    if (remaining.length <= budget) {
      chunks.push(prefix + remaining);
      break;
    }

    let splitAt = remaining.lastIndexOf('\n\n', budget);
    if (splitAt < Math.floor(budget * 0.4)) {
      splitAt = remaining.lastIndexOf('\n', budget);
    }
    if (splitAt < Math.floor(budget * 0.3)) {
      splitAt = remaining.lastIndexOf(' ', budget);
    }
    if (splitAt <= 0) {
      splitAt = budget;
    }

    let piece = remaining.slice(0, splitAt).trimEnd();
    remaining = remaining.slice(splitAt).replace(/^\n+/, '');

    // Count ``` occurrences in piece to see if we're ending inside an open code fence.
    const fenceMatches = piece.match(/```/g);
    const toggled = (fenceMatches?.length ?? 0) % 2 === 1;
    const nowInFence: boolean = toggled ? !inFence : inFence;

    if (nowInFence) {
      piece = `${piece}\n\`\`\``;
    }
    chunks.push(prefix + piece);
    inFence = nowInFence;
  }

  return chunks;
}

function plural(n: number, singular: string, pluralWord: string): string {
  return n === 1 ? `1 ${singular}` : `${n} ${pluralWord}`;
}

/** Concise Pui-style grouped tool activity summary for live Slack status updates. */
export function summarizeToolActivity(tools: DaemonToolRecord[]): string {
  let reads = 0;
  let searches = 0;
  let commands = 0;
  let edits = 0;
  const other = new Map<string, number>();

  for (const t of tools) {
    const name = (t.name || '').toLowerCase();
    if (name === 'read' || name === 'read_file') reads += 1;
    else if (name === 'grep' || name === 'find' || name === 'search') searches += 1;
    else if (name === 'bash' || name === 'shell' || name === 'run') commands += 1;
    else if (name === 'edit' || name === 'write' || name === 'patch') edits += 1;
    else if (name === 'pui_ask_questions') other.set('asked questions', (other.get('asked questions') ?? 0) + 1);
    else if (name) other.set(name, (other.get(name) ?? 0) + 1);
  }

  const parts: string[] = [];
  if (reads > 0) parts.push(`read ${plural(reads, 'file', 'files')}`);
  if (searches > 0) parts.push(`searched ${plural(searches, 'time', 'times')}`);
  if (commands > 0) parts.push(`ran ${plural(commands, 'command', 'commands')}`);
  if (edits > 0) parts.push(`edited ${plural(edits, 'file', 'files')}`);
  for (const [label, count] of other.entries()) {
    parts.push(count > 1 ? `${label} ×${count}` : label);
  }
  return parts.join(' · ');
}

export interface ParsedPromptDirectives {
  prompt: string;
  repoOverride: string | null;
  modeOverride: string | null;
  isStop: boolean;
  isReset: boolean;
}

const VALID_MODES = new Set(['auto', 'manual', 'acceptEdits', 'plan', 'dontAsk', 'bypassPermissions']);

export function normalizePermissionMode(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (VALID_MODES.has(trimmed)) return trimmed;
  const lower = trimmed.toLowerCase();
  if (lower === 'acceptedits' || lower === 'accept-edits' || lower === 'accept_edits') {
    return 'acceptEdits';
  }
  if (lower === 'dontask' || lower === 'dont-ask' || lower === 'dont_ask') {
    return 'dontAsk';
  }
  if (lower === 'bypass' || lower === 'bypasspermissions') {
    return 'bypassPermissions';
  }
  return null;
}

/**
 * Strips leading `<@BOT_ID>` mentions and parses optional inline directives:
 * - `repo:org/name` or `[repo=org/name]`
 * - `mode:plan` or `[mode=manual]`
 * - `stop` / `cancel` / `abort`
 * - `reset` / `new`
 */
export function parseInlinePromptDirectives(
  rawText: string,
  botUserId?: string,
): ParsedPromptDirectives {
  let text = rawText.trim();
  if (botUserId) {
    const escaped = botUserId.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    text = text.replace(new RegExp(`<@${escaped}(?:\\|[^>]+)?>`, 'g'), '').trim();
  } else {
    text = text.replace(/^<@[A-Z0-9]+(?:\|[^>]+)?>\s*/i, '').trim();
  }

  let repoOverride: string | null = null;
  let modeOverride: string | null = null;

  text = text.replace(/\[repo=([^\]]+)\]|(?:^|\s)repo:([^\s]+)/gi, (_m, g1: string, g2: string) => {
    repoOverride = (g1 || g2 || '').trim() || repoOverride;
    return ' ';
  });

  text = text.replace(/\[mode=([^\]]+)\]|(?:^|\s)mode:([^\s]+)/gi, (_m, g1: string, g2: string) => {
    const norm = normalizePermissionMode(g1 || g2);
    if (norm) modeOverride = norm;
    return ' ';
  });

  text = text.replace(/\s{2,}/g, ' ').trim();
  const lower = text.toLowerCase();

  return {
    prompt: text,
    repoOverride,
    modeOverride,
    isStop: lower === 'stop' || lower === 'cancel' || lower === 'abort',
    isReset: lower === 'reset' || lower === 'new session',
  };
}
