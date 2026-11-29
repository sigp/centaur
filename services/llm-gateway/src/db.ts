import { randomUUID } from "crypto";
import postgres, { type Sql } from "postgres";

export interface SpendSummary {
  teamDailyUsd: number;
  teamMonthlyUsd: number;
  userDailyUsd: number;
  userMonthlyUsd: number;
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

export interface LlmStore {
  migrate(): Promise<void>;
  ping(): Promise<boolean>;
  getSpend(team: string, principal: string): Promise<SpendSummary>;
  recordCall(call: LlmCallRecord): Promise<void>;
  close(): Promise<void>;
}

export function newCallId(): string {
  return `call_${randomUUID().replace(/-/g, "")}`;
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
    await this.sql`CREATE INDEX IF NOT EXISTS idx_llm_calls_model_created ON llm_calls (model_alias, created_at DESC)`;
  }

  async ping(): Promise<boolean> {
    try {
      await this.sql`SELECT 1`;
      return true;
    } catch {
      return false;
    }
  }

  async getSpend(team: string, principal: string): Promise<SpendSummary> {
    const [row] = await this.sql<
      Array<{
        team_daily: string | number;
        team_monthly: string | number;
        user_daily: string | number;
        user_monthly: string | number;
      }>
    >`
      SELECT
        COALESCE(SUM(CASE WHEN created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS team_daily,
        COALESCE(SUM(cost_usd), 0) AS team_monthly,
        COALESCE(SUM(CASE WHEN principal = ${principal} AND created_at >= date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' THEN cost_usd ELSE 0 END), 0) AS user_daily,
        COALESCE(SUM(CASE WHEN principal = ${principal} THEN cost_usd ELSE 0 END), 0) AS user_monthly
      FROM llm_calls
      WHERE team = ${team}
        AND created_at >= date_trunc('month', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'
    `;
    return {
      teamDailyUsd: Number(row?.team_daily ?? 0),
      teamMonthlyUsd: Number(row?.team_monthly ?? 0),
      userDailyUsd: Number(row?.user_daily ?? 0),
      userMonthlyUsd: Number(row?.user_monthly ?? 0),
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

  async close(): Promise<void> {
    await this.sql.end({ timeout: 5 });
  }
}

/** In-memory store for fast unit tests. */
export class MemoryLlmStore implements LlmStore {
  public readonly calls: Array<LlmCallRecord & { createdAt: Date }> = [];

  async migrate(): Promise<void> {}
  async ping(): Promise<boolean> {
    return true;
  }

  async getSpend(team: string, principal: string): Promise<SpendSummary> {
    const now = new Date();
    const dayStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate());
    const monthStart = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1);
    let teamDailyUsd = 0;
    let teamMonthlyUsd = 0;
    let userDailyUsd = 0;
    let userMonthlyUsd = 0;
    for (const c of this.calls) {
      if (c.team !== team) continue;
      const ts = c.createdAt.getTime();
      if (ts >= monthStart) {
        teamMonthlyUsd += c.costUsd;
        if (c.principal === principal) userMonthlyUsd += c.costUsd;
      }
      if (ts >= dayStart) {
        teamDailyUsd += c.costUsd;
        if (c.principal === principal) userDailyUsd += c.costUsd;
      }
    }
    return { teamDailyUsd, teamMonthlyUsd, userDailyUsd, userMonthlyUsd };
  }

  async recordCall(call: LlmCallRecord): Promise<void> {
    this.calls.push({ ...call, createdAt: new Date() });
  }

  async close(): Promise<void> {}
}
