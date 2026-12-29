// tau's sidecar: Claude through the Agent SDK, under the user's Claude login.
//
// Claude Code's own tools are off but WebSearch and WebFetch, each asked of tau first, and
// so are the user's settings, hooks and MCP servers: the other tools are tau's, and calling
// one asks tau (in Rust) to run it. Tau sees and decides every side effect.
//
// JSON lines (see crates/host/src/claude.rs). In, on stdin:
//   { type: "turn", prompt, cwd, model, system, tools: [{ name, description, input_schema }], web: [name], resume }
//   { type: "tool_result", id, output, image: { mimeType, data } | null, error }
//   { type: "web_verdict", id, allow, why }
//   { type: "interrupt" }
//   { type: "models", cwd }: the models the user's login can use
// Out, on stdout:
//   { type: "session", session }  { type: "text", text }  { type: "thinking", text }  { type: "tool_call", id, name, input }
//   { type: "web_call", id, name, input }: one of Claude Code's web tools, to allow or refuse
//   { type: "web_result", id, output, error }: what it found
//   { type: "usage", context, written }  { type: "done", error }  { type: "alive" }: still at it
//   { type: "models", models: [{ value, resolved, name, about }] }
// Anything else it has to say goes to stderr.

import { createInterface } from "node:readline";
import { createSdkMcpServer, query, tool } from "@anthropic-ai/claude-agent-sdk";
import { z } from "zod";

const SERVER = "tau";
const emit = (event) => {
  if (process.env.TAU_DEBUG) console.error("→", JSON.stringify(event).slice(0, 200));
  process.stdout.write(JSON.stringify(event) + "\n");
};

const waiting = new Map(); // tool call id → resolve
const verdicts = new Map(); // web call id → resolve
const WEB = ["WebSearch", "WebFetch"];
let nextCall = 0;
let running = null; // the turn's Query
let stopping = false;

/// Tau's tools, as the SDK has them: each call is handed to tau, and its answer awaited.
function server(tools) {
  const defined = tools.map((t) =>
    tool(
      t.name,
      t.description,
      z.fromJSONSchema(t.input_schema).shape,
      async (input) => {
        const id = String(++nextCall);
        emit({ type: "tool_call", id, name: t.name, input });
        const { output, image, error } = await new Promise((resolve) => waiting.set(id, resolve));
        const content = [{ type: "text", text: output }];
        if (image) content.push({ type: "image", ...image });
        return { content, isError: !!error };
      },
      { alwaysLoad: true },
    ),
  );
  return createSdkMcpServer({ name: SERVER, version: "1.0.0", tools: defined });
}

async function asked(name, input, toolUseID) {
  emit({ type: "web_call", id: toolUseID, name, input });
  const { allow, why } = await new Promise((resolve) => verdicts.set(toolUseID, resolve));
  return allow ? { behavior: "allow", updatedInput: input } : { behavior: "deny", message: why || "refused" };
}

function said(content) {
  if (typeof content === "string") return content;
  return (content ?? []).map((b) => (b.type === "text" ? b.text : `[${b.type}]`)).join("\n");
}

