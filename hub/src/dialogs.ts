// Protocol-compatible Pui approval & `pui_ask_questions` v1 parser + Slack Block Kit builders.

export const ALWAYS_ALLOW_LABEL = 'Always allow this exact action (this chat)';

export interface ParsedApproval {
  id: string;
  title: string;
  explanation: string;
  args: Record<string, unknown>;
  supportsAlways: boolean;
}

export interface QuestionChoice {
  label: string;
  description?: string;
}

export interface QuestionItem {
  id: string;
  question: string;
  options: QuestionChoice[];
  multiSelect?: boolean;
}

export interface ParsedQuestionsRequest {
  dialogId: string;
  version: number;
  request_id: string;
  questions: QuestionItem[];
}

export function parseApprovalDialog(dialog: Record<string, unknown>): ParsedApproval | null {
  const id = typeof dialog.id === 'string' ? dialog.id : '';
  const method = typeof dialog.method === 'string' ? dialog.method : '';
  const fullTitle = typeof dialog.title === 'string' ? dialog.title : '';
  if (!id) return null;

  let title = '';
  let body = '';
  let supportsAlways = false;

  if (method === 'confirm') {
    const message = typeof dialog.message === 'string' ? dialog.message : '';
    const suffix = '\n\nApprove this call only.';
    if (!message.endsWith(suffix)) return null;
    title = fullTitle;
    body = message.slice(0, -suffix.length);
  } else if (method === 'select') {
    const opts = Array.isArray(dialog.options) ? dialog.options : [];
    if (
      opts.length !== 3 ||
      opts[0] !== 'Allow once' ||
      opts[1] !== ALWAYS_ALLOW_LABEL ||
      opts[2] !== 'Deny'
    ) {
      return null;
    }
    const sep = fullTitle.indexOf('\n\n');
    if (sep < 0) return null;
    const suffix = '\n\nApprove this exact action.';
    const rawBody = fullTitle.slice(sep + 2);
    if (!rawBody.endsWith(suffix)) return null;
    title = fullTitle.slice(0, sep);
    body = rawBody.slice(0, -suffix.length);
    supportsAlways = true;
  } else {
    return null;
  }

  if (!title.startsWith('Allow ') || !title.endsWith('?')) {
    return null;
  }
  const brace = body.indexOf('{');
  if (brace < 0) return null;
  try {
    const parsed = JSON.parse(body.slice(brace));
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      return null;
    }
    return {
      id,
      title,
      explanation: body.slice(0, brace).trim(),
      args: parsed as Record<string, unknown>,
      supportsAlways,
    };
  } catch {
    return null;
  }
}

export function buildApprovalResponse(
  approval: ParsedApproval,
  decision: 'allow_once' | 'allow_always' | 'deny',
): Record<string, unknown> {
  if (approval.supportsAlways) {
    if (decision === 'allow_always') return { value: ALWAYS_ALLOW_LABEL };
    if (decision === 'allow_once') return { value: 'Allow once' };
    return { value: 'Deny' };
  }
  return { confirmed: decision !== 'deny' };
}

export function parseQuestionsDialog(
  dialog: Record<string, unknown>,
): ParsedQuestionsRequest | null {
  const dialogId = typeof dialog.id === 'string' ? dialog.id : '';
  if (!dialogId || dialog.method !== 'input' || dialog.title !== 'Pui questions') {
    return null;
  }
  const payload = typeof dialog.placeholder === 'string' ? dialog.placeholder : '';
  if (!payload || payload.length > 400_000) {
    return null;
  }
  try {
    const parsed = JSON.parse(payload) as Partial<ParsedQuestionsRequest>;
    if (
      parsed.version !== 1 ||
      typeof parsed.request_id !== 'string' ||
      !Array.isArray(parsed.questions) ||
      parsed.questions.length === 0
    ) {
      return null;
    }
    return {
      dialogId,
      version: parsed.version,
      request_id: parsed.request_id,
      questions: parsed.questions,
    };
  } catch {
    return null;
  }
}

export interface QuestionAnswerEntry {
  id: string;
  answer: string;
  selections: string[];
  custom: boolean;
  skipped: boolean;
}

