// Minimal zero-dependency decoder for AWS Bedrock Runtime EventStream binary framing
// (application/vnd.amazon.eventstream) -> standard Anthropic Messages SSE (text/event-stream).

const textDecoder = new TextDecoder();
const textEncoder = new TextEncoder();

const MIN_FRAME_LEN = 16;
const MAX_FRAME_LEN = 16 * 1024 * 1024;

interface EventStreamFrame {
  headers: Record<string, string>;
  payload: Uint8Array;
}

function parseHeaders(bytes: Uint8Array): Record<string, string> {
  const out: Record<string, string> = {};
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 0;

  while (pos < bytes.length) {
    const nameLen = bytes[pos++]!;
    if (pos + nameLen >= bytes.length) break;
    const name = textDecoder.decode(bytes.subarray(pos, pos + nameLen));
    pos += nameLen;
    const valType = bytes[pos++]!;

    switch (valType) {
      case 0: // bool_true
      case 1: // bool_false
        break;
      case 2: // byte
        pos += 1;
        break;
      case 3: // short
        pos += 2;
        break;
      case 4: // int
        pos += 4;
        break;
      case 5: // long
      case 8: // timestamp
        pos += 8;
        break;
      case 6: { // bytes
        if (pos + 2 > bytes.length) return out;
        const len = view.getUint16(pos, false);
        pos += 2 + len;
        break;
      }
      case 7: { // string
        if (pos + 2 > bytes.length) return out;
        const len = view.getUint16(pos, false);
        pos += 2;
        if (pos + len > bytes.length) return out;
        out[name] = textDecoder.decode(bytes.subarray(pos, pos + len));
        pos += len;
        break;
      }
      case 9: // uuid
        pos += 16;
        break;
      default:
        return out;
    }
  }
  return out;
}

export class BedrockEventStreamDecoder {
  private buf: Uint8Array = new Uint8Array(0);

  push(chunk: Uint8Array): EventStreamFrame[] {
    if (!chunk.length) return [];
    const combined = new Uint8Array(this.buf.length + chunk.length);
    combined.set(this.buf, 0);
    combined.set(chunk, this.buf.length);
    this.buf = combined;

    const frames: EventStreamFrame[] = [];
    while (this.buf.length >= 12) {
      const view = new DataView(this.buf.buffer, this.buf.byteOffset, this.buf.byteLength);
      const totalLen = view.getUint32(0, false);
      const headersLen = view.getUint32(4, false);
      if (totalLen < MIN_FRAME_LEN || totalLen > MAX_FRAME_LEN || 12 + headersLen + 4 > totalLen) {
        throw new Error(`invalid Bedrock EventStream frame (total=${totalLen}, headers=${headersLen})`);
      }
      if (this.buf.length < totalLen) break;

      const frame = this.buf.subarray(0, totalLen);
      const headers = parseHeaders(frame.subarray(12, 12 + headersLen));
      const payload = frame.slice(12 + headersLen, totalLen - 4);
      frames.push({ headers, payload });
      this.buf = this.buf.slice(totalLen);
    }
    return frames;
  }
}

export function frameToAnthropicSse(frame: EventStreamFrame): string | null {
  const msgType = frame.headers[":message-type"];
  if (msgType === "event" && frame.headers[":event-type"] === "chunk") {
    const raw = textDecoder.decode(frame.payload);
    const parsed = JSON.parse(raw) as { bytes?: string };
    if (typeof parsed.bytes !== "string") return null;
    const eventJson = Buffer.from(parsed.bytes, "base64").toString("utf8");
    let eventType = "message";
    try {
      const inner = JSON.parse(eventJson) as { type?: string };
      if (typeof inner.type === "string" && inner.type) eventType = inner.type;
    } catch {
      // Keep fallback event name if upstream chunk wasn't JSON.
    }
    return `event: ${eventType}\ndata: ${eventJson}\n\n`;
  }

  if (msgType === "exception" || msgType === "error") {
    const errType = frame.headers[":exception-type"] || frame.headers[":error-code"] || "bedrock_stream_error";
    const raw = textDecoder.decode(frame.payload);
    let message = raw || errType;
    try {
      const parsed = JSON.parse(raw) as { message?: string; Message?: string };
      message = parsed.message || parsed.Message || message;
    } catch {
      // Keep raw error text.
    }
    const payload = JSON.stringify({ type: "error", error: { type: errType, message } });
    return `event: error\ndata: ${payload}\n\n`;
  }

  return null;
}

export function createBedrockAnthropicSseTransform(): TransformStream<Uint8Array, Uint8Array> {
  const decoder = new BedrockEventStreamDecoder();
  return new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      for (const frame of decoder.push(chunk)) {
        const sse = frameToAnthropicSse(frame);
        if (sse) controller.enqueue(textEncoder.encode(sse));
      }
    },
  });
}

/** Encode a single AWS EventStream binary frame (used in unit tests). */
export function encodeEventStreamFrame(headers: Record<string, string>, payload: Uint8Array): Uint8Array {
  const headerChunks: Uint8Array[] = [];
  let headersLen = 0;
  for (const [k, v] of Object.entries(headers)) {
    const kb = textEncoder.encode(k);
    const vb = textEncoder.encode(v);
    const h = new Uint8Array(1 + kb.length + 1 + 2 + vb.length);
    h[0] = kb.length;
    h.set(kb, 1);
    h[1 + kb.length] = 7; // string
    new DataView(h.buffer).setUint16(2 + kb.length, vb.length, false);
    h.set(vb, 4 + kb.length);
    headerChunks.push(h);
    headersLen += h.length;
  }
  const totalLen = 12 + headersLen + payload.length + 4;
  const out = new Uint8Array(totalLen);
  const view = new DataView(out.buffer);
  view.setUint32(0, totalLen, false);
  view.setUint32(4, headersLen, false);
  view.setUint32(8, 0, false); // prelude CRC placeholder
  let offset = 12;
  for (const h of headerChunks) {
    out.set(h, offset);
    offset += h.length;
  }
  out.set(payload, offset);
  view.setUint32(totalLen - 4, 0, false); // message CRC placeholder
  return out;
}
