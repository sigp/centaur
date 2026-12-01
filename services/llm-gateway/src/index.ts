import { readFileSync } from "fs";
import { createAdminApp } from "./admin-app";
import { createGatewayApp, createOpsApp } from "./app";
import { loadTeamsConfig } from "./auth";
import { createCfAccessAuthenticator } from "./cf-access";
import { loadConfig } from "./config";
import { PostgresLlmStore, type GatewaySettingsDefaults } from "./db";
import { MetricsRegistry } from "./metrics";
import { loadModelsFile } from "./models-file";
import { PolicyCache } from "./policy-cache";

async function main(): Promise<void> {
  const cfg = loadConfig();
  if (!cfg.databaseUrl) {
    throw new Error("DATABASE_URL is required");
  }

  const modelsFile = loadModelsFile(cfg.modelsFile);
  const teamPolicies = loadTeamsConfig(cfg.teamsConfigFile);
  const store = new PostgresLlmStore(cfg.databaseUrl);
  const settingsDefaults: GatewaySettingsDefaults = {
    globalDailyBudgetUsd: cfg.globalDailyBudgetUsd,
    globalMonthlyBudgetUsd: cfg.globalMonthlyBudgetUsd,
    adminEmails: [...cfg.adminEmails].sort(),
    adminGithubTeams: [...cfg.adminGithubTeams].sort(),
    allowOrgViewers: cfg.allowOrgViewers,
  };

  await store.migrate();
  await store.seedTeamPolicies(teamPolicies);
  await store.seedGatewaySettings(settingsDefaults);

  const policyCache = new PolicyCache(store, teamPolicies, 5_000, settingsDefaults);
  const metrics = new MetricsRegistry();
  const apiApp = createGatewayApp({
    modelsFile,
    teamPolicies,
    store,
    metrics,
    upstreamTimeoutMs: cfg.upstreamTimeoutMs,
    maxBodyBytes: cfg.maxBodyBytes,
    captureBodies: cfg.captureBodies,
    policyCache,
  });
  const opsApp = createOpsApp({ store, metrics });

  const tls = cfg.tlsCertFile && cfg.tlsKeyFile
    ? {
        cert: readFileSync(cfg.tlsCertFile, "utf8"),
        key: readFileSync(cfg.tlsKeyFile, "utf8"),
      }
    : undefined;

  const apiServer = Bun.serve({
    hostname: "0.0.0.0",
    port: cfg.port,
    idleTimeout: 255,
    tls,
    fetch(req, server) {
      return apiApp.fetch(req, { server });
    },
  });

  const opsServer = Bun.serve({
    hostname: "0.0.0.0",
    port: cfg.metricsPort,
    fetch: opsApp.fetch,
  });

  const adminServer = cfg.adminPort
    ? Bun.serve({
        hostname: "0.0.0.0",
        port: cfg.adminPort,
        fetch: createAdminApp({
          modelsFile,
          teamPolicies,
          store,
          policyCache,
          settingsDefaults,
          environment: cfg.environment,
          authenticate: createCfAccessAuthenticator({
            teamDomain: cfg.cfAccessTeamDomain,
            audience: cfg.cfAccessAud,
            githubOrg: cfg.cfAccessGithubOrg,
            adminEmails: cfg.adminEmails,
            adminGithubTeams: cfg.adminGithubTeams,
            allowOrgViewers: cfg.allowOrgViewers,
            getPolicy: async () => {
              const s = await policyCache.getSettings();
              return {
                adminEmails: new Set(s.adminEmails.map((e) => e.toLowerCase())),
                adminGithubTeams: new Set(s.adminGithubTeams.map((t) => t.toLowerCase())),
                allowOrgViewers: s.allowOrgViewers,
              };
            },
          }),
        }).fetch,
      })
    : null;

  console.log(
    JSON.stringify({
      level: "info",
      event: "started",
      api_port: apiServer.port,
      tls: Boolean(tls),
      metrics_port: opsServer.port,
      admin_port: adminServer?.port ?? null,
      cf_access_enabled: Boolean(cfg.cfAccessTeamDomain && cfg.cfAccessAud),
      models: modelsFile.models.length,
      providers: Object.keys(modelsFile.providers).length,
      teams: teamPolicies.length,
    }),
  );

  let shuttingDown = false;
  const shutdown = async (signal: string) => {
    if (shuttingDown) return;
    shuttingDown = true;
    console.log(JSON.stringify({ level: "info", event: "shutdown", signal }));
    apiServer.stop(true);
    opsServer.stop(true);
    adminServer?.stop(true);
    await store.close();
    process.exit(0);
  };

  process.on("SIGTERM", () => void shutdown("SIGTERM"));
  process.on("SIGINT", () => void shutdown("SIGINT"));
}

main().catch((err) => {
  console.error(JSON.stringify({ level: "fatal", event: "startup_failed", error: String(err) }));
  process.exit(1);
});
