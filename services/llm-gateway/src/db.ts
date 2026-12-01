import { randomUUID } from "crypto";
import postgres, { type Sql } from "postgres";
import type { TeamTokenPolicy } from "./auth";

export interface SpendSummary {
  teamDailyUsd: number;
  teamMonthlyUsd: number;
  userDailyUsd: number;
  userMonthlyUsd: number;
  providerDailyUsd: number;
  providerMonthlyUsd: number;
  providerRpmCount: number;
  globalDailyUsd: number;
  globalMonthlyUsd: number;
}

export interface GatewaySettingsRecord {
  globalDailyBudgetUsd: number | null;
  globalMonthlyBudgetUsd: number | null;
  adminEmails: string[];
  adminGithubTeams: string[];
  allowOrgViewers: boolean;
  updatedBy: string;
  updatedAt: string;
}

export interface GatewaySettingsDefaults {
  globalDailyBudgetUsd: number | null;
  globalMonthlyBudgetUsd: number | null;
  adminEmails: string[];
  adminGithubTeams: string[];
  allowOrgViewers: boolean;
}

export interface GatewaySettingsPatch {
  globalDailyBudgetUsd?: number | null;
  globalMonthlyBudgetUsd?: number | null;
  adminEmails?: string[];
  adminGithubTeams?: string[];
  allowOrgViewers?: boolean;
}

export interface LlmCallRecord {
  id: string;
  team: string;
  principal: string;
  sessionKey: string | null;
  source: string;
  apiFormat: string;
  endpoint: string;
  requestedModel: string;
  modelAlias: string | null;
  provider: string | null;
  upstreamModel: string | null;
  zdr: boolean;
  stream: boolean;
  httpStatus: number;
  error: string | null;
  deniedReason: string | null;
  requestJson: unknown | null;
  responseJson: unknown | null;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  costUsd: number;
  latencyMs: number;
}

export interface TeamPolicyRecord {
  team: string;
  enabled: boolean;
  dailyBudgetUsd: number;
  monthlyBudgetUsd: number;
  userDailyBudgetUsd: number | null;
  userMonthlyBudgetUsd: number | null;
  allowedModels: string[] | null;
  updatedBy: string;
  updatedAt: string;
}

export interface TeamProviderLimitRecord {
  team: string;
  provider: string;
  enabled: boolean;
  dailyBudgetUsd: number | null;
  monthlyBudgetUsd: number | null;
  rpmLimit: number | null;
  updatedBy: string;
  updatedAt: string;
}

export interface EffectiveTeamPolicy {
  team: string;
  enabled: boolean;
  requireZdr: boolean;
  dailyBudgetUsd: number;
  monthlyBudgetUsd: number;
  userDailyBudgetUsd: number | null;
  userMonthlyBudgetUsd: number | null;
  allowedModels: Set<string> | null;
  providerLimits: Map<string, TeamProviderLimitRecord>;
  updatedBy: string;
  updatedAt: string;
}

export interface TeamPolicyPatch {
  enabled?: boolean;
  dailyBudgetUsd?: number;
  monthlyBudgetUsd?: number;
  userDailyBudgetUsd?: number | null;
  userMonthlyBudgetUsd?: number | null;
  allowedModels?: string[] | null;
}

export interface TeamProviderLimitPatch {
  enabled?: boolean;
  dailyBudgetUsd?: number | null;
  monthlyBudgetUsd?: number | null;
  rpmLimit?: number | null;
}

export interface PolicyAuditEntry {
  id: string;
  createdAt: string;
  actorEmail: string;
  team: string;
  provider: string | null;
  action: string;
  beforeJson: unknown;
  afterJson: unknown;
}

export interface DailySeriesRow {
  day: string;
  key: string;
  costUsd: number;
  calls: number;
}

export interface ModelBreakdownRow {
  model: string;
  provider: string;
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
}

export interface ProviderBreakdownRow {
  provider: string;
  calls: number;
  errors: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
}

export interface UserBreakdownRow {
  team: string;
  principal: string;
  calls: number;
  costUsd: number;
}

export interface OverviewStats {
  days: number;
  todayUsd: number;
  monthUsd: number;
  rangeUsd: number;
  rangeCalls: number;
  rangeErrors: number;
  rangeDenied: number;
  rangeInputTokens: number;
  rangeOutputTokens: number;
  rangeCacheReadTokens: number;
  dailyByTeam: DailySeriesRow[];
  dailyByProvider: DailySeriesRow[];
  byProvider: ProviderBreakdownRow[];
  byModel: ModelBreakdownRow[];
  topUsers: UserBreakdownRow[];
}

export interface TeamSpendBreakdown {
  team: string;
  todayUsd: number;
  monthUsd: number;
  todayCalls: number;
  monthCalls: number;
  providers: Record<string, { todayUsd: number; monthUsd: number; todayCalls: number; monthCalls: number }>;
}

export interface CallsFilter {
  team?: string;
  provider?: string;
  model?: string;
  principal?: string;
  statusClass?: "all" | "ok" | "error" | "denied";
  limit?: number;
  offset?: number;
}

export interface CallListItem {
  id: string;
  createdAt: string;
  team: string;
  principal: string;
  sessionKey: string | null;
  endpoint: string;
  requestedModel: string;
  modelAlias: string | null;
  provider: string | null;
  httpStatus: number;
  error: string | null;
  deniedReason: string | null;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
  latencyMs: number;
}

export interface CallDetail extends CallListItem {
  apiFormat: string;
  upstreamModel: string | null;
  zdr: boolean;
  stream: boolean;
  cacheWriteTokens: number;
  requestJson: unknown | null;
  responseJson: unknown | null;
}

export interface BillingSummaryRow {
  day: string;
  team: string;
  provider: string;
  model: string;
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  costUsd: number;
}

export interface LlmStore {
  migrate(): Promise<void>;
  ping(): Promise<boolean>;
  seedTeamPolicies(defaults: TeamTokenPolicy[]): Promise<void>;
  seedGatewaySettings(defaults: GatewaySettingsDefaults): Promise<void>;
  getGatewaySettings(defaults: GatewaySettingsDefaults): Promise<GatewaySettingsRecord>;
  upsertGatewaySettings(
    defaults: GatewaySettingsDefaults,
    patch: GatewaySettingsPatch,
    actorEmail: string,
  ): Promise<GatewaySettingsRecord>;
  getEffectiveTeamPolicies(defaults: TeamTokenPolicy[]): Promise<Map<string, EffectiveTeamPolicy>>;
  getSpend(team: string, principal: string, provider?: string | null): Promise<SpendSummary>;
  recordCall(call: LlmCallRecord): Promise<void>;
  upsertTeamPolicy(team: string, base: TeamTokenPolicy, patch: TeamPolicyPatch, actorEmail: string): Promise<TeamPolicyRecord>;
  upsertTeamProviderLimit(
    team: string,
    provider: string,
    patch: TeamProviderLimitPatch,
    actorEmail: string,
  ): Promise<TeamProviderLimitRecord>;
  deleteTeamProviderLimit(team: string, provider: string, actorEmail: string): Promise<boolean>;
  getOverview(days: number): Promise<OverviewStats>;
  getTeamSpendBreakdown(): Promise<Map<string, TeamSpendBreakdown>>;
  listCalls(filter: CallsFilter): Promise<{ items: CallListItem[]; total: number }>;
  getCallDetail(id: string, includeBodies: boolean): Promise<CallDetail | null>;
  listAuditLog(limit: number, team?: string): Promise<PolicyAuditEntry[]>;
  getBillingSummary(fromDay: string, toDay: string): Promise<BillingSummaryRow[]>;
  close(): Promise<void>;
}

export function newCallId(): string {
  return `call_${randomUUID().replace(/-/g, "")}`;
}

function newAuditId(): string {
  return `aud_${randomUUID().replace(/-/g, "")}`;
}

function mergeEffectivePolicies(
  defaults: TeamTokenPolicy[],
  storedPolicies: Map<string, TeamPolicyRecord>,
  storedProviders: Map<string, Map<string, TeamProviderLimitRecord>>,
): Map<string, EffectiveTeamPolicy> {
  const out = new Map<string, EffectiveTeamPolicy>();
  for (const def of defaults) {
    if (out.has(def.team)) continue;
    const saved = storedPolicies.get(def.team);
    const providerLimits = storedProviders.get(def.team) ?? new Map<string, TeamProviderLimitRecord>();
    out.set(def.team, {
      team: def.team,
      enabled: saved ? saved.enabled : true,
      // ZDR floor is always controlled by OpenTofu / teams.json and cannot be weakened from the UI.
      requireZdr: def.requireZdr,
      dailyBudgetUsd: saved ? saved.dailyBudgetUsd : def.dailyBudgetUsd,
      monthlyBudgetUsd: saved ? saved.monthlyBudgetUsd : def.monthlyBudgetUsd,
      userDailyBudgetUsd: saved ? saved.userDailyBudgetUsd : def.userDailyBudgetUsd,
      userMonthlyBudgetUsd: saved ? saved.userMonthlyBudgetUsd : def.userMonthlyBudgetUsd,
      allowedModels: saved
        ? saved.allowedModels
          ? new Set(saved.allowedModels)
          : null
        : def.allowedModels
          ? new Set(def.allowedModels)
          : null,
      providerLimits,
      updatedBy: saved ? saved.updatedBy : "config",
      updatedAt: saved ? saved.updatedAt : new Date(0).toISOString(),
    });
  }
  return out;
}

