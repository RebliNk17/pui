// Retry after a failed response: send the same request again, with no new user message.
// Pi can only start a run from a message, so a hidden marker starts it and is then left
// out of every request, together with the failed response it replaces.
export const RETRY_MARKER = "pui-retry";

const failed = (m: any) => m?.role === "assistant" && (m.stopReason === "error" || m.stopReason === "aborted");
const marker = (m: any) => m?.role === "custom" && m.customType === RETRY_MARKER;

/** The conversation as it was before the failure, or undefined when nothing changes. */
export function withoutRetries(messages: any[]): any[] | undefined {
  if (!messages.some(marker)) return undefined;
  const out: any[] = [];
  for (const message of messages) {
    if (!marker(message)) { out.push(message); continue; }
    // System patches may sit between the failure and the marker; they stay in place.
    let i = out.length - 1;
    while (i >= 0 && (out[i].role === "system" || failed(out[i]))) {
      if (failed(out[i])) out.splice(i, 1);
      i--;
    }
    // Never end a request on a finished answer; the marker's text is the safe fallback.
    if (i < 0 || out[i].role === "assistant") out.push(message);
  }
  return out;
}

export function installRetry(pi: any): void {
  if (typeof pi?.registerCommand !== "function") return;
  pi.registerCommand("pui-retry", {
    description: "Send the request that failed again",
    handler: (_args: string, ctx: any) => {
      // The host checks too, but a late or repeated click must never start a second run.
      if (!ctx.isIdle()) return;
      const last = [...ctx.sessionManager.getBranch()].reverse()
        .find((e: any) => (e.type === "message" && e.message?.role !== "system") || (e.type === "custom_message" && e.customType !== RETRY_MARKER));
      if (!failed(last?.message)) {
        ctx.ui.notify("Nothing to retry: the last response did not fail.", "warning");
        return;
      }
      pi.sendMessage(
        { customType: RETRY_MARKER, content: "Continue responding to the user's previous request.", display: false },
        { triggerTurn: true },
      );
    },
  });
  // This hook sees system messages in place, so the cached prefix stays identical.
  pi.on("context_with_system", (event: any) => {
    const messages = withoutRetries(event.messages);
    return messages ? { messages } : undefined;
  });
}
