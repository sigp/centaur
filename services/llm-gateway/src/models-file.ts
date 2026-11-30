import { readFileSync } from "fs";

export type ModelFormat = "openai" | "anthropic";
export type UpstreamProtocol = "standard" | "bedrock-anthropic";
export type MaxTokensField = "max_tokens" | "max_completion_tokens";
export type OmpApi = "openai-completions" | "openai-responses" | "anthropic-messages";

export interface ModelFilePrice {
  input: number;
  output: number;
  cached_input: number | null;
}

export interface ModelFileProvider {
  id: string;
  name: string;
  upstream: string;
  format: ModelFormat;
  upstream_protocol: UpstreamProtocol;
  max_tokens_field: MaxTokensField | null;
  omp_api: OmpApi | null;
  zdr: boolean;
  force_params: Record<string, unknown>;
  key_env: string;
  key_header: string;
}

export interface ModelFileModel {
  alias: string;
  provider: string;
  upstream_model: string;
  name: string;
  price: ModelFilePrice;
  omp: Record<string, unknown>;
}

export interface ModelsFile {
  providers: Record<string, ModelFileProvider>;
  models: ModelFileModel[];
  default_model: string;
  roles: { smol: string; slow: string; plan: string; judge: string };
  retired: Record<string, string>;
}

const IDENTIFIER = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,120}$/;
const PROVIDER_ID = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const ENV_NAME = /^[A-Z][A-Z0-9_]{0,127}$/;
const HEADER_NAME = /^[A-Za-z][A-Za-z0-9-]{0,63}$/;
const ALLOWED_TOP = new Set(["providers", "models", "default_model", "roles", "retired"]);
const ALLOWED_PROVIDER = new Set([
  "name",
  "upstream",
  "format",
  "upstream_protocol",
  "max_tokens_field",
  "omp_api",
  "zdr",
  "force_params",
  "key_env",
  "key_header",
]);
const ALLOWED_MODEL = new Set(["alias", "provider", "upstream_model", "name", "price", "omp"]);
const ALLOWED_PRICE = new Set(["input", "output", "cached_input"]);
const ALLOWED_OMP = new Set(["reasoning", "tokenizer", "contextWindow", "maxTokens", "supportsReasoningEffort"]);

function fail(path: string, message: string): never {
  throw new Error(`invalid models file ${path}: ${message}`);
}

function record(value: unknown, path: string): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) fail(path, "must be a mapping");
  return value as Record<string, unknown>;
}

function stringValue(value: unknown, path: string): string {
  if (typeof value !== "string" || !value.trim()) fail(path, "must be a non-empty string");
  return value.trim();
}

function unknownKeys(value: Record<string, unknown>, allowed: Set<string>, path: string): void {
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) fail(`${path}.${key}`, "unknown field");
  }
}

function booleanValue(value: unknown, path: string): boolean {
  if (typeof value !== "boolean") fail(path, "must be true or false");
  return value;
}

function nonNegativeNumber(value: unknown, path: string): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) fail(path, "must be a non-negative number");
  return value;
}

function positiveInteger(value: unknown, path: string): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value <= 0) fail(path, "must be a positive integer");
  return value;
}

function jsonObject(value: unknown, path: string): Record<string, unknown> {
  const out = record(value, path);
  try {
    JSON.stringify(out);
  } catch {
    fail(path, "must contain JSON-compatible values");
  }
  return out;
}

function ompMetadata(value: unknown, path: string): Record<string, unknown> {
  const omp = jsonObject(value ?? {}, path);
  unknownKeys(omp, ALLOWED_OMP, path);
  if (omp.reasoning !== undefined) booleanValue(omp.reasoning, `${path}.reasoning`);
  if (omp.tokenizer !== undefined) stringValue(omp.tokenizer, `${path}.tokenizer`);
  if (omp.contextWindow !== undefined) positiveInteger(omp.contextWindow, `${path}.contextWindow`);
  if (omp.maxTokens !== undefined) positiveInteger(omp.maxTokens, `${path}.maxTokens`);
  if (omp.supportsReasoningEffort !== undefined) booleanValue(omp.supportsReasoningEffort, `${path}.supportsReasoningEffort`);
  return omp;
}

function validateUrl(value: string, path: string): string {
  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    fail(path, "must be an absolute http(s) URL");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") fail(path, "must use http or https");
  if (parsed.username || parsed.password || parsed.search || parsed.hash) {
    fail(path, "must not contain credentials, query, or fragment");
  }
  return value.replace(/\/+$/, "");
}

