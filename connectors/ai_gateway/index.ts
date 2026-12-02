import type { Ctx } from "../centaur";
import { query, readJson } from "../_lib/http";

// Sigma Prime AI Gateway (team-scoped spend, model policy, and catalog).
// Behind iron-proxy, AI_GATEWAY_TOKEN is replaced on the wire for the gateway host.

/** Team budget configuration and current UTC day/month spend. */
export interface GatewayBudgetSummary {
  dailyBudgetUsd: number;
  monthlyBudgetUsd: number;
  userDailyBudgetUsd: number | null;
  userMonthlyBudgetUsd: number | null;
  todayUsd: number;
  monthUsd: number;
}

/** Aggregate totals over the queried date range. */
export interface GatewaySpendTotals {
  costUsd: number;
  calls: number;
  errors: number;
  denied: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
}

/** Per-user spend breakdown within this team. */
export interface GatewayUserSpendRow {
  principal: string;
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
}

/** Per-model spend breakdown within this team. */
export interface GatewayModelSpendRow {
  model: string;
  provider: string;
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
}

/** Per-(user, model) spend breakdown within this team. */
export interface GatewayUserModelSpendRow {
  principal: string;
  model: string;
  provider: string;
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
}

/** Per-day spend series (UTC `YYYY-MM-DD`). */
export interface GatewayDailySpendRow {
  day: string;
  calls: number;
  costUsd: number;
}

/** Team-scoped spend response returned by `GET /v1/spend`. */
export interface TeamSpendResponse {
  team: string;
  from: string;
  to: string;
  filter: { principal: string | null };
  budget: GatewayBudgetSummary;
  totals: GatewaySpendTotals;
  byUser: GatewayUserSpendRow[];
  byModel: GatewayModelSpendRow[];
  byUserModel: GatewayUserModelSpendRow[];
  byDay: GatewayDailySpendRow[];
}

/** One allowed model returned by `GET /v1/models`. */
export interface GatewayModelEntry {
  id: string;
  object: string;
  owned_by: string;
  zdr: boolean;
}

/** List of models allowed for this team (`GET /v1/models`). */
export interface GatewayModelsResponse {
  object: string;
  data: GatewayModelEntry[];
}

/** Read-only provider and model catalog with pricing (`GET /v1/catalog`). */
export interface GatewayCatalogResponse {
  providers: Record<string, Record<string, unknown>>;
  models: Array<{
    alias: string;
    provider: string;
    name: string;
    price: { input: number; output: number; cached_input?: number };
    omp?: Record<string, unknown>;
  }>;
  default_model: string;
  roles: Record<string, string>;
  retired: Record<string, string>;
}

function gatewayBase(ctx: Ctx): string {
  const raw = (ctx.env.AI_GATEWAY_URL || ctx.env.CENTAUR_LLM_GATEWAY_URL || "")
    .trim()
    .replace(/\/+$/, "");
  if (!raw) {
    throw new Error("AI_GATEWAY_URL is not set in the Code Mode environment");
  }
  return raw;
}

function gatewayHeaders(ctx: Ctx): Record<string, string> {
  const token = (ctx.env.AI_GATEWAY_TOKEN || "AI_GATEWAY_TOKEN").trim();
  return {
    accept: "application/json",
    authorization: `Bearer ${token}`,
  };
}

/**
 * Fetch this team's LLM spend breakdown from AI Gateway (`GET /v1/spend`),
 * grouped by user (`byUser`), model (`byModel`), user+model (`byUserModel`),
 * and UTC day (`byDay`), alongside current team budgets.
 *
 * Pass `days` (1..90, default 7) OR both `from` and `to` (`YYYY-MM-DD`, UTC).
 * Pass `user` (Mattermost username with or without leading `@`) to filter range
 * totals and breakdowns to one user within this team.
 */
export async function get_spend(
  args: {
    days?: number;
    from?: string;
    to?: string;
    user?: string;
  } | undefined,
  ctx: Ctx,
): Promise<TeamSpendResponse> {
  const qs = query({
    days: args?.days,
    from: args?.from?.trim() || undefined,
    to: args?.to?.trim() || undefined,
    user: args?.user?.trim() || undefined,
  });
  const res = await ctx.fetch(`${gatewayBase(ctx)}/v1/spend${qs}`, {
    method: "GET",
    headers: gatewayHeaders(ctx),
  });
  return (await readJson(res, "AI Gateway get_spend")) as TeamSpendResponse;
}

/** List all model aliases currently enabled and ZDR-approved for this team. */
export async function list_models(ctx: Ctx): Promise<GatewayModelsResponse> {
  const res = await ctx.fetch(`${gatewayBase(ctx)}/v1/models`, {
    method: "GET",
    headers: gatewayHeaders(ctx),
  });
  return (await readJson(res, "AI Gateway list_models")) as GatewayModelsResponse;
}

/** Fetch the full AI Gateway model catalog including pricing, roles, and retired aliases. */
export async function get_catalog(ctx: Ctx): Promise<GatewayCatalogResponse> {
  const res = await ctx.fetch(`${gatewayBase(ctx)}/v1/catalog`, {
    method: "GET",
    headers: gatewayHeaders(ctx),
  });
  return (await readJson(res, "AI Gateway get_catalog")) as GatewayCatalogResponse;
}
