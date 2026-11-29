// Incremental SSE parsing and response reassembly for OpenAI Chat Completions,
// OpenAI Responses API, and Anthropic Messages API.

export interface SseEvent {
  event: string | null;
  data: string;
}

export class SseDecoder {
  private buf = "";
  private dec = new TextDecoder();

  push(chunk: Uint8Array): SseEvent[] {
    this.buf += this.dec.decode(chunk, { stream: true });
    return this.drain(false);
  }

  flush(): SseEvent[] {
    this.buf += this.dec.decode();
    return this.drain(true);
  }

  private drain(final: boolean): SseEvent[] {
    const out: SseEvent[] = [];
    const norm = this.buf.replace(/\r\n/g, "\n");
    const parts = norm.split("\n\n");
    const tail = parts.pop() ?? "";
    this.buf = final ? "" : tail;
    for (const block of parts) {
      const ev = parseBlock(block);
      if (ev) out.push(ev);
    }
    if (final && tail.trim()) {
      const ev = parseBlock(tail);
      if (ev) out.push(ev);
    }
    return out;
  }
}

function parseBlock(block: string): SseEvent | null {
  let event: string | null = null;
  const data: string[] = [];
  for (const line of block.split("\n")) {
    if (line.startsWith(":")) continue;
    if (line.startsWith("event:")) event = line.slice(6).trim();
    else if (line.startsWith("data:")) data.push(line.slice(5).replace(/^ /, ""));
  }
  if (!data.length && !event) return null;
  return { event, data: data.join("\n") };
}

type JsonObject = Record<string, unknown>;

function objectValue(value: unknown): JsonObject {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? (value as JsonObject) : {};
}

