// Pi owns persistence and summary generation. Use its canonical preparation (not
// transcript slicing) so edits, branches, prior summaries and tool pairs survive.
import { pathToFileURL } from "node:url";
const MIN_LIMIT = 100_000, MAX_LIMIT = 10_000_000;
const validLimit = (l: any) => l && Number.isInteger(l.tokens) && l.tokens >= MIN_LIMIT && l.tokens <= MAX_LIMIT
  && (l.model == null || typeof l.model === "string") && (l.session == null || typeof l.session === "string") && (l.since == null || Number.isFinite(l.since));
export function installCompaction(pi: any, initial: any = {}) {
  let percent = Number.isInteger(initial.compactPercent) ? initial.compactPercent : 85;
  let keep = Number.isInteger(initial.keepRecentTokens) ? initial.keepRecentTokens : 20000;
  // Oldest first; the newest matching /autocompact limit wins.
  let limits: any[] = Array.isArray(initial.compactLimits) ? initial.compactLimits.filter(validLimit) : [];
  let failure: string | undefined;
  let api: any;
  let working = false;
  async function load() {
    if (!api) {
      if (!process.env.PUI_PI_SDK) throw new Error("Pi SDK path missing");
      api = await import(new URL("./core/compaction/compaction.js", pathToFileURL(process.env.PUI_PI_SDK)).href);
      if (typeof api.prepareCompaction !== "function" || typeof api.compact !== "function") throw new Error("Unsupported Pi compaction API");
    }
    return api;
  }
  /** Token limit for this chat and model, or undefined when the percentage applies. */
  const limitTokens = (ctx: any, model: any = ctx.model): number | undefined => {
    const window = model?.contextWindow;
    if (!limits.length || !(window > 0)) return;
    const id = ctx.sessionManager?.getSessionId?.();
    const created = Date.parse(ctx.sessionManager?.getHeader?.()?.timestamp ?? "");
    const match = limits.findLast((l: any) => l.tokens < window
      && (l.model == null || l.model === `${model.provider}/${model.id}`)
      && ((l.session == null && l.since == null) || (l.session != null && l.session === id) || (l.since != null && created >= l.since)));
    // Same ceiling as the percentage setting: leave room for the summary request.
    return match && Math.min(match.tokens, Math.floor(window * 0.95));
  };
  const threshold = (ctx: any, window: number) => limitTokens(ctx) ?? window * percent / 100;
  const status = (ctx: any, model?: any) => ctx.ui.setStatus("pui-compaction", JSON.stringify({ percent, limitTokens: limitTokens(ctx, model) ?? null, keepRecentTokens: keep, working, error: failure ?? null }));
  const update = (next: any, ctx: any) => {
    if (!Number.isInteger(next.compactPercent) || next.compactPercent < 50 || next.compactPercent > 95 || !Number.isInteger(next.keepRecentTokens) || next.keepRecentTokens < 1000 || next.keepRecentTokens > 200000) throw new Error("Invalid compaction settings");
    const nextLimits = next.compactLimits ?? [];
    if (!Array.isArray(nextLimits) || !nextLimits.every(validLimit)) throw new Error("Invalid auto-compact limits");
    limits = nextLimits;
    percent = next.compactPercent; keep = next.keepRecentTokens; status(ctx);
  };
  pi.on("session_start", async (_e: any, ctx: any) => { try { await load(); failure = undefined; } catch { failure = "Compaction override unavailable for this Pi install; Pi defaults remain active."; } status(ctx); });
  pi.on("model_select", (e: any, ctx: any) => status(ctx, e.model));
  async function summarize(ctx: any, entries: any[], signal: any, instructions?: string) {
    const model = ctx.model; if (!model) return;
    const limit = threshold(ctx, model.contextWindow), retained = keep;
    const sdk = await load();
    const preparation = sdk.prepareCompaction(entries, { enabled: true, reserveTokens: Math.ceil(model.contextWindow - limit), keepRecentTokens: Math.min(retained, Math.floor(limit / 2)) });
    if (!preparation) return;
    // Registry stream preserves provider-specific auth and registered providers.
    const result = await sdk.compact(preparation, model, undefined, undefined, instructions, signal, ctx.thinkingLevel,
      (m: any, context: any, options: any) => ctx.modelRegistry.streamSimple(m, context, options));
    signal?.throwIfAborted();
    if (!result.summary?.trim()) throw new Error("Empty compaction summary was not persisted");
    return result;
  }
  pi.on("session_before_compact", async (e: any, ctx: any) => {
    try { await load(); } catch { return; }
    const usage = ctx.getContextUsage();
    if (e.reason === "threshold" && (usage?.tokens == null || usage.tokens <= threshold(ctx, usage.contextWindow))) return { cancel: true };
    const result = await summarize(ctx, e.branchEntries, e.signal, e.customInstructions);
    if (result) return { compaction: result };
  });
  pi.on("turn_end", async (e: any, ctx: any) => {
    if (e.outcome !== "completed" || ctx.signal?.aborted || e.entries?.length) return;
    const usage = ctx.getContextUsage();
    if (usage?.tokens == null || usage.tokens <= threshold(ctx, usage.contextWindow)) return;
    try { await load(); } catch { return; }
    working = true; status(ctx);
    try {
      const result = await summarize(ctx, ctx.sessionManager.getBranch(), ctx.signal);
      if (result) return { entries: [{ type: "compaction", summary: result.summary, firstKeptEntryId: result.firstKeptEntryId, details: result.details, usage: result.usage }] };
    } finally { working = false; status(ctx); }
  });
  return { update };
}