function toIso(value: unknown): string {
  if (value instanceof Date) return value.toISOString();
  return String(value ?? new Date(0).toISOString());
}

export class PostgresLlmStore implements LlmStore {
  private readonly sql: Sql;

  constructor(databaseUrl: string) {
    this.sql = postgres(databaseUrl, {
      max: 10,
      idle_timeout: 30,
      connect_timeout: 10,
    });
  }

  async migrate(): Promise<void> {
    await this.sql`
      CREATE TABLE IF NOT EXISTS llm_calls (
        id TEXT PRIMARY KEY,
        created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
        team TEXT NOT NULL,
        principal TEXT NOT NULL,
        session_key TEXT,
        source TEXT NOT NULL DEFAULT 'sandbox',
        api_format TEXT NOT NULL,
        endpoint TEXT NOT NULL,
        requested_model TEXT NOT NULL,
        model_alias TEXT,
        provider TEXT,
        upstream_model TEXT,
        zdr BOOLEAN NOT NULL DEFAULT TRUE,
        stream BOOLEAN NOT NULL DEFAULT FALSE,
        http_status INTEGER NOT NULL,
        error TEXT,
        denied_reason TEXT,
        request_json JSONB,
        response_json JSONB,
        input_tokens BIGINT NOT NULL DEFAULT 0,
        output_tokens BIGINT NOT NULL DEFAULT 0,
        cache_read_tokens BIGINT NOT NULL DEFAULT 0,
        cache_write_tokens BIGINT NOT NULL DEFAULT 0,
        cost_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
        latency_ms INTEGER NOT NULL DEFAULT 0
      )
    `;
    await this.sql`CREATE INDEX IF NOT EXISTS idx_llm_calls_team_created ON llm_calls (team, created_at DESC)`;
    await this.sql`CREATE INDEX IF NOT EXISTS idx_llm_calls_team_principal_created ON llm_calls (team, principal, created_at DESC)`;
    await this.sql`CREATE INDEX IF NOT EXISTS idx_llm_calls_team_provider_created ON llm_calls (team, provider, created_at DESC)`;
    await this.sql`CREATE INDEX IF NOT EXISTS idx_llm_calls_model_created ON llm_calls (model_alias, created_at DESC)`;

    await this.sql`
      CREATE TABLE IF NOT EXISTS team_policies (
        team TEXT PRIMARY KEY,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        daily_budget_usd DOUBLE PRECISION NOT NULL,
        monthly_budget_usd DOUBLE PRECISION NOT NULL,
        user_daily_budget_usd DOUBLE PRECISION,
        user_monthly_budget_usd DOUBLE PRECISION,
        allowed_models JSONB,
        updated_by TEXT NOT NULL DEFAULT 'config',
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      )
    `;

    await this.sql`
      CREATE TABLE IF NOT EXISTS team_provider_limits (
        team TEXT NOT NULL,
        provider TEXT NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        daily_budget_usd DOUBLE PRECISION,
        monthly_budget_usd DOUBLE PRECISION,
        rpm_limit INTEGER,
        updated_by TEXT NOT NULL DEFAULT 'config',
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
        PRIMARY KEY (team, provider)
      )
    `;

    await this.sql`
      CREATE TABLE IF NOT EXISTS policy_audit_log (
        id TEXT PRIMARY KEY,
        created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
        actor_email TEXT NOT NULL,
        team TEXT NOT NULL,
        provider TEXT,
        action TEXT NOT NULL,
        before_json JSONB,
        after_json JSONB
      )
    `;
    await this.sql`CREATE INDEX IF NOT EXISTS idx_policy_audit_created ON policy_audit_log (created_at DESC)`;

    await this.sql`
      CREATE TABLE IF NOT EXISTS gateway_settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        global_daily_budget_usd DOUBLE PRECISION,
        global_monthly_budget_usd DOUBLE PRECISION,
        admin_emails JSONB NOT NULL DEFAULT '[]'::jsonb,
        admin_github_teams JSONB NOT NULL DEFAULT '[]'::jsonb,
        allow_org_viewers BOOLEAN NOT NULL DEFAULT TRUE,
        updated_by TEXT NOT NULL DEFAULT 'config',
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      )
    `;
  }

  async ping(): Promise<boolean> {
    try {
      await this.sql`SELECT 1`;
      return true;
    } catch {
      return false;
    }
  }

  async seedTeamPolicies(defaults: TeamTokenPolicy[]): Promise<void> {
    const seen = new Set<string>();
    for (const def of defaults) {
      if (seen.has(def.team)) continue;
      seen.add(def.team);
      const allowed = def.allowedModels ? [...def.allowedModels] : null;
      await this.sql`
        INSERT INTO team_policies (
          team, enabled, daily_budget_usd, monthly_budget_usd,
          user_daily_budget_usd, user_monthly_budget_usd, allowed_models, updated_by
        ) VALUES (
          ${def.team}, TRUE, ${def.dailyBudgetUsd}, ${def.monthlyBudgetUsd},
          ${def.userDailyBudgetUsd}, ${def.userMonthlyBudgetUsd},
          ${allowed === null ? null : this.sql.json(allowed as never)}, 'config'
        )
        ON CONFLICT (team) DO NOTHING
      `;
    }
  }

  async seedGatewaySettings(defaults: GatewaySettingsDefaults): Promise<void> {
    await this.sql`
      INSERT INTO gateway_settings (
        id, global_daily_budget_usd, global_monthly_budget_usd,
        admin_emails, admin_github_teams, allow_org_viewers, updated_by
      ) VALUES (
        1,
        ${defaults.globalDailyBudgetUsd},
        ${defaults.globalMonthlyBudgetUsd},
        ${this.sql.json(defaults.adminEmails as never)},
        ${this.sql.json(defaults.adminGithubTeams as never)},
        ${defaults.allowOrgViewers},
        'config'
      )
      ON CONFLICT (id) DO NOTHING
    `;
  }

  async getGatewaySettings(defaults: GatewaySettingsDefaults): Promise<GatewaySettingsRecord> {
    const [row] = await this.sql<
      Array<{
        global_daily_budget_usd: number | null;
        global_monthly_budget_usd: number | null;
        admin_emails: string[];
        admin_github_teams: string[];
        allow_org_viewers: boolean;
        updated_by: string;
        updated_at: Date;
      }>
    >`SELECT * FROM gateway_settings WHERE id = 1`;
    if (!row) {
      return {
        ...defaults,
        updatedBy: "config",
        updatedAt: new Date(0).toISOString(),
      };
    }
    return {
      globalDailyBudgetUsd: row.global_daily_budget_usd === null ? null : Number(row.global_daily_budget_usd),
      globalMonthlyBudgetUsd: row.global_monthly_budget_usd === null ? null : Number(row.global_monthly_budget_usd),
      adminEmails: Array.isArray(row.admin_emails) ? row.admin_emails.map((s) => String(s).toLowerCase()) : defaults.adminEmails,
      adminGithubTeams: Array.isArray(row.admin_github_teams)
        ? row.admin_github_teams.map((s) => String(s).toLowerCase())
        : defaults.adminGithubTeams,
      allowOrgViewers: Boolean(row.allow_org_viewers),
      updatedBy: row.updated_by,
      updatedAt: toIso(row.updated_at),
    };
  }

