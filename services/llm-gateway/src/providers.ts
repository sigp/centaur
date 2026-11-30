import type { TeamTokenPolicy } from "./auth";
import {
  resolveAlias,
  type ModelFileModel,
  type ModelFileProvider,
  type ModelFormat,
  type ModelsFile,
  type UpstreamProtocol,
} from "./models-file";
import { replaceSecrets, scrubSecrets } from "./scrub";
import type { GatewayEndpoint } from "./streaming";

export class PolicyError extends Error {
  constructor(
    message: string,
    public readonly status: number,
    public readonly code: string,
  ) {
    super(message);
  }
}

export interface ResolvedModel {
  model: ModelFileModel;
  provider: ModelFileProvider;
  format: ModelFormat;
}

export interface Usage {
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
}

export interface UpstreamResult {
  status: number;
  body: unknown;
  latencyMs: number;
  error: string | null;
}

export const PROVIDER_KEY_ERROR = "provider key missing: iron-proxy did not inject an upstream API key";

export function resolveModel(
  file: ModelsFile,
  requestedModel: string,
  policy: TeamTokenPolicy,
  format: ModelFormat,
): ResolvedModel {
  const alias = resolveAlias(file, requestedModel);
  const model = file.models.find((item) => item.alias === alias);
  if (!model) {
    throw new PolicyError(`model '${requestedModel}' is not an approved model`, 403, "model_not_allowed");
  }
  if (policy.allowedModels && !policy.allowedModels.has(model.alias)) {
    throw new PolicyError(`model '${model.alias}' is not allowed for team '${policy.team}'`, 403, "model_not_allowed");
  }
  const provider = file.providers[model.provider];
  if (!provider) {
    throw new PolicyError(`provider for model '${model.alias}' is unavailable`, 403, "provider_unavailable");
  }
  if (policy.requireZdr && !provider.zdr) {
    throw new PolicyError(
      `model '${model.alias}' uses provider '${provider.id}' which is not zero-data-retention`,
      403,
      "zdr_required",
    );
  }
  if (provider.format !== format) {
    throw new PolicyError(
      `model '${model.alias}' speaks the ${provider.format} API; call the ${provider.format} endpoint instead`,
      400,
      "format_mismatch",
    );
  }
  return { model, provider, format };
}

function isPlaceholder(value: string, keyEnv: string): boolean {
  const lower = value.toLowerCase();
  if (lower === keyEnv.toLowerCase()) return true;
  if (lower.startsWith("iron_proxy_")) return true;
  if (lower.startsWith("centaur_placeholder")) return true;
  if (lower.startsWith("slipway_provider_key_")) return true;
  return false;
}

export type EnvMap = Record<string, string | undefined>;

const BEDROCK_ANTHROPIC_ALLOWED_BETAS = new Set([
  "interleaved-thinking-2025-05-14",
  "fine-grained-tool-streaming-2025-05-14",
  "context-1m-2025-08-07",
  "effort-2025-11-24",
  "token-efficient-tools-2025-02-19",
  "dev-full-thinking-2025-05-14",
  "context-management-2025-06-27",
  "computer-use-2025-01-24",
]);

export function extractProviderKey(
  headers: Headers,
  provider: ModelFileProvider,
  env: EnvMap = process.env,
): string | null {
  const candidates = [headers.get(provider.key_header), headers.get("x-provider-key"), env[provider.key_env] ?? null];
  for (const raw of candidates) {
    const value = raw?.trim() || "";
    if (!value || isPlaceholder(value, provider.key_env)) continue;
    return value;
  }
  return null;
}

export function collectAllHeaderSecrets(
  headers: Headers,
  file: ModelsFile,
  rawToken: string,
  env: EnvMap = process.env,
): string[] {
  const out = new Set<string>();
  if (rawToken) out.add(rawToken);
  for (const provider of Object.values(file.providers)) {
    const value = headers.get(provider.key_header)?.trim();
    if (value && !isPlaceholder(value, provider.key_env)) out.add(value);
    const envValue = env[provider.key_env]?.trim();
    if (envValue && !isPlaceholder(envValue, provider.key_env)) out.add(envValue);
  }
  const generic = headers.get("x-provider-key")?.trim();
  if (generic && generic.length >= 8) out.add(generic);
  return [...out];
}

export function extractUsage(endpoint: GatewayEndpoint, body: unknown): Usage {
  const u = ((body as Record<string, unknown>)?.usage ?? {}) as Record<string, unknown>;
  const n = (v: unknown) => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : 0);

  if (endpoint === "messages") {
    const cacheRead = n(u.cache_read_input_tokens);
    const cacheWrite = n(u.cache_creation_input_tokens);
    return {
      inputTokens: n(u.input_tokens) + cacheRead + cacheWrite,
      outputTokens: n(u.output_tokens),
      cacheReadTokens: cacheRead,
      cacheWriteTokens: cacheWrite,
    };
  }

  if (endpoint === "responses") {
    const details = (u.input_tokens_details ?? {}) as Record<string, unknown>;
    return {
      inputTokens: n(u.input_tokens),
      outputTokens: n(u.output_tokens),
      cacheReadTokens: n(details.cached_tokens),
      cacheWriteTokens: 0,
    };
  }

  const details = (u.prompt_tokens_details ?? {}) as Record<string, unknown>;
  return {
    inputTokens: n(u.prompt_tokens),
    outputTokens: n(u.completion_tokens),
    cacheReadTokens: n(details.cached_tokens),
    cacheWriteTokens: 0,
  };
}

export function computeCostUsd(model: ModelFileModel, usage: Usage): number {
  const cached = Math.min(usage.cacheReadTokens, usage.inputTokens);
  const cachedPrice = model.price.cached_input ?? model.price.input;
  return (
    ((usage.inputTokens - cached) * model.price.input +
      cached * cachedPrice +
      usage.outputTokens * model.price.output) /
    1_000_000
  );
}