export function buildQuestionsResponseValue(
  request: ParsedQuestionsRequest,
  answersById: Record<string, { selections: string[]; skipped?: boolean }>,
  cancelled = false,
): { value: string } {
  const answers: QuestionAnswerEntry[] = request.questions.map((q) => {
    const entry = answersById[q.id];
    const selections = entry?.selections ?? [];
    const skipped = Boolean(entry?.skipped) || selections.length === 0;
    return {
      id: q.id,
      answer: selections.join(', '),
      selections,
      custom: false,
      skipped,
    };
  });
  return {
    value: JSON.stringify({
      version: 1,
      request_id: request.request_id,
      cancelled,
      answers,
    }),
  };
}

// ---- Slack Block Kit builders ----

export type SlackDialogActionPayload =
  | {
      kind: 'approval';
      dialogId: string;
      decision: 'allow_once' | 'allow_always' | 'deny';
    }
  | {
      kind: 'question_choice';
      dialogId: string;
      questionId: string;
      choiceIndex: number; // -1 = skip, -2 = cancel
    }
  | {
      kind: 'generic_confirm';
      dialogId: string;
      confirmed: boolean;
    }
  | {
      kind: 'generic_select';
      dialogId: string;
      optionIndex: number;
    };

function truncate(text: string, max: number): string {
  return text.length <= max ? text : `${text.slice(0, max - 1)}…`;
}

export function buildApprovalBlocks(
  approval: ParsedApproval,
  ownerSlackUserId: string,
): Record<string, unknown>[] {
  const argsPreview = truncate(JSON.stringify(approval.args, null, 2), 1800);
  const lines = [`*${approval.title}*`];
  if (approval.explanation) lines.push(approval.explanation);
  lines.push(`\`\`\`\n${argsPreview}\n\`\`\``);

  const elements: Record<string, unknown>[] = [
    {
      type: 'button',
      style: 'primary',
      text: { type: 'plain_text', text: 'Allow once' },
      action_id: `pui_approval_once_${approval.id.slice(0, 16)}`,
      value: JSON.stringify({
        kind: 'approval',
        dialogId: approval.id,
        decision: 'allow_once',
      } satisfies SlackDialogActionPayload),
    },
  ];

  if (approval.supportsAlways) {
    elements.push({
      type: 'button',
      text: { type: 'plain_text', text: 'Always allow (chat)' },
      action_id: `pui_approval_always_${approval.id.slice(0, 16)}`,
      value: JSON.stringify({
        kind: 'approval',
        dialogId: approval.id,
        decision: 'allow_always',
      } satisfies SlackDialogActionPayload),
    });
  }

  elements.push({
    type: 'button',
    style: 'danger',
    text: { type: 'plain_text', text: 'Deny' },
    action_id: `pui_approval_deny_${approval.id.slice(0, 16)}`,
    value: JSON.stringify({
      kind: 'approval',
      dialogId: approval.id,
      decision: 'deny',
    } satisfies SlackDialogActionPayload),
  });

  return [
    {
      type: 'section',
      text: { type: 'mrkdwn', text: lines.join('\n') },
    },
    {
      type: 'actions',
      block_id: `pui_dialog_${approval.id.slice(0, 24)}`,
      elements,
    },
    {
      type: 'context',
      elements: [
        {
          type: 'mrkdwn',
          text: `Only <@${ownerSlackUserId}> can approve or deny this action (also synced with Pui Desktop & Mobile).`,
        },
      ],
    },
  ];
}