  async upsertGatewaySettings(
    defaults: GatewaySettingsDefaults,
    patch: GatewaySettingsPatch,
    actorEmail: string,
  ): Promise<GatewaySettingsRecord> {
    return this.sql.begin(async (tx) => {
      const q = tx as unknown as Sql;
      const [existing] = await q<
        Array<{
          global_daily_budget_usd: number | null;
          global_monthly_budget_usd: number | null;
          admin_emails: string[];
          admin_github_teams: string[];
          allow_org_viewers: boolean;
          updated_by: string;
          updated_at: Date;
        }>
      >`SELECT * FROM gateway_settings WHERE id = 1 FOR UPDATE`;

      const before: GatewaySettingsRecord = existing
        ? {
            globalDailyBudgetUsd:
              existing.global_daily_budget_usd === null ? null : Number(existing.global_daily_budget_usd),
            globalMonthlyBudgetUsd:
              existing.global_monthly_budget_usd === null ? null : Number(existing.global_monthly_budget_usd),
            adminEmails: Array.isArray(existing.admin_emails) ? existing.admin_emails.map(String) : defaults.adminEmails,
            adminGithubTeams: Array.isArray(existing.admin_github_teams)
              ? existing.admin_github_teams.map(String)
              : defaults.adminGithubTeams,
            allowOrgViewers: Boolean(existing.allow_org_viewers),
            updatedBy: existing.updated_by,
            updatedAt: toIso(existing.updated_at),
          }
        : { ...defaults, updatedBy: "config", updatedAt: new Date(0).toISOString() };

      const next: GatewaySettingsRecord = {
        globalDailyBudgetUsd:
          patch.globalDailyBudgetUsd !== undefined ? patch.globalDailyBudgetUsd : before.globalDailyBudgetUsd,
        globalMonthlyBudgetUsd:
          patch.globalMonthlyBudgetUsd !== undefined ? patch.globalMonthlyBudgetUsd : before.globalMonthlyBudgetUsd,
        adminEmails: patch.adminEmails !== undefined ? patch.adminEmails : before.adminEmails,
        adminGithubTeams: patch.adminGithubTeams !== undefined ? patch.adminGithubTeams : before.adminGithubTeams,
        allowOrgViewers: patch.allowOrgViewers !== undefined ? patch.allowOrgViewers : before.allowOrgViewers,
        updatedBy: actorEmail,
        updatedAt: new Date().toISOString(),
      };

      const [saved] = await q<Array<{ updated_at: Date }>>`
        INSERT INTO gateway_settings (
          id, global_daily_budget_usd, global_monthly_budget_usd,
          admin_emails, admin_github_teams, allow_org_viewers, updated_by, updated_at
        ) VALUES (
          1, ${next.globalDailyBudgetUsd}, ${next.globalMonthlyBudgetUsd},
          ${q.json(next.adminEmails as never)}, ${q.json(next.adminGithubTeams as never)},
          ${next.allowOrgViewers}, ${actorEmail}, NOW()
        )
        ON CONFLICT (id) DO UPDATE SET
          global_daily_budget_usd = EXCLUDED.global_daily_budget_usd,
          global_monthly_budget_usd = EXCLUDED.global_monthly_budget_usd,
          admin_emails = EXCLUDED.admin_emails,
          admin_github_teams = EXCLUDED.admin_github_teams,
          allow_org_viewers = EXCLUDED.allow_org_viewers,
          updated_by = EXCLUDED.updated_by,
          updated_at = NOW()
        RETURNING updated_at
      `;
      next.updatedAt = toIso(saved?.updated_at ?? next.updatedAt);

      await q`
        INSERT INTO policy_audit_log (id, actor_email, team, provider, action, before_json, after_json)
        VALUES (${newAuditId()}, ${actorEmail}, '_global', NULL, 'update_gateway_settings', ${q.json(before as never)}, ${q.json(next as never)})
      `;
      return next;
    });
  }

  async getEffectiveTeamPolicies(defaults: TeamTokenPolicy[]): Promise<Map<string, EffectiveTeamPolicy>> {
    const [policyRows, providerRows] = await Promise.all([
      this.sql<
        Array<{
          team: string;
          enabled: boolean;
          daily_budget_usd: number;
          monthly_budget_usd: number;
          user_daily_budget_usd: number | null;
          user_monthly_budget_usd: number | null;
          allowed_models: string[] | null;
          updated_by: string;
          updated_at: Date;
        }>
      >`SELECT team, enabled, daily_budget_usd, monthly_budget_usd, user_daily_budget_usd, user_monthly_budget_usd, allowed_models, updated_by, updated_at FROM team_policies`,
      this.sql<
        Array<{
          team: string;
          provider: string;
          enabled: boolean;
          daily_budget_usd: number | null;
          monthly_budget_usd: number | null;
          rpm_limit: number | null;
          updated_by: string;
          updated_at: Date;
        }>
      >`SELECT team, provider, enabled, daily_budget_usd, monthly_budget_usd, rpm_limit, updated_by, updated_at FROM team_provider_limits`,
    ]);

    const storedPolicies = new Map<string, TeamPolicyRecord>();
    for (const r of policyRows) {
      storedPolicies.set(r.team, {
        team: r.team,
        enabled: Boolean(r.enabled),
        dailyBudgetUsd: Number(r.daily_budget_usd),
        monthlyBudgetUsd: Number(r.monthly_budget_usd),
        userDailyBudgetUsd: r.user_daily_budget_usd === null ? null : Number(r.user_daily_budget_usd),
        userMonthlyBudgetUsd: r.user_monthly_budget_usd === null ? null : Number(r.user_monthly_budget_usd),
        allowedModels: Array.isArray(r.allowed_models) ? r.allowed_models.map(String) : null,
        updatedBy: r.updated_by,
        updatedAt: toIso(r.updated_at),
      });
    }

    const storedProviders = new Map<string, Map<string, TeamProviderLimitRecord>>();
    for (const r of providerRows) {
      let byProvider = storedProviders.get(r.team);
      if (!byProvider) {
        byProvider = new Map();
        storedProviders.set(r.team, byProvider);
      }
      byProvider.set(r.provider, {
        team: r.team,
        provider: r.provider,
        enabled: Boolean(r.enabled),
        dailyBudgetUsd: r.daily_budget_usd === null ? null : Number(r.daily_budget_usd),
        monthlyBudgetUsd: r.monthly_budget_usd === null ? null : Number(r.monthly_budget_usd),
        rpmLimit: r.rpm_limit === null ? null : Number(r.rpm_limit),
        updatedBy: r.updated_by,
        updatedAt: toIso(r.updated_at),
      });
    }

    return mergeEffectivePolicies(defaults, storedPolicies, storedProviders);
  }

  async getSpend(team: string, principal: string, provider: string | null = null): Promise<SpendSummary> {
    const [row] = await this.sql<
      Array<{
        team_daily: string | number;
        team_monthly: string | number;
        user_daily: string | number;
        user_monthly: string | number;
        provider_daily: string | number;
        provider_monthly: string | number;
        provider_rpm: string | number;
        global_daily: string | number;
        global_monthly: string | number;
      }>
    >`
      SELECT
        COALESCE(SUM(CASE WHEN team = ${team} AND created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS team_daily,
        COALESCE(SUM(CASE WHEN team = ${team} THEN cost_usd ELSE 0 END), 0) AS team_monthly,
        COALESCE(SUM(CASE WHEN team = ${team} AND principal = ${principal} AND created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS user_daily,
        COALESCE(SUM(CASE WHEN team = ${team} AND principal = ${principal} THEN cost_usd ELSE 0 END), 0) AS user_monthly,
        COALESCE(SUM(CASE WHEN team = ${team} AND ${provider}::text IS NOT NULL AND provider = ${provider} AND created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS provider_daily,
        COALESCE(SUM(CASE WHEN team = ${team} AND ${provider}::text IS NOT NULL AND provider = ${provider} THEN cost_usd ELSE 0 END), 0) AS provider_monthly,
        COALESCE(COUNT(*) FILTER (WHERE team = ${team} AND ${provider}::text IS NOT NULL AND provider = ${provider} AND denied_reason IS NULL AND created_at >= NOW() - INTERVAL '60 seconds'), 0) AS provider_rpm,
        COALESCE(SUM(CASE WHEN created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS global_daily,
        COALESCE(SUM(cost_usd), 0) AS global_monthly
      FROM llm_calls
      WHERE created_at >= date_trunc('month', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'
    `;
    return {
      teamDailyUsd: Number(row?.team_daily ?? 0),
      teamMonthlyUsd: Number(row?.team_monthly ?? 0),
      userDailyUsd: Number(row?.user_daily ?? 0),
      userMonthlyUsd: Number(row?.user_monthly ?? 0),
      providerDailyUsd: Number(row?.provider_daily ?? 0),
      providerMonthlyUsd: Number(row?.provider_monthly ?? 0),
      providerRpmCount: Number(row?.provider_rpm ?? 0),
      globalDailyUsd: Number(row?.global_daily ?? 0),
      globalMonthlyUsd: Number(row?.global_monthly ?? 0),
    };
  }

  async recordCall(call: LlmCallRecord): Promise<void> {
    await this.sql`
      INSERT INTO llm_calls (
        id, team, principal, session_key, source, api_format, endpoint,
        requested_model, model_alias, provider, upstream_model, zdr, stream,
        http_status, error, denied_reason, request_json, response_json,
        input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
        cost_usd, latency_ms
      ) VALUES (
        ${call.id},
        ${call.team},
        ${call.principal},
        ${call.sessionKey},
        ${call.source},
        ${call.apiFormat},
        ${call.endpoint},
        ${call.requestedModel},
        ${call.modelAlias},
        ${call.provider},
        ${call.upstreamModel},
        ${call.zdr},
        ${call.stream},
        ${call.httpStatus},
        ${call.error},
        ${call.deniedReason},
        ${call.requestJson === null ? null : this.sql.json(call.requestJson as never)},
        ${call.responseJson === null ? null : this.sql.json(call.responseJson as never)},
        ${call.inputTokens},
        ${call.outputTokens},
        ${call.cacheReadTokens},
        ${call.cacheWriteTokens},
        ${call.costUsd},
        ${call.latencyMs}
      )
    `;
  }

