export function replaceSecrets(text: string, secrets: string[]): string {
  let out = text;
  for (const secret of secrets) {
    if (secret && secret.length >= 4) {
      out = out.split(secret).join("[redacted]");
    }
  }
  return out;
}

export function scrubSecrets<T>(value: T, secrets: string[]): T {
  if (!secrets.length || value === null || value === undefined) return value;
  if (typeof value === "string") return replaceSecrets(value, secrets) as T;
  if (Array.isArray(value)) return value.map((item) => scrubSecrets(item, secrets)) as T;
  if (typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value as Record<string, unknown>).map(([key, item]) => [
      replaceSecrets(key, secrets),
      scrubSecrets(item, secrets),
    ]),
  ) as T;
}

/** Redact secrets from a streamed UTF-8 response without losing matches split across chunks. */
export class SecretStreamRedactor {
  private readonly decoder = new TextDecoder();
  private readonly encoder = new TextEncoder();
  private readonly secrets: string[];
  private readonly maxLen: number;
  private pending = "";

  constructor(secrets: string | string[]) {
    const list = Array.isArray(secrets) ? secrets : [secrets];
    this.secrets = list.filter((s) => s.length >= 4);
    this.maxLen = this.secrets.reduce((m, s) => Math.max(m, s.length), 0);
  }

  push(chunk: Uint8Array): Uint8Array {
    return this.emit(this.decoder.decode(chunk, { stream: true }), false);
  }

  flush(): Uint8Array {
    return this.emit(this.decoder.decode(), true);
  }

  private emit(text: string, final: boolean): Uint8Array {
    const joined = this.pending + text;
    if (!this.secrets.length || final) {
      this.pending = "";
      return this.encoder.encode(replaceSecrets(joined, this.secrets));
    }
    let splitAt = Math.max(0, joined.length - (this.maxLen - 1));
    for (const secret of this.secrets) {
      const searchFrom = Math.max(0, splitAt - secret.length + 1);
      for (
        let start = joined.indexOf(secret, searchFrom);
        start >= 0 && start < splitAt;
        start = joined.indexOf(secret, start + 1)
      ) {
        if (start + secret.length > splitAt) {
          splitAt = Math.min(splitAt, start);
          break;
        }
      }
    }
    const complete = joined.slice(0, splitAt);
    this.pending = joined.slice(splitAt);
    return this.encoder.encode(replaceSecrets(complete, this.secrets));
  }
}