function stringValue(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

function numberValue(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

export interface Assembler {
  feed(ev: SseEvent): void;
  result(): Record<string, unknown>;
  error: string | null;
}

interface ChoiceAcc {
  index: number;
  role: string;
  content: string;
  reasoning: string;
  sawContent: boolean;
  tools: Map<number, { id: string; type: string; name: string; args: string }>;
  finish_reason: string | null;
}

export class OpenAIChatAssembler implements Assembler {
  error: string | null = null;
  private head: Record<string, unknown> = {};
  private choices = new Map<number, ChoiceAcc>();
  private usage: unknown = undefined;

  feed(ev: SseEvent): void {
    if (ev.data === "[DONE]" || !ev.data) return;
    let chunk: JsonObject;
    try {
      chunk = objectValue(JSON.parse(ev.data) as unknown);
    } catch {
      return;
    }
    const error = objectValue(chunk.error);
    if (Object.keys(error).length || typeof chunk.error === "string") {
      this.error = typeof chunk.error === "string" ? chunk.error : stringValue(error.message) ?? JSON.stringify(chunk.error);
      return;
    }
    if (!this.head.id) {
      this.head = { id: chunk.id, created: chunk.created, model: chunk.model, system_fingerprint: chunk.system_fingerprint };
    }
    if (chunk.usage !== undefined && chunk.usage !== null) this.usage = chunk.usage;
    const choices = Array.isArray(chunk.choices) ? chunk.choices : [];
    for (const rawChoice of choices) {
      const c = objectValue(rawChoice);
      const idx = numberValue(c.index) ?? 0;
      let acc = this.choices.get(idx);
      if (!acc) {
        acc = { index: idx, role: "assistant", content: "", reasoning: "", sawContent: false, tools: new Map(), finish_reason: null };
        this.choices.set(idx, acc);
      }
      const d = objectValue(c.delta);
      const role = stringValue(d.role);
      if (role) acc.role = role;
      const content = stringValue(d.content);
      if (content !== null) {
        acc.content += content;
        acc.sawContent = true;
      }
      const reasoning = stringValue(d.reasoning_content) ?? stringValue(d.reasoning);
      if (reasoning) acc.reasoning += reasoning;
      const toolCalls = Array.isArray(d.tool_calls) ? d.tool_calls : [];
      for (const rawToolCall of toolCalls) {
        const tc = objectValue(rawToolCall);
        const ti = numberValue(tc.index) ?? 0;
        let tool = acc.tools.get(ti);
        const fn = objectValue(tc.function);
        if (!tool) {
          tool = { id: stringValue(tc.id) ?? "", type: stringValue(tc.type) ?? "function", name: stringValue(fn.name) ?? "", args: "" };
          acc.tools.set(ti, tool);
        } else {
          const id = stringValue(tc.id);
          if (id) tool.id = id;
          const name = stringValue(fn.name);
          if (name) tool.name = name;
        }
        const args = stringValue(fn.arguments);
        if (args) tool.args += args;
      }
      const finish = stringValue(c.finish_reason);
      if (finish) acc.finish_reason = finish;
    }
  }

  result(): Record<string, unknown> {
    const choices = [...this.choices.values()]
      .sort((a, b) => a.index - b.index)
      .map((c) => {
        const message: Record<string, unknown> = { role: c.role, content: c.sawContent || !c.tools.size ? c.content : null };
        if (c.reasoning) message.reasoning_content = c.reasoning;
        if (c.tools.size) {
          message.tool_calls = [...c.tools.entries()]
            .sort((a, b) => a[0] - b[0])
            .map(([, t]) => ({ id: t.id, type: t.type, function: { name: t.name, arguments: t.args } }));
        }
        return { index: c.index, message, finish_reason: c.finish_reason };
      });
    const out: Record<string, unknown> = { ...this.head, object: "chat.completion", choices };
    if (this.usage !== undefined) out.usage = this.usage;
    return out;
  }
}

export class OpenAIResponsesAssembler implements Assembler {
  error: string | null = null;
  private finalResponse: Record<string, unknown> | null = null;
  private textParts: string[] = [];

  feed(ev: SseEvent): void {
    if (ev.data === "[DONE]" || !ev.data) return;
    let d: JsonObject;
    try {
      d = objectValue(JSON.parse(ev.data) as unknown);
    } catch {
      return;
    }
    const type = stringValue(d.type) ?? ev.event;
    if (type === "response.completed" || type === "response.incomplete" || type === "response.failed") {
      const resp = objectValue(d.response);
      if (Object.keys(resp).length) this.finalResponse = resp;
      if (type === "response.failed") {
        const errObj = objectValue(resp.error);
        this.error = stringValue(errObj.message) ?? "response failed";
      }
    } else if (type === "response.output_text.delta") {
      const delta = stringValue(d.delta);
      if (delta) this.textParts.push(delta);
    } else if (type === "error") {
      const errObj = objectValue(d.error);
      this.error = stringValue(errObj.message) ?? stringValue(d.message) ?? JSON.stringify(d);
    }
  }

  result(): Record<string, unknown> {
    if (this.finalResponse) return this.finalResponse;
    return {
      object: "response",
      output_text: this.textParts.join(""),
    };
  }
}

export class AnthropicAssembler implements Assembler {
  error: string | null = null;
  private message: Record<string, unknown> = { type: "message", role: "assistant", content: [] };
  private blocks: Record<string, unknown>[] = [];
  private partialJson = new Map<number, string>();

  feed(ev: SseEvent): void {
    let d: JsonObject;
    try {
      d = objectValue(JSON.parse(ev.data) as unknown);
    } catch {
      return;
    }
    const type = stringValue(d.type) ?? ev.event;
    if (type === "message_start" && d.message) {
      this.message = { ...objectValue(d.message), content: [] };
    } else if (type === "content_block_start") {
      const block = { ...objectValue(d.content_block) };
      if (block.type === "tool_use") block.input = {};
      const index = numberValue(d.index) ?? 0;
      this.blocks[index] = block;
    } else if (type === "content_block_delta") {
      const index = numberValue(d.index) ?? 0;
      const b = this.blocks[index] ?? (this.blocks[index] = { type: "text", text: "" });
      const delta = objectValue(d.delta);
      if (delta.type === "text_delta") {
        const text = stringValue(delta.text) ?? "";
        b.text = `${stringValue(b.text) ?? ""}${text}`;
      } else if (delta.type === "thinking_delta") {
        const thinking = stringValue(delta.thinking) ?? "";
        b.thinking = `${stringValue(b.thinking) ?? ""}${thinking}`;
      } else if (delta.type === "signature_delta") {
        b.signature = `${stringValue(b.signature) ?? ""}${stringValue(delta.signature) ?? ""}`;
      } else if (delta.type === "input_json_delta") {
        const partial = stringValue(delta.partial_json) ?? "";
        this.partialJson.set(index, (this.partialJson.get(index) ?? "") + partial);
      }
    } else if (type === "content_block_stop") {
      const index = numberValue(d.index) ?? 0;
      const b = this.blocks[index];
      if (b?.type === "tool_use") {
        const raw = this.partialJson.get(index) ?? "";
        try {
          b.input = raw ? JSON.parse(raw) : {};
        } catch {
          b.input = {};
          b._raw_input = raw;
        }
      }
    } else if (type === "message_delta") {
      if (d.delta) Object.assign(this.message, objectValue(d.delta));
      if (d.usage) this.message.usage = { ...objectValue(this.message.usage), ...objectValue(d.usage) };
    } else if (type === "error") {
      const error = objectValue(d.error);
      this.error = stringValue(error.message) ?? JSON.stringify(d.error ?? d);
    }
  }

  result(): Record<string, unknown> {
    return { ...this.message, content: this.blocks.filter(Boolean) };
  }
}

export type GatewayEndpoint = "chat_completions" | "responses" | "messages";

export function assemblerFor(endpoint: GatewayEndpoint): Assembler {
  if (endpoint === "messages") return new AnthropicAssembler();
  if (endpoint === "responses") return new OpenAIResponsesAssembler();
  return new OpenAIChatAssembler();
}