  async upsertTeamPolicy(
    team: string,
    base: TeamTokenPolicy,
    patch: TeamPolicyPatch,
    actorEmail: string,
  ): Promise<TeamPolicyRecord> {
    return this.sql.begin(async (tx) => {
      const q = tx as unknown as Sql;
      const [existing] = await q<
        Array<{
          team: string;
          enabled: boolean;
          daily_budget_usd: number;
          monthly_budget_usd: number;
          user_daily_budget_usd: number | null;
          user_monthly_budget_usd: number | null;
          allowed_models: string[] | null;
          updated_by: string;
          updated_at: Date;
        }>
      >`SELECT * FROM team_policies WHERE team = ${team} FOR UPDATE`;

      const before: TeamPolicyRecord = existing
        ? {
            team: existing.team,
            enabled: Boolean(existing.enabled),
            dailyBudgetUsd: Number(existing.daily_budget_usd),
            monthlyBudgetUsd: Number(existing.monthly_budget_usd),
            userDailyBudgetUsd: existing.user_daily_budget_usd === null ? null : Number(existing.user_daily_budget_usd),
            userMonthlyBudgetUsd:
              existing.user_monthly_budget_usd === null ? null : Number(existing.user_monthly_budget_usd),
            allowedModels: Array.isArray(existing.allowed_models) ? existing.allowed_models.map(String) : null,
            updatedBy: existing.updated_by,
            updatedAt: toIso(existing.updated_at),
          }
        : {
            team,
            enabled: true,
            dailyBudgetUsd: base.dailyBudgetUsd,
            monthlyBudgetUsd: base.monthlyBudgetUsd,
            userDailyBudgetUsd: base.userDailyBudgetUsd,
            userMonthlyBudgetUsd: base.userMonthlyBudgetUsd,
            allowedModels: base.allowedModels ? [...base.allowedModels] : null,
            updatedBy: "config",
            updatedAt: new Date(0).toISOString(),
          };

      const next: TeamPolicyRecord = {
        team,
        enabled: patch.enabled !== undefined ? patch.enabled : before.enabled,
        dailyBudgetUsd: patch.dailyBudgetUsd !== undefined ? patch.dailyBudgetUsd : before.dailyBudgetUsd,
        monthlyBudgetUsd: patch.monthlyBudgetUsd !== undefined ? patch.monthlyBudgetUsd : before.monthlyBudgetUsd,
        userDailyBudgetUsd:
          patch.userDailyBudgetUsd !== undefined ? patch.userDailyBudgetUsd : before.userDailyBudgetUsd,
        userMonthlyBudgetUsd:
          patch.userMonthlyBudgetUsd !== undefined ? patch.userMonthlyBudgetUsd : before.userMonthlyBudgetUsd,
        allowedModels: patch.allowedModels !== undefined ? patch.allowedModels : before.allowedModels,
        updatedBy: actorEmail,
        updatedAt: new Date().toISOString(),
      };

      const [saved] = await q<Array<{ updated_at: Date }>>`
        INSERT INTO team_policies (
          team, enabled, daily_budget_usd, monthly_budget_usd,
          user_daily_budget_usd, user_monthly_budget_usd, allowed_models, updated_by, updated_at
        ) VALUES (
          ${next.team}, ${next.enabled}, ${next.dailyBudgetUsd}, ${next.monthlyBudgetUsd},
          ${next.userDailyBudgetUsd}, ${next.userMonthlyBudgetUsd},
          ${next.allowedModels === null ? null : q.json(next.allowedModels as never)},
          ${actorEmail}, NOW()
        )
        ON CONFLICT (team) DO UPDATE SET
          enabled = EXCLUDED.enabled,
          daily_budget_usd = EXCLUDED.daily_budget_usd,
          monthly_budget_usd = EXCLUDED.monthly_budget_usd,
          user_daily_budget_usd = EXCLUDED.user_daily_budget_usd,
          user_monthly_budget_usd = EXCLUDED.user_monthly_budget_usd,
          allowed_models = EXCLUDED.allowed_models,
          updated_by = EXCLUDED.updated_by,
          updated_at = NOW()
        RETURNING updated_at
      `;
      next.updatedAt = toIso(saved?.updated_at ?? next.updatedAt);

      await q`
        INSERT INTO policy_audit_log (id, actor_email, team, provider, action, before_json, after_json)
        VALUES (${newAuditId()}, ${actorEmail}, ${team}, NULL, 'update_team_policy', ${q.json(before as never)}, ${q.json(next as never)})
      `;
      return next;
    });
  }

  async upsertTeamProviderLimit(
    team: string,
    provider: string,
    patch: TeamProviderLimitPatch,
    actorEmail: string,
  ): Promise<TeamProviderLimitRecord> {
    return this.sql.begin(async (tx) => {
      const q = tx as unknown as Sql;
      const [existing] = await q<
        Array<{
          enabled: boolean;
          daily_budget_usd: number | null;
          monthly_budget_usd: number | null;
          rpm_limit: number | null;
          updated_by: string;
          updated_at: Date;
        }>
      >`SELECT enabled, daily_budget_usd, monthly_budget_usd, rpm_limit, updated_by, updated_at FROM team_provider_limits WHERE team = ${team} AND provider = ${provider} FOR UPDATE`;

      const before: TeamProviderLimitRecord | null = existing
        ? {
            team,
            provider,
            enabled: Boolean(existing.enabled),
            dailyBudgetUsd: existing.daily_budget_usd === null ? null : Number(existing.daily_budget_usd),
            monthlyBudgetUsd: existing.monthly_budget_usd === null ? null : Number(existing.monthly_budget_usd),
            rpmLimit: existing.rpm_limit === null ? null : Number(existing.rpm_limit),
            updatedBy: existing.updated_by,
            updatedAt: toIso(existing.updated_at),
          }
        : null;

      const next: TeamProviderLimitRecord = {
        team,
        provider,
        enabled: patch.enabled !== undefined ? patch.enabled : (before?.enabled ?? true),
        dailyBudgetUsd: patch.dailyBudgetUsd !== undefined ? patch.dailyBudgetUsd : (before?.dailyBudgetUsd ?? null),
        monthlyBudgetUsd:
          patch.monthlyBudgetUsd !== undefined ? patch.monthlyBudgetUsd : (before?.monthlyBudgetUsd ?? null),
        rpmLimit: patch.rpmLimit !== undefined ? patch.rpmLimit : (before?.rpmLimit ?? null),
        updatedBy: actorEmail,
        updatedAt: new Date().toISOString(),
      };

      const [saved] = await q<Array<{ updated_at: Date }>>`
        INSERT INTO team_provider_limits (
          team, provider, enabled, daily_budget_usd, monthly_budget_usd, rpm_limit, updated_by, updated_at
        ) VALUES (
          ${team}, ${provider}, ${next.enabled}, ${next.dailyBudgetUsd}, ${next.monthlyBudgetUsd}, ${next.rpmLimit}, ${actorEmail}, NOW()
        )
        ON CONFLICT (team, provider) DO UPDATE SET
          enabled = EXCLUDED.enabled,
          daily_budget_usd = EXCLUDED.daily_budget_usd,
          monthly_budget_usd = EXCLUDED.monthly_budget_usd,
          rpm_limit = EXCLUDED.rpm_limit,
          updated_by = EXCLUDED.updated_by,
          updated_at = NOW()
        RETURNING updated_at
      `;
      next.updatedAt = toIso(saved?.updated_at ?? next.updatedAt);

      await q`
        INSERT INTO policy_audit_log (id, actor_email, team, provider, action, before_json, after_json)
        VALUES (${newAuditId()}, ${actorEmail}, ${team}, ${provider}, 'update_provider_limit', ${before === null ? null : q.json(before as never)}, ${q.json(next as never)})
      `;
      return next;
    });
  }