async function turn({ prompt, cwd, model, system, tools, web, resume }) {
  stopping = false;
  const ours = (name) => name.startsWith(`mcp__${SERVER}__`);
  const webs = (web ?? []).filter((name) => WEB.includes(name));
  const watched = new Set();
  const options = {
    cwd,
    model,
    resume: resume ?? undefined,
    systemPrompt: system,
    // Of Claude Code's tools only the web ones tau allows, and nothing of the user's: no settings, hooks, CLAUDE.md or MCP servers.
    tools: webs,
    settingSources: [],
    strictMcpConfig: true,
    mcpServers: { [SERVER]: server(tools) },
    // Tau's tools are allowed here, not in allowedTools, which would skip this.
    canUseTool: async (name, input, { toolUseID }) => {
      if (ours(name)) return { behavior: "allow", updatedInput: input };
      if (webs.includes(name)) {
        watched.add(toolUseID);
        return asked(name, input, toolUseID);
      }
      return { behavior: "deny", message: "Only tau's tools." };
    },
    includePartialMessages: true,
    env: { ...process.env, CLAUDE_AGENT_SDK_CLIENT_APP: "tau/0.1.0" },
  };
  // Tools of our own need the prompt as a stream.
  async function* prompted() {
    yield { type: "user", message: { role: "user", content: prompt }, parent_tool_use_id: null, session_id: resume ?? "" };
  }
  let context = 0;
  let ended = false;
  const done = (error) => {
    if (ended) return;
    ended = true;
    emit({ type: "done", error: stopping ? null : error });
  };
  try {
    running = query({ prompt: prompted(), options });
    let told = false;
    let beat = 0;
    for await (const m of running) {
      if (Date.now() - beat > 15000) {
        beat = Date.now();
        emit({ type: "alive" });
      }
      if (m.session_id && !told) {
        told = true;
        emit({ type: "session", session: m.session_id });
      }
      if (m.type === "user" && Array.isArray(m.message?.content)) {
        for (const b of m.message.content) {
          if (b.type !== "tool_result" || !watched.delete(b.tool_use_id)) continue;
          emit({ type: "web_result", id: b.tool_use_id, output: said(b.content), error: !!b.is_error });
        }
      } else if (m.type === "stream_event") {
        const e = m.event;
        if (e.type === "message_start") {
          const u = e.message?.usage ?? {};
          context = (u.input_tokens ?? 0) + (u.cache_read_input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0);
        } else if (e.type === "content_block_start" && ["thinking", "redacted_thinking"].includes(e.content_block?.type)) {
          emit({ type: "thinking", text: e.content_block.thinking ?? "" });
        } else if (e.type === "content_block_delta" && e.delta?.type === "text_delta") {
          emit({ type: "text", text: e.delta.text });
        } else if (e.type === "content_block_delta" && e.delta?.type === "thinking_delta") {
          emit({ type: "thinking", text: e.delta.thinking ?? "" });
        }
      } else if (m.type === "result") {
        emit({ type: "usage", context, written: m.usage?.output_tokens ?? 0 });
        // A failure can come as a "success" marked an error (a model that isn't there, say), its why in `result`.
        const failed = m.subtype !== "success" || m.is_error;
        done(failed ? (m.errors ?? []).join("\n") || m.result || m.subtype : null);
      }
    }
  } catch (e) {
    done(String(e?.message ?? e));
  } finally {
    done(null);
    running = null;
    // Calls still waiting won't be answered.
    for (const resolve of waiting.values()) resolve({ output: "stopped", error: true });
    waiting.clear();
    for (const resolve of verdicts.values()) resolve({ allow: false, why: "stopped" });
    verdicts.clear();
  }
}

/// The models the user's login can use: asked of a session that's never given a prompt.
async function models({ cwd }) {
  let release;
  const held = new Promise((resolve) => (release = resolve));
  async function* never() {
    await held;
  }
  try {
    const q = query({ prompt: never(), options: { cwd, tools: [], settingSources: [], strictMcpConfig: true } });
    const list = await q.supportedModels();
    release();
    emit({ type: "models", models: list.map((m) => ({ value: m.value, resolved: m.resolvedModel ?? null, name: m.displayName, about: m.description })) });
  } catch (e) {
    release();
    console.error(`couldn't list the models: ${e?.message ?? e}`);
    emit({ type: "models", models: [] });
  }
}

const lines = createInterface({ input: process.stdin });
lines.on("line", (line) => {
  if (!line.trim()) return;
  let req;
  try {
    req = JSON.parse(line);
  } catch {
    return console.error(`unreadable request: ${line}`);
  }
  if (process.env.TAU_DEBUG) console.error("←", line.slice(0, 200));
  if (req.type === "turn") turn(req);
  else if (req.type === "models") models(req);
  else if (req.type === "tool_result") {
    waiting.get(req.id)?.({ output: req.output, image: req.image, error: req.error });
    waiting.delete(req.id);
  } else if (req.type === "web_verdict") {
    verdicts.get(req.id)?.({ allow: req.allow, why: req.why });
    verdicts.delete(req.id);
  } else if (req.type === "interrupt" && running) {
    stopping = true;
    running.interrupt().catch(() => {});
  }
});
lines.on("close", () => process.exit(0));