function modelAlias(value: unknown, path: string): string {
  const alias = stringValue(value, path);
  if (!IDENTIFIER.test(alias)) fail(path, "contains invalid characters");
  return alias;
}

export function defaultProviderKeyHeader(providerId: string): string {
  const slug = providerId
    .split(/[^a-z0-9]+/i)
    .filter(Boolean)
    .map((part) => part[0]!.toUpperCase() + part.slice(1).toLowerCase())
    .join("-");
  return `X-${slug}-Api-Key`;
}

export function parseModelsFile(raw: unknown): ModelsFile {
  const root = record(raw, "root");
  unknownKeys(root, ALLOWED_TOP, "root");

  const providersRaw = record(root.providers, "providers");
  const providers: Record<string, ModelFileProvider> = {};
  for (const [id, value] of Object.entries(providersRaw)) {
    if (!PROVIDER_ID.test(id)) fail(`providers.${id}`, "provider id must be a lowercase slug");
    const p = record(value, `providers.${id}`);
    unknownKeys(p, ALLOWED_PROVIDER, `providers.${id}`);
    const name = stringValue(p.name, `providers.${id}.name`);
    const upstream = validateUrl(stringValue(p.upstream, `providers.${id}.upstream`), `providers.${id}.upstream`);
    const format = stringValue(p.format, `providers.${id}.format`);
    if (format !== "openai" && format !== "anthropic") fail(`providers.${id}.format`, "must be openai or anthropic");
    const upstreamProtocol = p.upstream_protocol === undefined
      ? "standard"
      : stringValue(p.upstream_protocol, `providers.${id}.upstream_protocol`);
    if (upstreamProtocol !== "standard" && upstreamProtocol !== "bedrock-anthropic") {
      fail(`providers.${id}.upstream_protocol`, "must be standard or bedrock-anthropic");
    }
    if (upstreamProtocol === "bedrock-anthropic" && format !== "anthropic") {
      fail(`providers.${id}.upstream_protocol`, "bedrock-anthropic requires format: anthropic");
    }
    const maxTokensField = p.max_tokens_field === undefined
      ? null
      : stringValue(p.max_tokens_field, `providers.${id}.max_tokens_field`);
    if (maxTokensField !== null && maxTokensField !== "max_tokens" && maxTokensField !== "max_completion_tokens") {
      fail(`providers.${id}.max_tokens_field`, "must be max_tokens or max_completion_tokens");
    }
    const ompApi = p.omp_api === undefined ? null : stringValue(p.omp_api, `providers.${id}.omp_api`);
    if (
      ompApi !== null &&
      ompApi !== "openai-completions" &&
      ompApi !== "openai-responses" &&
      ompApi !== "anthropic-messages"
    ) {
      fail(`providers.${id}.omp_api`, "must be openai-completions, openai-responses, or anthropic-messages");
    }
    if (ompApi === "anthropic-messages" && format !== "anthropic") {
      fail(`providers.${id}.omp_api`, "anthropic-messages requires format: anthropic");
    }
    if ((ompApi === "openai-completions" || ompApi === "openai-responses") && format !== "openai") {
      fail(`providers.${id}.omp_api`, `${ompApi} requires format: openai`);
    }
    const keyEnv = stringValue(p.key_env, `providers.${id}.key_env`);
    if (!ENV_NAME.test(keyEnv)) fail(`providers.${id}.key_env`, "must be an environment variable name");
    const keyHeader = p.key_header === undefined
      ? defaultProviderKeyHeader(id)
      : stringValue(p.key_header, `providers.${id}.key_header`);
    if (!HEADER_NAME.test(keyHeader)) fail(`providers.${id}.key_header`, "must be a valid HTTP header name");
    providers[id] = {
      id,
      name,
      upstream,
      format,
      upstream_protocol: upstreamProtocol,
      max_tokens_field: maxTokensField,
      omp_api: ompApi,
      zdr: booleanValue(p.zdr, `providers.${id}.zdr`),
      force_params: jsonObject(p.force_params ?? {}, `providers.${id}.force_params`),
      key_env: keyEnv,
      key_header: keyHeader,
    };
  }
  if (!Object.keys(providers).length) fail("providers", "must contain at least one provider");

  if (!Array.isArray(root.models) || !root.models.length) fail("models", "must be a non-empty sequence");
  const aliases = new Set<string>();
  const models: ModelFileModel[] = root.models.map((value, index) => {
    const pathPrefix = `models[${index}]`;
    const m = record(value, pathPrefix);
    unknownKeys(m, ALLOWED_MODEL, pathPrefix);
    const alias = modelAlias(m.alias, `${pathPrefix}.alias`);
    if (aliases.has(alias)) fail(`${pathPrefix}.alias`, `duplicate model alias '${alias}'`);
    aliases.add(alias);
    const provider = stringValue(m.provider, `${pathPrefix}.provider`);
    if (!providers[provider]) fail(`${pathPrefix}.provider`, `unknown provider '${provider}'`);
    const upstreamModel = stringValue(m.upstream_model, `${pathPrefix}.upstream_model`);
    const name = stringValue(m.name, `${pathPrefix}.name`);
    const price = record(m.price, `${pathPrefix}.price`);
    unknownKeys(price, ALLOWED_PRICE, `${pathPrefix}.price`);
    const cached = price.cached_input === undefined ? null : nonNegativeNumber(price.cached_input, `${pathPrefix}.price.cached_input`);
    return {
      alias,
      provider,
      upstream_model: upstreamModel,
      name,
      price: {
        input: nonNegativeNumber(price.input, `${pathPrefix}.price.input`),
        output: nonNegativeNumber(price.output, `${pathPrefix}.price.output`),
        cached_input: cached,
      },
      omp: ompMetadata(m.omp, `${pathPrefix}.omp`),
    };
  });

  const defaultModel = modelAlias(root.default_model, "default_model");
  if (!aliases.has(defaultModel)) fail("default_model", `unknown model '${defaultModel}'`);
  const roles = record(root.roles, "roles");
  unknownKeys(roles, new Set(["smol", "slow", "plan", "judge"]), "roles");
  const smol = modelAlias(roles.smol, "roles.smol");
  if (!aliases.has(smol)) fail("roles.smol", `unknown model '${smol}'`);
  const slow = modelAlias(roles.slow ?? defaultModel, "roles.slow");
  if (!aliases.has(slow)) fail("roles.slow", `unknown model '${slow}'`);
  const plan = modelAlias(roles.plan ?? defaultModel, "roles.plan");
  if (!aliases.has(plan)) fail("roles.plan", `unknown model '${plan}'`);
  const judge = modelAlias(roles.judge ?? defaultModel, "roles.judge");
  if (!aliases.has(judge)) fail("roles.judge", `unknown model '${judge}'`);

  const retiredRaw = record(root.retired ?? {}, "retired");
  const retired: Record<string, string> = {};
  for (const [oldAlias, current] of Object.entries(retiredRaw)) {
    const old = modelAlias(oldAlias, `retired.${oldAlias}`);
    const replacement = modelAlias(current, `retired.${oldAlias}`);
    if (old === replacement) fail(`retired.${oldAlias}`, "cannot replace a model with itself");
    if (!aliases.has(replacement)) fail(`retired.${oldAlias}`, `unknown replacement '${replacement}'`);
    retired[old] = replacement;
  }
  for (const alias of Object.keys(retired)) {
    const seen = new Set<string>();
    let current = alias;
    while (retired[current]) {
      if (seen.has(current)) fail(`retired.${alias}`, "contains a replacement cycle");
      seen.add(current);
      current = retired[current]!;
    }
  }

  return { providers, models, default_model: defaultModel, roles: { smol, slow, plan, judge }, retired };
}

export function loadModelsFile(path: string): ModelsFile {
  const text = readFileSync(path, "utf8");
  const raw = Bun.YAML.parse(text);
  return parseModelsFile(raw);
}

/** Normalize optional `<provider>/` prefix and follow retired alias pointers. */
export function resolveAlias(file: ModelsFile, requested: string): string {
  let candidate = requested.trim();
  const slash = candidate.indexOf("/");
  if (slash > 0) {
    const prefix = candidate.slice(0, slash);
    const rest = candidate.slice(slash + 1);
    const barePrefix = prefix.startsWith("sigp-") ? prefix.slice(5) : prefix;
    if (file.providers[prefix] || file.providers[barePrefix] || prefix === "gateway" || prefix === "sigp-gateway") {
      candidate = rest;
    }
  }
  const seen = new Set<string>();
  while (file.retired[candidate]) {
    if (seen.has(candidate)) throw new Error(`model replacement cycle at '${candidate}'`);
    seen.add(candidate);
    candidate = file.retired[candidate]!;
  }
  return candidate;
}