  async deleteTeamProviderLimit(team: string, provider: string, actorEmail: string): Promise<boolean> {
    return this.sql.begin(async (tx) => {
      const q = tx as unknown as Sql;
      const [existing] = await q<
        Array<{
          enabled: boolean;
          daily_budget_usd: number | null;
          monthly_budget_usd: number | null;
          rpm_limit: number | null;
          updated_by: string;
          updated_at: Date;
        }>
      >`DELETE FROM team_provider_limits WHERE team = ${team} AND provider = ${provider} RETURNING enabled, daily_budget_usd, monthly_budget_usd, rpm_limit, updated_by, updated_at`;
      if (!existing) return false;
      const before: TeamProviderLimitRecord = {
        team,
        provider,
        enabled: Boolean(existing.enabled),
        dailyBudgetUsd: existing.daily_budget_usd === null ? null : Number(existing.daily_budget_usd),
        monthlyBudgetUsd: existing.monthly_budget_usd === null ? null : Number(existing.monthly_budget_usd),
        rpmLimit: existing.rpm_limit === null ? null : Number(existing.rpm_limit),
        updatedBy: existing.updated_by,
        updatedAt: toIso(existing.updated_at),
      };
      await q`
        INSERT INTO policy_audit_log (id, actor_email, team, provider, action, before_json, after_json)
        VALUES (${newAuditId()}, ${actorEmail}, ${team}, ${provider}, 'delete_provider_limit', ${q.json(before as never)}, NULL)
      `;
      return true;
    });
  }

  async getOverview(days: number): Promise<OverviewStats> {
    const safeDays = Math.max(1, Math.min(90, Math.floor(days)));
    const [kpiRow, dailyTeamRows, dailyProvRows, provRows, modelRows, userRows] = await Promise.all([
      this.sql<
        Array<{
          today_usd: string | number;
          month_usd: string | number;
          range_usd: string | number;
          range_calls: string | number;
          range_errors: string | number;
          range_denied: string | number;
          range_in: string | number;
          range_out: string | number;
          range_cache: string | number;
        }>
      >`
        SELECT
          COALESCE(SUM(CASE WHEN created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS today_usd,
          COALESCE(SUM(CASE WHEN created_at >= date_trunc('month', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS month_usd,
          COALESCE(SUM(CASE WHEN created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS range_usd,
          COUNT(*) FILTER (WHERE created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC') AS range_calls,
          COUNT(*) FILTER (WHERE http_status >= 400 AND created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC') AS range_errors,
          COUNT(*) FILTER (WHERE denied_reason IS NOT NULL AND created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC') AS range_denied,
          COALESCE(SUM(CASE WHEN created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC' THEN input_tokens ELSE 0 END), 0) AS range_in,
          COALESCE(SUM(CASE WHEN created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC' THEN output_tokens ELSE 0 END), 0) AS range_out,
          COALESCE(SUM(CASE WHEN created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC' THEN cache_read_tokens ELSE 0 END), 0) AS range_cache
        FROM llm_calls
        WHERE created_at >= LEAST(
          date_trunc('month', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC',
          (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC'
        )
      `,
      this.sql<Array<{ day: string; key: string; cost_usd: string | number; calls: string | number }>>`
        SELECT
          to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day,
          team AS key,
          COALESCE(SUM(cost_usd), 0) AS cost_usd,
          COUNT(*) AS calls
        FROM llm_calls
        WHERE created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC'
        GROUP BY 1, 2
        ORDER BY 1 ASC, 3 DESC
      `,
      this.sql<Array<{ day: string; key: string; cost_usd: string | number; calls: string | number }>>`
        SELECT
          to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day,
          COALESCE(provider, 'unknown') AS key,
          COALESCE(SUM(cost_usd), 0) AS cost_usd,
          COUNT(*) AS calls
        FROM llm_calls
        WHERE created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC'
        GROUP BY 1, 2
        ORDER BY 1 ASC, 3 DESC
      `,
      this.sql<
        Array<{
          provider: string;
          calls: string | number;
          errors: string | number;
          in_tok: string | number;
          out_tok: string | number;
          cache_tok: string | number;
          cost_usd: string | number;
        }>
      >`
        SELECT
          COALESCE(provider, 'unknown') AS provider,
          COUNT(*) AS calls,
          COUNT(*) FILTER (WHERE http_status >= 400) AS errors,
          COALESCE(SUM(input_tokens), 0) AS in_tok,
          COALESCE(SUM(output_tokens), 0) AS out_tok,
          COALESCE(SUM(cache_read_tokens), 0) AS cache_tok,
          COALESCE(SUM(cost_usd), 0) AS cost_usd
        FROM llm_calls
        WHERE created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC'
        GROUP BY 1
        ORDER BY cost_usd DESC
      `,
      this.sql<
        Array<{
          model: string;
          provider: string;
          calls: string | number;
          in_tok: string | number;
          out_tok: string | number;
          cache_tok: string | number;
          cost_usd: string | number;
        }>
      >`
        SELECT
          COALESCE(model_alias, requested_model) AS model,
          COALESCE(provider, 'unknown') AS provider,
          COUNT(*) AS calls,
          COALESCE(SUM(input_tokens), 0) AS in_tok,
          COALESCE(SUM(output_tokens), 0) AS out_tok,
          COALESCE(SUM(cache_read_tokens), 0) AS cache_tok,
          COALESCE(SUM(cost_usd), 0) AS cost_usd
        FROM llm_calls
        WHERE created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC'
        GROUP BY 1, 2
        ORDER BY cost_usd DESC
        LIMIT 25
      `,
      this.sql<Array<{ team: string; principal: string; calls: string | number; cost_usd: string | number }>>`
        SELECT
          team,
          principal,
          COUNT(*) AS calls,
          COALESCE(SUM(cost_usd), 0) AS cost_usd
        FROM llm_calls
        WHERE created_at >= (date_trunc('day', NOW() AT TIME ZONE 'UTC') - (${safeDays - 1} * INTERVAL '1 day')) AT TIME ZONE 'UTC'
        GROUP BY 1, 2
        ORDER BY cost_usd DESC
        LIMIT 15
      `,
    ]);

    const kpi = kpiRow[0];
    return {
      days: safeDays,
      todayUsd: Number(kpi?.today_usd ?? 0),
      monthUsd: Number(kpi?.month_usd ?? 0),
      rangeUsd: Number(kpi?.range_usd ?? 0),
      rangeCalls: Number(kpi?.range_calls ?? 0),
      rangeErrors: Number(kpi?.range_errors ?? 0),
      rangeDenied: Number(kpi?.range_denied ?? 0),
      rangeInputTokens: Number(kpi?.range_in ?? 0),
      rangeOutputTokens: Number(kpi?.range_out ?? 0),
      rangeCacheReadTokens: Number(kpi?.range_cache ?? 0),
      dailyByTeam: dailyTeamRows.map((r) => ({
        day: r.day,
        key: r.key,
        costUsd: Number(r.cost_usd),
        calls: Number(r.calls),
      })),
      dailyByProvider: dailyProvRows.map((r) => ({
        day: r.day,
        key: r.key,
        costUsd: Number(r.cost_usd),
        calls: Number(r.calls),
      })),
      byProvider: provRows.map((r) => ({
        provider: r.provider,
        calls: Number(r.calls),
        errors: Number(r.errors),
        inputTokens: Number(r.in_tok),
        outputTokens: Number(r.out_tok),
        cacheReadTokens: Number(r.cache_tok),
        costUsd: Number(r.cost_usd),
      })),
      byModel: modelRows.map((r) => ({
        model: r.model,
        provider: r.provider,
        calls: Number(r.calls),
        inputTokens: Number(r.in_tok),
        outputTokens: Number(r.out_tok),
        cacheReadTokens: Number(r.cache_tok),
        costUsd: Number(r.cost_usd),
      })),
      topUsers: userRows.map((r) => ({
        team: r.team,
        principal: r.principal,
        calls: Number(r.calls),
        costUsd: Number(r.cost_usd),
      })),
    };
  }

  async getTeamSpendBreakdown(): Promise<Map<string, TeamSpendBreakdown>> {
    const rows = await this.sql<
      Array<{
        team: string;
        provider: string;
        today_usd: string | number;
        month_usd: string | number;
        today_calls: string | number;
        month_calls: string | number;
      }>
    >`
      SELECT
        team,
        COALESCE(provider, 'unknown') AS provider,
        COALESCE(SUM(CASE WHEN created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS today_usd,
        COALESCE(SUM(cost_usd), 0) AS month_usd,
        COUNT(*) FILTER (WHERE created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC') AS today_calls,
        COUNT(*) AS month_calls
      FROM llm_calls
      WHERE created_at >= date_trunc('month', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'
      GROUP BY 1, 2
    `;

    const out = new Map<string, TeamSpendBreakdown>();
    for (const r of rows) {
      let entry = out.get(r.team);
      if (!entry) {
        entry = { team: r.team, todayUsd: 0, monthUsd: 0, todayCalls: 0, monthCalls: 0, providers: {} };
        out.set(r.team, entry);
      }
      const todayUsd = Number(r.today_usd);
      const monthUsd = Number(r.month_usd);
      const todayCalls = Number(r.today_calls);
      const monthCalls = Number(r.month_calls);
      entry.todayUsd += todayUsd;
      entry.monthUsd += monthUsd;
      entry.todayCalls += todayCalls;
      entry.monthCalls += monthCalls;
      entry.providers[r.provider] = { todayUsd, monthUsd, todayCalls, monthCalls };
    }
    return out;
  }

