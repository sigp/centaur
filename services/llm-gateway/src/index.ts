import { readFileSync } from "fs";
import { createGatewayApp, createOpsApp } from "./app";
import { loadTeamsConfig } from "./auth";
import { loadConfig } from "./config";
import { PostgresLlmStore } from "./db";
import { MetricsRegistry } from "./metrics";
import { loadModelsFile } from "./models-file";

async function main(): Promise<void> {
  const cfg = loadConfig();
  if (!cfg.databaseUrl) {
    throw new Error("DATABASE_URL is required");
  }

  const modelsFile = loadModelsFile(cfg.modelsFile);
  const teamPolicies = loadTeamsConfig(cfg.teamsConfigFile);
  const store = new PostgresLlmStore(cfg.databaseUrl);
  await store.migrate();

  const metrics = new MetricsRegistry();
  const apiApp = createGatewayApp({
    modelsFile,
    teamPolicies,
    store,
    metrics,
    upstreamTimeoutMs: cfg.upstreamTimeoutMs,
    maxBodyBytes: cfg.maxBodyBytes,
    captureBodies: cfg.captureBodies,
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

  console.log(
    JSON.stringify({
      level: "info",
      event: "started",
      api_port: apiServer.port,
      tls: Boolean(tls),
      metrics_port: opsServer.port,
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