export function buildQuestionBlocks(
  request: ParsedQuestionsRequest,
  stepIndex: number,
  ownerSlackUserId: string,
): Record<string, unknown>[] {
  const q = request.questions[stepIndex];
  const header =
    request.questions.length > 1
      ? `*Question ${stepIndex + 1} of ${request.questions.length}:* ${q.question}`
      : `*Agent question:* ${q.question}`;

  const descLines = q.options
    .map((opt, idx) =>
      opt.description ? `${idx + 1}. *${opt.label}* — ${opt.description}` : `${idx + 1}. *${opt.label}*`,
    )
    .join('\n');

  const blocks: Record<string, unknown>[] = [
    {
      type: 'section',
      text: {
        type: 'mrkdwn',
        text: descLines ? `${header}\n\n${truncate(descLines, 2200)}` : header,
      },
    },
  ];

  // Slack allows up to 5 buttons per actions block.
  const buttons: Record<string, unknown>[] = q.options.map((opt, idx) => ({
    type: 'button',
    ...(idx === 0 ? { style: 'primary' } : {}),
    text: { type: 'plain_text', text: truncate(opt.label, 72) },
    action_id: `pui_q_${request.dialogId.slice(0, 12)}_${stepIndex}_${idx}`,
    value: JSON.stringify({
      kind: 'question_choice',
      dialogId: request.dialogId,
      questionId: q.id,
      choiceIndex: idx,
    } satisfies SlackDialogActionPayload),
  }));

  buttons.push(
    {
      type: 'button',
      text: { type: 'plain_text', text: 'Skip' },
      action_id: `pui_q_${request.dialogId.slice(0, 12)}_${stepIndex}_skip`,
      value: JSON.stringify({
        kind: 'question_choice',
        dialogId: request.dialogId,
        questionId: q.id,
        choiceIndex: -1,
      } satisfies SlackDialogActionPayload),
    },
    {
      type: 'button',
      style: 'danger',
      text: { type: 'plain_text', text: 'Cancel' },
      action_id: `pui_q_${request.dialogId.slice(0, 12)}_${stepIndex}_cancel`,
      value: JSON.stringify({
        kind: 'question_choice',
        dialogId: request.dialogId,
        questionId: q.id,
        choiceIndex: -2,
      } satisfies SlackDialogActionPayload),
    },
  );

  for (let i = 0; i < buttons.length; i += 5) {
    blocks.push({
      type: 'actions',
      elements: buttons.slice(i, i + 5),
    });
  }

  blocks.push({
    type: 'context',
    elements: [
      {
        type: 'mrkdwn',
        text: `Only <@${ownerSlackUserId}> can answer (synced with Pui Desktop & Mobile).`,
      },
    ],
  });

  return blocks;
}

export function buildGenericDialogBlocks(
  dialog: Record<string, unknown>,
  ownerSlackUserId: string,
): Record<string, unknown>[] {
  const id = String(dialog.id || '');
  const method = String(dialog.method || '');
  const title = String(dialog.title || 'Agent request');
  const message = String(dialog.message || '');
  const options = Array.isArray(dialog.options)
    ? dialog.options.filter((o): o is string => typeof o === 'string')
    : [];

  const text = message ? `*${title}*\n${truncate(message, 2200)}` : `*${title}*`;
  const elements: Record<string, unknown>[] = [];

  if (method === 'select' && options.length > 0) {
    options.slice(0, 5).forEach((opt, idx) => {
      elements.push({
        type: 'button',
        ...(idx === 0 ? { style: 'primary' } : {}),
        text: { type: 'plain_text', text: truncate(opt, 72) },
        action_id: `pui_sel_${id.slice(0, 14)}_${idx}`,
        value: JSON.stringify({
          kind: 'generic_select',
          dialogId: id,
          optionIndex: idx,
        } satisfies SlackDialogActionPayload),
      });
    });
  } else {
    elements.push(
      {
        type: 'button',
        style: 'primary',
        text: { type: 'plain_text', text: 'Confirm' },
        action_id: `pui_cfm_yes_${id.slice(0, 14)}`,
        value: JSON.stringify({
          kind: 'generic_confirm',
          dialogId: id,
          confirmed: true,
        } satisfies SlackDialogActionPayload),
      },
      {
        type: 'button',
        style: 'danger',
        text: { type: 'plain_text', text: 'Cancel' },
        action_id: `pui_cfm_no_${id.slice(0, 14)}`,
        value: JSON.stringify({
          kind: 'generic_confirm',
          dialogId: id,
          confirmed: false,
        } satisfies SlackDialogActionPayload),
      },
    );
  }

  return [
    { type: 'section', text: { type: 'mrkdwn', text } },
    { type: 'actions', elements },
    {
      type: 'context',
      elements: [{ type: 'mrkdwn', text: `Only <@${ownerSlackUserId}> can respond.` }],
    },
  ];
}

export function buildResolvedDialogBlocks(summary: string): Record<string, unknown>[] {
  return [
    {
      type: 'context',
      elements: [{ type: 'mrkdwn', text: summary }],
    },
  ];
}