  async listCalls(filter: CallsFilter): Promise<{ items: CallListItem[]; total: number }> {
    const limit = Math.max(1, Math.min(200, Math.floor(filter.limit ?? 50)));
    const offset = Math.max(0, Math.floor(filter.offset ?? 0));
    const team = filter.team?.trim() || null;
    const provider = filter.provider?.trim() || null;
    const model = filter.model?.trim() || null;
    const principal = filter.principal?.trim() || null;
    const statusClass = filter.statusClass ?? "all";

    const [countRow, rows] = await Promise.all([
      this.sql<Array<{ total: string | number }>>`
        SELECT COUNT(*) AS total
        FROM llm_calls
        WHERE (${team}::text IS NULL OR team = ${team})
          AND (${provider}::text IS NULL OR provider = ${provider})
          AND (${model}::text IS NULL OR model_alias = ${model} OR requested_model = ${model})
          AND (${principal}::text IS NULL OR principal ILIKE '%' || ${principal} || '%')
          AND (
            ${statusClass} = 'all'
            OR (${statusClass} = 'ok' AND http_status < 400)
            OR (${statusClass} = 'error' AND http_status >= 400)
            OR (${statusClass} = 'denied' AND denied_reason IS NOT NULL)
          )
      `,
      this.sql<
        Array<{
          id: string;
          created_at: Date;
          team: string;
          principal: string;
          session_key: string | null;
          endpoint: string;
          requested_model: string;
          model_alias: string | null;
          provider: string | null;
          http_status: number;
          error: string | null;
          denied_reason: string | null;
          input_tokens: string | number;
          output_tokens: string | number;
          cache_read_tokens: string | number;
          cost_usd: string | number;
          latency_ms: string | number;
        }>
      >`
        SELECT
          id, created_at, team, principal, session_key, endpoint,
          requested_model, model_alias, provider, http_status, error, denied_reason,
          input_tokens, output_tokens, cache_read_tokens, cost_usd, latency_ms
        FROM llm_calls
        WHERE (${team}::text IS NULL OR team = ${team})
          AND (${provider}::text IS NULL OR provider = ${provider})
          AND (${model}::text IS NULL OR model_alias = ${model} OR requested_model = ${model})
          AND (${principal}::text IS NULL OR principal ILIKE '%' || ${principal} || '%')
          AND (
            ${statusClass} = 'all'
            OR (${statusClass} = 'ok' AND http_status < 400)
            OR (${statusClass} = 'error' AND http_status >= 400)
            OR (${statusClass} = 'denied' AND denied_reason IS NOT NULL)
          )
        ORDER BY created_at DESC
        LIMIT ${limit} OFFSET ${offset}
      `,
    ]);

    return {
      total: Number(countRow[0]?.total ?? 0),
      items: rows.map((r) => ({
        id: r.id,
        createdAt: toIso(r.created_at),
        team: r.team,
        principal: r.principal,
        sessionKey: r.session_key,
        endpoint: r.endpoint,
        requestedModel: r.requested_model,
        modelAlias: r.model_alias,
        provider: r.provider,
        httpStatus: Number(r.http_status),
        error: r.error,
        deniedReason: r.denied_reason,
        inputTokens: Number(r.input_tokens),
        outputTokens: Number(r.output_tokens),
        cacheReadTokens: Number(r.cache_read_tokens),
        costUsd: Number(r.cost_usd),
        latencyMs: Number(r.latency_ms),
      })),
    };
  }

  async getCallDetail(id: string, includeBodies: boolean): Promise<CallDetail | null> {
    const [r] = await this.sql<
      Array<{
        id: string;
        created_at: Date;
        team: string;
        principal: string;
        session_key: string | null;
        api_format: string;
        endpoint: string;
        requested_model: string;
        model_alias: string | null;
        provider: string | null;
        upstream_model: string | null;
        zdr: boolean;
        stream: boolean;
        http_status: number;
        error: string | null;
        denied_reason: string | null;
        request_json: unknown;
        response_json: unknown;
        input_tokens: string | number;
        output_tokens: string | number;
        cache_read_tokens: string | number;
        cache_write_tokens: string | number;
        cost_usd: string | number;
        latency_ms: string | number;
      }>
    >`SELECT * FROM llm_calls WHERE id = ${id} LIMIT 1`;
    if (!r) return null;
    return {
      id: r.id,
      createdAt: toIso(r.created_at),
      team: r.team,
      principal: r.principal,
      sessionKey: r.session_key,
      apiFormat: r.api_format,
      endpoint: r.endpoint,
      requestedModel: r.requested_model,
      modelAlias: r.model_alias,
      provider: r.provider,
      upstreamModel: r.upstream_model,
      zdr: Boolean(r.zdr),
      stream: Boolean(r.stream),
      httpStatus: Number(r.http_status),
      error: r.error,
      deniedReason: r.denied_reason,
      inputTokens: Number(r.input_tokens),
      outputTokens: Number(r.output_tokens),
      cacheReadTokens: Number(r.cache_read_tokens),
      cacheWriteTokens: Number(r.cache_write_tokens),
      costUsd: Number(r.cost_usd),
      latencyMs: Number(r.latency_ms),
      requestJson: includeBodies ? r.request_json : null,
      responseJson: includeBodies ? r.response_json : null,
    };
  }

  async listAuditLog(limit: number, team?: string): Promise<PolicyAuditEntry[]> {
    const safeLimit = Math.max(1, Math.min(200, Math.floor(limit)));
    const teamFilter = team?.trim() || null;
    const rows = await this.sql<
      Array<{
        id: string;
        created_at: Date;
        actor_email: string;
        team: string;
        provider: string | null;
        action: string;
        before_json: unknown;
        after_json: unknown;
      }>
    >`
      SELECT id, created_at, actor_email, team, provider, action, before_json, after_json
      FROM policy_audit_log
      WHERE (${teamFilter}::text IS NULL OR team = ${teamFilter})
      ORDER BY created_at DESC
      LIMIT ${safeLimit}
    `;
    return rows.map((r) => ({
      id: r.id,
      createdAt: toIso(r.created_at),
      actorEmail: r.actor_email,
      team: r.team,
      provider: r.provider,
      action: r.action,
      beforeJson: r.before_json,
      afterJson: r.after_json,
    }));
  }

  async getBillingSummary(fromDay: string, toDay: string): Promise<BillingSummaryRow[]> {
    const rows = await this.sql<
      Array<{
        day: string;
        team: string;
        provider: string;
        model: string;
        calls: string | number;
        in_tok: string | number;
        out_tok: string | number;
        cache_tok: string | number;
        cost_usd: string | number;
      }>
    >`
      SELECT
        to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day,
        team,
        COALESCE(provider, 'unknown') AS provider,
        COALESCE(model_alias, requested_model) AS model,
        COUNT(*) AS calls,
        COALESCE(SUM(input_tokens), 0) AS in_tok,
        COALESCE(SUM(output_tokens), 0) AS out_tok,
        COALESCE(SUM(cache_read_tokens), 0) AS cache_tok,
        COALESCE(SUM(cost_usd), 0) AS cost_usd
      FROM llm_calls
      WHERE created_at >= ((${fromDay}::date)::timestamp AT TIME ZONE 'UTC')
        AND created_at < (((${toDay}::date + 1)::timestamp) AT TIME ZONE 'UTC')
      GROUP BY 1, 2, 3, 4
      ORDER BY 1 ASC, 2 ASC, 3 ASC, 4 ASC
    `;
    return rows.map((r) => ({
      day: r.day,
      team: r.team,
      provider: r.provider,
      model: r.model,
      calls: Number(r.calls),
      inputTokens: Number(r.in_tok),
      outputTokens: Number(r.out_tok),
      cacheReadTokens: Number(r.cache_tok),
      costUsd: Number(r.cost_usd),
    }));
  }

  async close(): Promise<void> {
    await this.sql.end({ timeout: 5 });
  }
}

/** In-memory store for fast unit tests. */
export class MemoryLlmStore implements LlmStore {
  public readonly calls: Array<LlmCallRecord & { createdAt: Date }> = [];
  public readonly policies = new Map<string, TeamPolicyRecord>();
  public readonly providerLimits = new Map<string, Map<string, TeamProviderLimitRecord>>();
  public readonly auditLog: PolicyAuditEntry[] = [];
  public settings: GatewaySettingsRecord | null = null;

  async migrate(): Promise<void> {}
  async ping(): Promise<boolean> {
    return true;
  }

  async seedTeamPolicies(defaults: TeamTokenPolicy[]): Promise<void> {
    for (const def of defaults) {
      if (this.policies.has(def.team)) continue;
      this.policies.set(def.team, {
        team: def.team,
        enabled: true,
        dailyBudgetUsd: def.dailyBudgetUsd,
        monthlyBudgetUsd: def.monthlyBudgetUsd,
        userDailyBudgetUsd: def.userDailyBudgetUsd,
        userMonthlyBudgetUsd: def.userMonthlyBudgetUsd,
        allowedModels: def.allowedModels ? [...def.allowedModels] : null,
        updatedBy: "config",
        updatedAt: new Date().toISOString(),
      });
    }
  }

