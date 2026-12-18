// Keep the SDK transport separate from stdio so that the policy can be
// exercised with a synthetic stream and no account or outbound request.
import type { Agent, Cursor } from "@cursor/sdk";

type Adapter = { Agent: typeof Agent; Cursor: typeof Cursor };
type Emit = (frame: unknown) => void;

export async function perform(value: unknown, sdk: Adapter, emit: Emit, signal?: AbortSignal) {
  if (signal?.aborted || typeof value !== "string" || Buffer.byteLength(value) > 1_048_576) throw new Error();
  const { key, model, prompt, version, operation } = JSON.parse(value);
  if (version !== 1 || typeof key !== "string" || !key) throw new Error();
  if (operation === "models") {
    const models = await sdk.Cursor.models.list({apiKey:key});
    emit({version: 1, models: models.map(m => m.id)});
    return;
  }
  if (operation !== undefined || typeof model !== "string" || !model || /^(auto|default)$/i.test(model) ||
      !prompt?.schema || typeof prompt.prompt !== "string" || typeof prompt.system !== "string" ||
      !Number.isSafeInteger(prompt.max_tokens) || prompt.max_tokens <= 0) throw new Error();

  const agent = await sdk.Agent.create({
    apiKey: key, model: { id: model, maxMode: false },
    tools: [], agents: {}, mcpServers: {}, systemPrompt: prompt.system,
    local: {
      cwd: process.cwd(), dirs: [], settingSources: [], loadParentRules: false,
      enableAgentRetries: false, autoReview: false,
      onToolApproval: async () => ({ kind: "rejected", reason: "Tools require the Conflux broker", interrupt: true })
    }
  });
  try {
    signal?.throwIfAborted();
    const run = await agent.send(prompt.prompt, {
      limits: { maxSteps: 1, maxOutputTokens: prompt.max_tokens }, outputSchema: prompt.schema
    });
    let interrupted = false;
    const stop = () => {
      if (interrupted) return;
      interrupted = true;
      void run.cancel().catch(() => {});
    };
    process.once("SIGTERM", stop);
    signal?.addEventListener("abort", stop, {once:true});
    if (signal?.aborted) stop();
    try {
      let bytes = 0;
      for await (const event of run.stream()) {
        if (interrupted || event.type === "tool_call" || event.type === "task" || event.type === "request" ||
            (event.type === "system" && (event.tools?.length || (event.model?.id && event.model.id !== model)))) {
          throw new Error();
        }
        if (event.type === "assistant") {
          for (const block of event.message.content) {
            if (block.type !== "text") throw new Error();
            bytes += Buffer.byteLength(block.text);
            if (bytes > 1_048_576) throw new Error();
            emit({delta: block.text});
          }
        }
      }
      const r = await run.wait();
      if (interrupted || r.status !== "finished" || (r.model?.id && r.model.id !== model) ||
          r.structuredOutput === undefined) throw new Error();
      const text = JSON.stringify(r.structuredOutput);
      if (Buffer.byteLength(text) > 1_048_576) throw new Error();
      emit({text, input: r.usage?.inputTokens ?? 0, output: r.usage?.outputTokens ?? 0, millis: r.durationMs ?? 0});
    } catch {
      if (!interrupted) await run.cancel().catch(() => {});
      throw new Error();
    } finally {
      process.off("SIGTERM",stop);
      signal?.removeEventListener("abort",stop);
    }
  } finally {
    agent.close();
  }
}
