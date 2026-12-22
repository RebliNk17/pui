// One-shot, app-level model catalog: the models Pi itself considers available
// from ~/.pi/agent (auth.json, models.json, settings.json). Metadata only: no
// credentials are printed and no model is called. Independent of any chat.
import { pathToFileURL } from "node:url";

const text = value => String(value ?? "").slice(0, 200);
const number = value => (typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null);
try {
  const sdk = await import(pathToFileURL(process.argv.at(-1)).href);
  const runtime = await sdk.ModelRuntime.create();
  try {
    const registry = new sdk.ModelRegistry(runtime);
    const models = registry.getAvailable().map(model => ({
      id: text(model.id),
      name: text(model.name || model.id),
      provider: text(model.provider),
      contextWindow: number(model.contextWindow) ?? 0,
      maxTokens: number(model.maxTokens) ?? 0,
      reasoning: Boolean(model.reasoning),
      input: Array.isArray(model.input) ? model.input.filter(kind => typeof kind === "string").slice(0, 8) : [],
      cost: {
        input: number(model.cost?.input),
        output: number(model.cost?.output),
        cacheRead: number(model.cost?.cacheRead),
        cacheWrite: number(model.cost?.cacheWrite),
      },
      thinkingFormat: typeof model.compat?.thinkingFormat === "string" ? text(model.compat.thinkingFormat) : null,
      ...(typeof model.label === "string" && model.label ? { label: text(model.label) } : {}),
      ...(typeof model.rank === "number" && Number.isFinite(model.rank) ? { rank: Math.trunc(model.rank) } : {}),
    }));
    process.stdout.write(JSON.stringify({ models }));
  } finally {
    // The catalog is already on stdout; a cleanup failure must not append an error record.
    await Promise.resolve(runtime.dispose?.() ?? runtime.settleCredentialWrites?.()).catch(() => {});
  }
} catch {
  process.stdout.write(JSON.stringify({ error: "Pi's model catalog could not be loaded." }));
}