  async seedGatewaySettings(defaults: GatewaySettingsDefaults): Promise<void> {
    if (this.settings) return;
    this.settings = {
      ...defaults,
      adminEmails: [...defaults.adminEmails],
      adminGithubTeams: [...defaults.adminGithubTeams],
      updatedBy: "config",
      updatedAt: new Date().toISOString(),
    };
  }

  async getGatewaySettings(defaults: GatewaySettingsDefaults): Promise<GatewaySettingsRecord> {
    if (this.settings) return this.settings;
    return {
      ...defaults,
      adminEmails: [...defaults.adminEmails],
      adminGithubTeams: [...defaults.adminGithubTeams],
      updatedBy: "config",
      updatedAt: new Date(0).toISOString(),
    };
  }

  async upsertGatewaySettings(
    defaults: GatewaySettingsDefaults,
    patch: GatewaySettingsPatch,
    actorEmail: string,
  ): Promise<GatewaySettingsRecord> {
    const before = await this.getGatewaySettings(defaults);
    const next: GatewaySettingsRecord = {
      globalDailyBudgetUsd:
        patch.globalDailyBudgetUsd !== undefined ? patch.globalDailyBudgetUsd : before.globalDailyBudgetUsd,
      globalMonthlyBudgetUsd:
        patch.globalMonthlyBudgetUsd !== undefined ? patch.globalMonthlyBudgetUsd : before.globalMonthlyBudgetUsd,
      adminEmails: patch.adminEmails !== undefined ? [...patch.adminEmails] : [...before.adminEmails],
      adminGithubTeams:
        patch.adminGithubTeams !== undefined ? [...patch.adminGithubTeams] : [...before.adminGithubTeams],
      allowOrgViewers: patch.allowOrgViewers !== undefined ? patch.allowOrgViewers : before.allowOrgViewers,
      updatedBy: actorEmail,
      updatedAt: new Date().toISOString(),
    };
    this.settings = next;
    this.auditLog.unshift({
      id: newAuditId(),
      createdAt: next.updatedAt,
      actorEmail,
      team: "_global",
      provider: null,
      action: "update_gateway_settings",
      beforeJson: before,
      afterJson: next,
    });
    return next;
  }

  async getEffectiveTeamPolicies(defaults: TeamTokenPolicy[]): Promise<Map<string, EffectiveTeamPolicy>> {
    return mergeEffectivePolicies(defaults, this.policies, this.providerLimits);
  }

