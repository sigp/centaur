export interface GatewayConfig {
  port: number;
  metricsPort: number;
  adminPort: number | null;
  tlsCertFile: string | null;
  tlsKeyFile: string | null;
  modelsFile: string;
  teamsConfigFile: string;
  databaseUrl: string;
  upstreamTimeoutMs: number;
  maxBodyBytes: number;
  captureBodies: boolean;
  environment: string;
  cfAccessTeamDomain: string | null;
  cfAccessAud: string | null;
  cfAccessGithubOrg: string;
  adminEmails: Set<string>;
  adminGithubTeams: Set<string>;
  allowOrgViewers: boolean;
  globalDailyBudgetUsd: number | null;
  globalMonthlyBudgetUsd: number | null;
}

function intEnv(name: string, fallback: number): number {
  const raw = process.env[name]?.trim();
  if (!raw) return fallback;
  const parsed = Number(raw);
  if (!Number.isInteger(parsed) || parsed <= 0) {
    throw new Error(`${name} must be a positive integer, got '${raw}'`);
  }
  return parsed;
}

function optionalPortEnv(name: string, fallback: number | null): number | null {
  const raw = process.env[name]?.trim();
  if (!raw) return fallback;
  const parsed = Number(raw);
  if (parsed === 0) return null;
  if (!Number.isInteger(parsed) || parsed <= 0) {
    throw new Error(`${name} must be a non-negative integer, got '${raw}'`);
  }
  return parsed;
}

function boolEnv(name: string, fallback: boolean): boolean {
  const raw = process.env[name]?.trim().toLowerCase();
  if (!raw) return fallback;
  if (raw === "true" || raw === "1" || raw === "yes") return true;
  if (raw === "false" || raw === "0" || raw === "no") return false;
  throw new Error(`${name} must be true or false, got '${raw}'`);
}

function optionalNonNegFloatEnv(name: string): number | null {
  const raw = process.env[name]?.trim();
  if (!raw) return null;
  const parsed = Number(raw);
  if (!Number.isFinite(parsed) || parsed < 0) {
    throw new Error(`${name} must be a non-negative number, got '${raw}'`);
  }
  return parsed;
}

function csvSet(name: string, fallback: string[] = []): Set<string> {
  const raw = process.env[name]?.trim();
  const items = raw ? raw.split(",") : fallback;
  return new Set(items.map((s) => s.trim().toLowerCase()).filter(Boolean));
}

export function loadConfig(): GatewayConfig {
  const tlsCertFile = process.env.TLS_CERT_FILE?.trim() || null;
  const tlsKeyFile = process.env.TLS_KEY_FILE?.trim() || null;
  if (Boolean(tlsCertFile) !== Boolean(tlsKeyFile)) {
    throw new Error("TLS_CERT_FILE and TLS_KEY_FILE must both be set or both unset");
  }
  return {
    port: intEnv("PORT", 8443),
    metricsPort: intEnv("METRICS_PORT", 9090),
    adminPort: optionalPortEnv("ADMIN_PORT", 8080),
    tlsCertFile,
    tlsKeyFile,
    modelsFile: process.env.MODELS_FILE?.trim() || "/app/models.yml",
    teamsConfigFile: process.env.TEAMS_CONFIG_FILE?.trim() || "/etc/llm-gateway/teams.json",
    databaseUrl: process.env.DATABASE_URL?.trim() || "",
    upstreamTimeoutMs: intEnv("UPSTREAM_TIMEOUT_MS", 300_000),
    maxBodyBytes: intEnv("MAX_BODY_BYTES", 32 * 1024 * 1024),
    captureBodies: boolEnv("CAPTURE_BODIES", true),
    environment: process.env.GATEWAY_ENVIRONMENT?.trim() || "production",
    cfAccessTeamDomain: process.env.CF_ACCESS_TEAM_DOMAIN?.trim() || null,
    cfAccessAud: process.env.CF_ACCESS_AUD?.trim() || null,
    cfAccessGithubOrg: process.env.CF_ACCESS_GITHUB_ORG?.trim() || "sigp",
    adminEmails: csvSet("ADMIN_EMAILS"),
    adminGithubTeams: csvSet("ADMIN_GITHUB_TEAMS", ["devops", "devops-leads", "sigp-devops", "executive-directors"]),
    allowOrgViewers: boolEnv("ALLOW_ORG_VIEWERS", true),
    globalDailyBudgetUsd: optionalNonNegFloatEnv("GLOBAL_DAILY_BUDGET_USD"),
    globalMonthlyBudgetUsd: optionalNonNegFloatEnv("GLOBAL_MONTHLY_BUDGET_USD"),
  };
}
