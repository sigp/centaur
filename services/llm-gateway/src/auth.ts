import { createHash, timingSafeEqual } from "crypto";
import { readFileSync } from "fs";

export interface TeamTokenPolicy {
  team: string;
  principal: string | null;
  requireZdr: boolean;
  captureBodies: boolean;
  dailyBudgetUsd: number;
  monthlyBudgetUsd: number;
  userDailyBudgetUsd: number | null;
  userMonthlyBudgetUsd: number | null;
  allowedModels: Set<string> | null;
  digest: Buffer;
}

export interface CallerIdentity {
  team: string;
  principal: string;
  sessionKey: string | null;
  source: string;
  policy: TeamTokenPolicy;
  rawToken: string;
}

export interface RawTeamEntry {
  team: string;
  token?: string;
  token_sha256?: string;
  principal?: string | null;
  require_zdr?: boolean;
  capture_bodies?: boolean;
  daily_budget_usd: number;
  monthly_budget_usd: number;
  user_daily_budget_usd?: number | null;
  user_monthly_budget_usd?: number | null;
  allowed_models?: string[] | null;
}

const SLUG = /^[a-z0-9][a-z0-9._-]{0,63}$/i;
const HEX64 = /^[0-9a-f]{64}$/i;

export function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function sha256Bytes(value: string): Buffer {
  return createHash("sha256").update(value, "utf8").digest();
}

function nonNegativeLimit(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
    throw new Error(`teams config ${field} must be a non-negative number`);
  }
  return value;
}

function optionalLimit(value: unknown, field: string): number | null {
  if (value === undefined || value === null) return null;
  return nonNegativeLimit(value, field);
}

export function parseTeamsConfig(raw: unknown): TeamTokenPolicy[] {
  const entries = Array.isArray(raw)
    ? raw
    : raw && typeof raw === "object" && Array.isArray((raw as { tokens?: unknown }).tokens)
      ? (raw as { tokens: unknown[] }).tokens
      : null;
  if (!entries || !entries.length) {
    throw new Error("teams config must be a non-empty array or { tokens: [...] }");
  }

  return entries.map((item, idx) => {
    if (!item || typeof item !== "object" || Array.isArray(item)) {
      throw new Error(`teams config tokens[${idx}] must be an object`);
    }
    const e = item as Record<string, unknown>;
    const team = typeof e.team === "string" ? e.team.trim() : "";
    if (!SLUG.test(team)) throw new Error(`teams config tokens[${idx}].team is invalid`);

    let digest: Buffer;
    if (typeof e.token_sha256 === "string" && e.token_sha256.trim()) {
      const hex = e.token_sha256.trim();
      if (!HEX64.test(hex)) throw new Error(`teams config tokens[${idx}].token_sha256 must be 64 hex chars`);
      digest = Buffer.from(hex, "hex");
    } else if (typeof e.token === "string" && e.token.trim().length >= 16) {
      digest = sha256Bytes(e.token.trim());
    } else {
      throw new Error(`teams config tokens[${idx}] must set token_sha256 or token (>=16 chars)`);
    }

    const principal = typeof e.principal === "string" && e.principal.trim() ? e.principal.trim().slice(0, 128) : null;
    const requireZdr = e.require_zdr === undefined ? true : Boolean(e.require_zdr);
    if (e.capture_bodies !== undefined && typeof e.capture_bodies !== "boolean") {
      throw new Error(`teams config tokens[${idx}].capture_bodies must be a boolean`);
    }
    const captureBodies = e.capture_bodies ?? true;
    const dailyBudgetUsd = nonNegativeLimit(e.daily_budget_usd, `tokens[${idx}].daily_budget_usd`);
    const monthlyBudgetUsd = nonNegativeLimit(e.monthly_budget_usd, `tokens[${idx}].monthly_budget_usd`);
    const userDailyBudgetUsd = optionalLimit(e.user_daily_budget_usd, `tokens[${idx}].user_daily_budget_usd`);
    const userMonthlyBudgetUsd = optionalLimit(e.user_monthly_budget_usd, `tokens[${idx}].user_monthly_budget_usd`);

    let allowedModels: Set<string> | null = null;
    if (e.allowed_models !== undefined && e.allowed_models !== null) {
      if (!Array.isArray(e.allowed_models) || !e.allowed_models.every((m) => typeof m === "string" && m.trim())) {
        throw new Error(`teams config tokens[${idx}].allowed_models must be a list of strings`);
      }
      allowedModels = new Set(e.allowed_models.map((m) => m.trim()));
    }

    return {
      team,
      principal,
      requireZdr,
      captureBodies,
      dailyBudgetUsd,
      monthlyBudgetUsd,
      userDailyBudgetUsd,
      userMonthlyBudgetUsd,
      allowedModels,
      digest,
    };
  });
}

export function loadTeamsConfig(path: string): TeamTokenPolicy[] {
  const raw = JSON.parse(readFileSync(path, "utf8")) as unknown;
  return parseTeamsConfig(raw);
}

export function extractBearerOrApiKey(headers: Headers): string {
  const auth = headers.get("authorization") || "";
  if (/^bearer\s+/i.test(auth)) return auth.replace(/^bearer\s+/i, "").trim();
  return (headers.get("x-api-key") || "").trim();
}

function sanitizeHeaderValue(value: string | null, maxLen: number): string | null {
  if (!value) return null;
  const cleaned = value.replace(/[\r\n\t\0]/g, " ").trim().slice(0, maxLen);
  return cleaned || null;
}

export function authenticateCaller(headers: Headers, policies: TeamTokenPolicy[]): CallerIdentity | null {
  const rawToken = extractBearerOrApiKey(headers);
  if (!rawToken) return null;
  const presented = sha256Bytes(rawToken);
  let matched: TeamTokenPolicy | null = null;
  for (const policy of policies) {
    if (policy.digest.length === presented.length && timingSafeEqual(policy.digest, presented)) {
      matched = policy;
    }
  }
  if (!matched) return null;

  const headerPrincipal = sanitizeHeaderValue(headers.get("x-gateway-principal"), 128);
  const principal = matched.principal ?? headerPrincipal ?? `team:${matched.team}`;
  const rawSession = sanitizeHeaderValue(headers.get("x-gateway-session"), 200);
  const sessionKey = rawSession === "CENTAUR_THREAD_KEY" ? null : rawSession;
  const source = sanitizeHeaderValue(headers.get("x-gateway-source"), 64) ?? "sandbox";

  return {
    team: matched.team,
    principal,
    sessionKey,
    source,
    policy: matched,
    rawToken,
  };
}