  async getSpend(team: string, principal: string, provider: string | null = null): Promise<SpendSummary> {
    const now = new Date();
    const dayStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate());
    const monthStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1);
    const rpmCutoff = now.getTime() - 60_000;
    let teamDailyUsd = 0;
    let teamMonthlyUsd = 0;
    let userDailyUsd = 0;
    let userMonthlyUsd = 0;
    let providerDailyUsd = 0;
    let providerMonthlyUsd = 0;
    let providerRpmCount = 0;
    let globalDailyUsd = 0;
    let globalMonthlyUsd = 0;
    for (const c of this.calls) {
      const ts = c.createdAt.getTime();
      if (ts >= monthStart) globalMonthlyUsd += c.costUsd;
      if (ts >= dayStart) globalDailyUsd += c.costUsd;
      if (c.team !== team) continue;
      if (ts >= monthStart) {
        teamMonthlyUsd += c.costUsd;
        if (c.principal === principal) userMonthlyUsd += c.costUsd;
        if (provider && c.provider === provider) providerMonthlyUsd += c.costUsd;
      }
      if (ts >= dayStart) {
        teamDailyUsd += c.costUsd;
        if (c.principal === principal) userDailyUsd += c.costUsd;
        if (provider && c.provider === provider) providerDailyUsd += c.costUsd;
      }
      if (provider && c.provider === provider && c.deniedReason === null && ts >= rpmCutoff) {
        providerRpmCount += 1;
      }
    }
    return {
      teamDailyUsd,
      teamMonthlyUsd,
      userDailyUsd,
      userMonthlyUsd,
      providerDailyUsd,
      providerMonthlyUsd,
      providerRpmCount,
      globalDailyUsd,
      globalMonthlyUsd,
    };
  }

  async recordCall(call: LlmCallRecord): Promise<void> {
    this.calls.push({ ...call, createdAt: new Date() });
  }

  async upsertTeamPolicy(
    team: string,
    base: TeamTokenPolicy,
    patch: TeamPolicyPatch,
    actorEmail: string,
  ): Promise<TeamPolicyRecord> {
    const before = this.policies.get(team) ?? {
      team,
      enabled: true,
      dailyBudgetUsd: base.dailyBudgetUsd,
      monthlyBudgetUsd: base.monthlyBudgetUsd,
      userDailyBudgetUsd: base.userDailyBudgetUsd,
      userMonthlyBudgetUsd: base.userMonthlyBudgetUsd,
      allowedModels: base.allowedModels ? [...base.allowedModels] : null,
      updatedBy: "config",
      updatedAt: new Date(0).toISOString(),
    };
    const next: TeamPolicyRecord = {
      team,
      enabled: patch.enabled !== undefined ? patch.enabled : before.enabled,
      dailyBudgetUsd: patch.dailyBudgetUsd !== undefined ? patch.dailyBudgetUsd : before.dailyBudgetUsd,
      monthlyBudgetUsd: patch.monthlyBudgetUsd !== undefined ? patch.monthlyBudgetUsd : before.monthlyBudgetUsd,
      userDailyBudgetUsd: patch.userDailyBudgetUsd !== undefined ? patch.userDailyBudgetUsd : before.userDailyBudgetUsd,
      userMonthlyBudgetUsd:
        patch.userMonthlyBudgetUsd !== undefined ? patch.userMonthlyBudgetUsd : before.userMonthlyBudgetUsd,
      allowedModels: patch.allowedModels !== undefined ? patch.allowedModels : before.allowedModels,
      updatedBy: actorEmail,
      updatedAt: new Date().toISOString(),
    };
    this.policies.set(team, next);
    this.auditLog.unshift({
      id: newAuditId(),
      createdAt: next.updatedAt,
      actorEmail,
      team,
      provider: null,
      action: "update_team_policy",
      beforeJson: before,
      afterJson: next,
    });
    return next;
  }

  async upsertTeamProviderLimit(
    team: string,
    provider: string,
    patch: TeamProviderLimitPatch,
    actorEmail: string,
  ): Promise<TeamProviderLimitRecord> {
    let byProv = this.providerLimits.get(team);
    if (!byProv) {
      byProv = new Map();
      this.providerLimits.set(team, byProv);
    }
    const before = byProv.get(provider) ?? null;
    const next: TeamProviderLimitRecord = {
      team,
      provider,
      enabled: patch.enabled !== undefined ? patch.enabled : (before?.enabled ?? true),
      dailyBudgetUsd: patch.dailyBudgetUsd !== undefined ? patch.dailyBudgetUsd : (before?.dailyBudgetUsd ?? null),
      monthlyBudgetUsd:
        patch.monthlyBudgetUsd !== undefined ? patch.monthlyBudgetUsd : (before?.monthlyBudgetUsd ?? null),
      rpmLimit: patch.rpmLimit !== undefined ? patch.rpmLimit : (before?.rpmLimit ?? null),
      updatedBy: actorEmail,
      updatedAt: new Date().toISOString(),
    };
    byProv.set(provider, next);
    this.auditLog.unshift({
      id: newAuditId(),
      createdAt: next.updatedAt,
      actorEmail,
      team,
      provider,
      action: "update_provider_limit",
      beforeJson: before,
      afterJson: next,
    });
    return next;
  }

  async deleteTeamProviderLimit(team: string, provider: string, actorEmail: string): Promise<boolean> {
    const byProv = this.providerLimits.get(team);
    const before = byProv?.get(provider);
    if (!before || !byProv) return false;
    byProv.delete(provider);
    this.auditLog.unshift({
      id: newAuditId(),
      createdAt: new Date().toISOString(),
      actorEmail,
      team,
      provider,
      action: "delete_provider_limit",
      beforeJson: before,
      afterJson: null,
    });
    return true;
  }

  async getOverview(days: number): Promise<OverviewStats> {
    const safeDays = Math.max(1, Math.min(90, Math.floor(days)));
    const now = new Date();
    const dayStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate());
    const monthStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1);
    const rangeStart = dayStart - (safeDays - 1) * 86_400_000;

    let todayUsd = 0;
    let monthUsd = 0;
    let rangeUsd = 0;
    let rangeCalls = 0;
    let rangeErrors = 0;
    let rangeDenied = 0;
    let rangeInputTokens = 0;
    let rangeOutputTokens = 0;
    let rangeCacheReadTokens = 0;
    const dailyTeam = new Map<string, DailySeriesRow>();
    const dailyProv = new Map<string, DailySeriesRow>();
    const byProv = new Map<string, ProviderBreakdownRow>();
    const byModel = new Map<string, ModelBreakdownRow>();
    const byUser = new Map<string, UserBreakdownRow>();

    for (const c of this.calls) {
      const ts = c.createdAt.getTime();
      if (ts >= dayStart) todayUsd += c.costUsd;
      if (ts >= monthStart) monthUsd += c.costUsd;
      if (ts < rangeStart) continue;

      rangeUsd += c.costUsd;
      rangeCalls += 1;
      if (c.httpStatus >= 400) rangeErrors += 1;
      if (c.deniedReason) rangeDenied += 1;
      rangeInputTokens += c.inputTokens;
      rangeOutputTokens += c.outputTokens;
      rangeCacheReadTokens += c.cacheReadTokens;

      const day = c.createdAt.toISOString().slice(0, 10);
      const prov = c.provider ?? "unknown";
      const model = c.modelAlias ?? c.requestedModel;

      const tk = `${day}|${c.team}`;
      const dt = dailyTeam.get(tk) ?? { day, key: c.team, costUsd: 0, calls: 0 };
      dt.costUsd += c.costUsd;
      dt.calls += 1;
      dailyTeam.set(tk, dt);

      const pk = `${day}|${prov}`;
      const dp = dailyProv.get(pk) ?? { day, key: prov, costUsd: 0, calls: 0 };
      dp.costUsd += c.costUsd;
      dp.calls += 1;
      dailyProv.set(pk, dp);

      const pr = byProv.get(prov) ?? {
        provider: prov,
        calls: 0,
        errors: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        costUsd: 0,
      };
      pr.calls += 1;
      if (c.httpStatus >= 400) pr.errors += 1;
      pr.inputTokens += c.inputTokens;
      pr.outputTokens += c.outputTokens;
      pr.cacheReadTokens += c.cacheReadTokens;
      pr.costUsd += c.costUsd;
      byProv.set(prov, pr);

      const mk = `${model}|${prov}`;
      const mr = byModel.get(mk) ?? {
        model,
        provider: prov,
        calls: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        costUsd: 0,
      };
      mr.calls += 1;
      mr.inputTokens += c.inputTokens;
      mr.outputTokens += c.outputTokens;
      mr.cacheReadTokens += c.cacheReadTokens;
      mr.costUsd += c.costUsd;
      byModel.set(mk, mr);

      const uk = `${c.team}|${c.principal}`;
      const ur = byUser.get(uk) ?? { team: c.team, principal: c.principal, calls: 0, costUsd: 0 };
      ur.calls += 1;
      ur.costUsd += c.costUsd;
      byUser.set(uk, ur);
    }

    return {
      days: safeDays,
      todayUsd,
      monthUsd,
      rangeUsd,
      rangeCalls,
      rangeErrors,
      rangeDenied,
      rangeInputTokens,
      rangeOutputTokens,
      rangeCacheReadTokens,
      dailyByTeam: [...dailyTeam.values()].sort((a, b) => a.day.localeCompare(b.day) || b.costUsd - a.costUsd),
      dailyByProvider: [...dailyProv.values()].sort((a, b) => a.day.localeCompare(b.day) || b.costUsd - a.costUsd),
      byProvider: [...byProv.values()].sort((a, b) => b.costUsd - a.costUsd),
      byModel: [...byModel.values()].sort((a, b) => b.costUsd - a.costUsd),
      topUsers: [...byUser.values()].sort((a, b) => b.costUsd - a.costUsd).slice(0, 15),
    };
  }

  async getTeamSpendBreakdown(): Promise<Map<string, TeamSpendBreakdown>> {
    const now = new Date();
    const dayStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate());
    const monthStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1);
    const out = new Map<string, TeamSpendBreakdown>();
    for (const c of this.calls) {
      const ts = c.createdAt.getTime();
      if (ts < monthStart) continue;
      let entry = out.get(c.team);
      if (!entry) {
        entry = { team: c.team, todayUsd: 0, monthUsd: 0, todayCalls: 0, monthCalls: 0, providers: {} };
        out.set(c.team, entry);
      }
      const prov = c.provider ?? "unknown";
      const pe = (entry.providers[prov] ??= { todayUsd: 0, monthUsd: 0, todayCalls: 0, monthCalls: 0 });
      entry.monthUsd += c.costUsd;
      entry.monthCalls += 1;
      pe.monthUsd += c.costUsd;
      pe.monthCalls += 1;
      if (ts >= dayStart) {
        entry.todayUsd += c.costUsd;
        entry.todayCalls += 1;
        pe.todayUsd += c.costUsd;
        pe.todayCalls += 1;
      }
    }
    return out;
  }

  async listCalls(filter: CallsFilter): Promise<{ items: CallListItem[]; total: number }> {
    const limit = Math.max(1, Math.min(200, Math.floor(filter.limit ?? 50)));
    const offset = Math.max(0, Math.floor(filter.offset ?? 0));
    const filtered = [...this.calls]
      .reverse()
      .filter((c) => {
        if (filter.team && c.team !== filter.team) return false;
        if (filter.provider && c.provider !== filter.provider) return false;
        if (filter.model && c.modelAlias !== filter.model && c.requestedModel !== filter.model) return false;
        if (filter.principal && !c.principal.toLowerCase().includes(filter.principal.toLowerCase())) return false;
        if (filter.statusClass === "ok" && c.httpStatus >= 400) return false;
        if (filter.statusClass === "error" && c.httpStatus < 400) return false;
        if (filter.statusClass === "denied" && !c.deniedReason) return false;
        return true;
      });
    return {
      total: filtered.length,
      items: filtered.slice(offset, offset + limit).map((c) => ({
        id: c.id,
        createdAt: c.createdAt.toISOString(),
        team: c.team,
        principal: c.principal,
        sessionKey: c.sessionKey,
        endpoint: c.endpoint,
        requestedModel: c.requestedModel,
        modelAlias: c.modelAlias,
        provider: c.provider,
        httpStatus: c.httpStatus,
        error: c.error,
        deniedReason: c.deniedReason,
        inputTokens: c.inputTokens,
        outputTokens: c.outputTokens,
        cacheReadTokens: c.cacheReadTokens,
        costUsd: c.costUsd,
        latencyMs: c.latencyMs,
      })),
    };
  }

  async getCallDetail(id: string, includeBodies: boolean): Promise<CallDetail | null> {
    const c = this.calls.find((x) => x.id === id);
    if (!c) return null;
    return {
      id: c.id,
      createdAt: c.createdAt.toISOString(),
      team: c.team,
      principal: c.principal,
      sessionKey: c.sessionKey,
      apiFormat: c.apiFormat,
      endpoint: c.endpoint,
      requestedModel: c.requestedModel,
      modelAlias: c.modelAlias,
      provider: c.provider,
      upstreamModel: c.upstreamModel,
      zdr: c.zdr,
      stream: c.stream,
      httpStatus: c.httpStatus,
      error: c.error,
      deniedReason: c.deniedReason,
      inputTokens: c.inputTokens,
      outputTokens: c.outputTokens,
      cacheReadTokens: c.cacheReadTokens,
      cacheWriteTokens: c.cacheWriteTokens,
      costUsd: c.costUsd,
      latencyMs: c.latencyMs,
      requestJson: includeBodies ? c.requestJson : null,
      responseJson: includeBodies ? c.responseJson : null,
    };
  }

  async listAuditLog(limit: number, team?: string): Promise<PolicyAuditEntry[]> {
    return this.auditLog.filter((a) => !team || a.team === team).slice(0, Math.max(1, limit));
  }

  async getBillingSummary(fromDay: string, toDay: string): Promise<BillingSummaryRow[]> {
    const agg = new Map<string, BillingSummaryRow>();
    for (const c of this.calls) {
      const day = c.createdAt.toISOString().slice(0, 10);
      if (day < fromDay || day > toDay) continue;
      const provider = c.provider ?? "unknown";
      const model = c.modelAlias ?? c.requestedModel;
      const key = `${day}|${c.team}|${provider}|${model}`;
      const row = agg.get(key) ?? {
        day,
        team: c.team,
        provider,
        model,
        calls: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        costUsd: 0,
      };
      row.calls += 1;
      row.inputTokens += c.inputTokens;
      row.outputTokens += c.outputTokens;
      row.cacheReadTokens += c.cacheReadTokens;
      row.costUsd += c.costUsd;
      agg.set(key, row);
    }
    return [...agg.values()].sort(
      (a, b) => a.day.localeCompare(b.day) || a.team.localeCompare(b.team) || a.provider.localeCompare(b.provider),
    );
  }

  async close(): Promise<void> {}
}