export interface BuiltUpstream {
  url: string;
  headers: Record<string, string>;
  payload: Record<string, unknown>;
  key: string;
  upstreamProtocol: UpstreamProtocol;
}

export function buildUpstream(
  resolved: ResolvedModel,
  endpoint: GatewayEndpoint,
  body: Record<string, unknown>,
  clientHeaders: Headers,
  stream: boolean,
  env: EnvMap = process.env,
): BuiltUpstream {
  const { provider, model } = resolved;
  const key = extractProviderKey(clientHeaders, provider, env);
  if (!key) {
    throw new PolicyError(PROVIDER_KEY_ERROR, 502, "missing_provider_key");
  }
  const base = provider.upstream.replace(/\/+$/, "");
  const headers: Record<string, string> = { "content-type": "application/json" };
  let url: string;
  // Always apply force_params AFTER client body so callers cannot defeat ZDR (e.g. store=false).
  const payload: Record<string, unknown> = {
    ...body,
    ...provider.force_params,
    model: model.upstream_model,
  };

  if (endpoint === "messages" && provider.upstream_protocol === "bedrock-anthropic") {
    const encodedModel = encodeURIComponent(model.upstream_model);
    url = `${base}/model/${encodedModel}/${stream ? "invoke-with-response-stream" : "invoke"}`;
    headers.authorization = `Bearer ${key}`;
    delete payload.model;
    delete payload.stream;
    payload.anthropic_version = "bedrock-2023-05-31";
    const betaHeader = clientHeaders.get("anthropic-beta");
    if (betaHeader) {
      const existing = Array.isArray(payload.anthropic_beta)
        ? payload.anthropic_beta.filter((b): b is string => typeof b === "string")
        : [];
      const merged = new Set(existing);
      for (const raw of betaHeader.split(",")) {
        const flag = raw.trim();
        if (flag && BEDROCK_ANTHROPIC_ALLOWED_BETAS.has(flag)) merged.add(flag);
      }
      if (merged.size) payload.anthropic_beta = [...merged];
    }
  } else if (endpoint === "messages") {
    url = `${base}/v1/messages`;
    headers["x-api-key"] = key;
    headers["anthropic-version"] = clientHeaders.get("anthropic-version") || "2023-06-01";
    const beta = clientHeaders.get("anthropic-beta");
    if (beta) headers["anthropic-beta"] = beta;
    if (stream) payload.stream = true;
  } else if (endpoint === "responses") {
    url = `${base}/responses`;
    headers.authorization = `Bearer ${key}`;
    if (stream) payload.stream = true;
  } else {
    url = `${base}/chat/completions`;
    headers.authorization = `Bearer ${key}`;
    if (provider.max_tokens_field === "max_completion_tokens" && payload.max_tokens !== undefined) {
      if (payload.max_completion_tokens === undefined) {
        payload.max_completion_tokens = payload.max_tokens;
      }
      delete payload.max_tokens;
    }
    if (stream) {
      payload.stream = true;
      if (payload.stream_options === undefined) {
        payload.stream_options = { include_usage: true };
      }
    }
  }

  return { url, headers, payload, key, upstreamProtocol: provider.upstream_protocol };
}

async function readResult(res: Response, started: number, secrets: string[]): Promise<UpstreamResult> {
  const text = await res.text();
  const latencyMs = Math.round(performance.now() - started);
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    parsed = { error: { type: "non_json_response", message: replaceSecrets(text.slice(0, 2000), secrets) } };
  }
  parsed = scrubSecrets(parsed, secrets);
  return {
    status: res.status,
    body: parsed,
    latencyMs,
    error: res.ok ? null : replaceSecrets(`upstream ${res.status}: ${JSON.stringify(parsed).slice(0, 500)}`, secrets),
  };
}

function unreachable(err: unknown, started: number, secrets: string[]): UpstreamResult {
  const message = replaceSecrets(`upstream unreachable: ${err instanceof Error ? err.message : String(err)}`, secrets);
  return {
    status: 502,
    body: { error: { type: "upstream_unreachable", message } },
    latencyMs: Math.round(performance.now() - started),
    error: message,
  };
}

export type FetchLike = (input: string | URL | Request, init?: RequestInit) => Promise<Response>;

export async function callUpstream(
  built: BuiltUpstream,
  timeoutMs: number,
  secrets: string[],
  fetchImpl: FetchLike = fetch,
): Promise<UpstreamResult> {
  const started = performance.now();
  let res: Response;
  try {
    res = await fetchImpl(built.url, {
      method: "POST",
      headers: built.headers,
      body: JSON.stringify(built.payload),
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch (err) {
    return unreachable(err, started, secrets);
  }
  return readResult(res, started, secrets);
}

export async function openUpstreamStream(
  built: BuiltUpstream,
  timeoutMs: number,
  secrets: string[],
  fetchImpl: FetchLike = fetch,
): Promise<{ ok: true; response: Response; started: number } | { ok: false; result: UpstreamResult }> {
  const started = performance.now();
  let res: Response;
  try {
    const accept = built.upstreamProtocol === "bedrock-anthropic" ? "application/vnd.amazon.eventstream" : "text/event-stream";
    res = await fetchImpl(built.url, {
      method: "POST",
      headers: { ...built.headers, accept },
      body: JSON.stringify(built.payload),
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch (err) {
    return { ok: false, result: unreachable(err, started, secrets) };
  }
  if (!res.ok || !res.body) {
    return { ok: false, result: await readResult(res, started, secrets) };
  }
  return { ok: true, response: res, started };
}
