import { Hono, type Context } from "hono";
import { authenticateCaller, type CallerIdentity, type TeamTokenPolicy } from "./auth";
import { createBedrockAnthropicSseTransform } from "./bedrock-stream";
import { newCallId, type EffectiveTeamPolicy, type GatewaySettingsRecord, type LlmStore } from "./db";
import { MetricsRegistry } from "./metrics";
import type { ModelFormat, ModelsFile } from "./models-file";
import { PolicyCache } from "./policy-cache";
import {
  buildUpstream,
  callUpstream,
  collectAllHeaderSecrets,
  computeCostUsd,
  extractUsage,
  openUpstreamStream,
  PolicyError,
  resolveModel,
  type EnvMap,
  type FetchLike,
} from "./providers";
import { replaceSecrets, scrubSecrets, SecretStreamRedactor } from "./scrub";
import { assemblerFor, SseDecoder, type GatewayEndpoint } from "./streaming";

export interface GatewayDeps {
  modelsFile: ModelsFile;
  teamPolicies: TeamTokenPolicy[];
  store: LlmStore;
  metrics: MetricsRegistry;
  upstreamTimeoutMs: number;
  maxBodyBytes: number;
  captureBodies: boolean;
  fetchImpl?: FetchLike;
  providerEnv?: EnvMap;
  policyCache?: PolicyCache;
}

function errorJson(c: Context, status: number, message: string, type = "gateway_error") {
  return c.json({ error: { type, message } }, status as 400);
}

function disableBunTimeout(c: Context): void {
  const server = (c.env as { server?: { timeout?: (r: Request, s: number) => void } } | undefined)?.server;
  server?.timeout?.(c.req.raw, 0);
}

async function checkBudgets(
  store: LlmStore,
  caller: CallerIdentity,
  effective: EffectiveTeamPolicy,
  settings: GatewaySettingsRecord,
  providerId: string,
): Promise<void> {
  const providerLimit = effective.providerLimits.get(providerId) ?? null;
  if (providerLimit && !providerLimit.enabled) {
    throw new PolicyError(
      `provider '${providerId}' is disabled for team '${caller.team}'`,
      403,
      "provider_disabled",
    );
  }

  const spend = await store.getSpend(caller.team, caller.principal, providerId);
  if (settings.globalDailyBudgetUsd !== null && spend.globalDailyUsd >= settings.globalDailyBudgetUsd) {
    throw new PolicyError(
      `organization daily budget exceeded ($${spend.globalDailyUsd.toFixed(2)} / $${settings.globalDailyBudgetUsd.toFixed(2)})`,
      402,
      "global_daily",
    );
  }
  if (settings.globalMonthlyBudgetUsd !== null && spend.globalMonthlyUsd >= settings.globalMonthlyBudgetUsd) {
    throw new PolicyError(
      `organization monthly budget exceeded ($${spend.globalMonthlyUsd.toFixed(2)} / $${settings.globalMonthlyBudgetUsd.toFixed(2)})`,
      402,
      "global_monthly",
    );
  }
  if (spend.teamDailyUsd >= effective.dailyBudgetUsd) {
    throw new PolicyError(
      `team '${caller.team}' daily budget exceeded ($${spend.teamDailyUsd.toFixed(2)} / $${effective.dailyBudgetUsd.toFixed(2)})`,
      402,
      "team_daily",
    );
  }
  if (spend.teamMonthlyUsd >= effective.monthlyBudgetUsd) {
    throw new PolicyError(
      `team '${caller.team}' monthly budget exceeded ($${spend.teamMonthlyUsd.toFixed(2)} / $${effective.monthlyBudgetUsd.toFixed(2)})`,
      402,
      "team_monthly",
    );
  }
  if (
    providerLimit &&
    providerLimit.dailyBudgetUsd !== null &&
    spend.providerDailyUsd >= providerLimit.dailyBudgetUsd
  ) {
    throw new PolicyError(
      `team '${caller.team}' daily budget for provider '${providerId}' exceeded ($${spend.providerDailyUsd.toFixed(2)} / $${providerLimit.dailyBudgetUsd.toFixed(2)})`,
      402,
      "provider_daily",
    );
  }
  if (
    providerLimit &&
    providerLimit.monthlyBudgetUsd !== null &&
    spend.providerMonthlyUsd >= providerLimit.monthlyBudgetUsd
  ) {
    throw new PolicyError(
      `team '${caller.team}' monthly budget for provider '${providerId}' exceeded ($${spend.providerMonthlyUsd.toFixed(2)} / $${providerLimit.monthlyBudgetUsd.toFixed(2)})`,
      402,
      "provider_monthly",
    );
  }
  if (effective.userDailyBudgetUsd !== null && spend.userDailyUsd >= effective.userDailyBudgetUsd) {
    throw new PolicyError(
      `principal '${caller.principal}' daily budget exceeded ($${spend.userDailyUsd.toFixed(2)} / $${effective.userDailyBudgetUsd.toFixed(2)})`,
      402,
      "user_daily",
    );
  }
  if (effective.userMonthlyBudgetUsd !== null && spend.userMonthlyUsd >= effective.userMonthlyBudgetUsd) {
    throw new PolicyError(
      `principal '${caller.principal}' monthly budget exceeded ($${spend.userMonthlyUsd.toFixed(2)} / $${effective.userMonthlyBudgetUsd.toFixed(2)})`,
      402,
      "user_monthly",
    );
  }
  if (providerLimit && providerLimit.rpmLimit !== null && spend.providerRpmCount >= providerLimit.rpmLimit) {
    throw new PolicyError(
      `team '${caller.team}' rate limit for provider '${providerId}' exceeded (${spend.providerRpmCount} / ${providerLimit.rpmLimit} rpm)`,
      429,
      "provider_rpm",
    );
  }
}

export function createGatewayApp(deps: GatewayDeps): Hono {
  const app = new Hono();
  const fetchImpl = deps.fetchImpl ?? fetch;
  const policyCache = deps.policyCache ?? new PolicyCache(deps.store, deps.teamPolicies);

  app.get("/healthz", async (c) => {
    const ok = await deps.store.ping();
    return c.json({ status: ok ? "ok" : "degraded" }, ok ? 200 : 503);
  });

  // Read-only model/provider catalog (zero secrets) for sandbox omp/codex config generation.
  app.get("/v1/catalog", (c) => {
    const { modelsFile } = deps;
    return c.json({
      providers: Object.fromEntries(
        Object.entries(modelsFile.providers).map(([id, p]) => [
          id,
          {
            id: p.id,
            name: p.name,
            format: p.format,
            ...(p.omp_api ? { omp_api: p.omp_api } : {}),
            zdr: p.zdr,
            key_env: p.key_env,
            key_header: p.key_header,
          },
        ]),
      ),
      models: modelsFile.models.map((m) => ({
        alias: m.alias,
        provider: m.provider,
        name: m.name,
        price: m.price,
        omp: m.omp,
      })),
      default_model: modelsFile.default_model,
      roles: modelsFile.roles,
      retired: modelsFile.retired,
    });
  });

  const handleListModels = async (c: Context) => {
    const caller = authenticateCaller(c.req.raw.headers, deps.teamPolicies);
    const effective = caller ? await policyCache.getForTeam(caller.team) : null;
    const models = deps.modelsFile.models.filter((m) => {
      const p = deps.modelsFile.providers[m.provider];
      if (!p) return false;
      if (caller) {
        if (effective && !effective.enabled) return false;
        const provLimit = effective?.providerLimits.get(p.id);
        if (provLimit && !provLimit.enabled) return false;
        const requireZdr = effective ? effective.requireZdr : caller.policy.requireZdr;
        const allowedModels = effective ? effective.allowedModels : caller.policy.allowedModels;
        if (requireZdr && !p.zdr) return false;
        if (allowedModels && !allowedModels.has(m.alias)) return false;
        return true;
      }
      return p.zdr;
    });
    return c.json({
      object: "list",
      data: models.map((m) => ({
        id: m.alias,
        object: "model",
        owned_by: m.provider,
        zdr: deps.modelsFile.providers[m.provider]!.zdr,
      })),
    });
  };

  app.get("/v1/models", handleListModels);
  app.get("/v1/openai/models", handleListModels);

  async function handleLlm(c: Context, format: ModelFormat, endpoint: GatewayEndpoint): Promise<Response> {
    const caller = authenticateCaller(c.req.raw.headers, deps.teamPolicies);
    if (!caller) {
      return errorJson(c, 401, "missing or invalid gateway token", "authentication_error");
    }

    disableBunTimeout(c);
    const rawText = await c.req.text();
    if (Buffer.byteLength(rawText, "utf8") > deps.maxBodyBytes) {
      return errorJson(c, 413, "request body too large", "invalid_request_error");
    }
    let body: Record<string, unknown>;
    try {
      const parsed = JSON.parse(rawText) as unknown;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        return errorJson(c, 400, "request body must be a JSON object", "invalid_request_error");
      }
      body = parsed as Record<string, unknown>;
    } catch {
      return errorJson(c, 400, "request body must be valid JSON", "invalid_request_error");
    }

    const providerEnv = deps.providerEnv ?? process.env;
    const secrets = collectAllHeaderSecrets(c.req.raw.headers, deps.modelsFile, caller.rawToken, providerEnv);
    const requestedModel = typeof body.model === "string" ? body.model.trim() : "";
    if (!requestedModel) {
      return errorJson(c, 400, "model is required", "invalid_request_error");
    }
    const streaming = body.stream === true;
    const callId = newCallId();
    const captureBodies = deps.captureBodies && caller.policy.captureBodies;
    const safeRequest = captureBodies ? scrubSecrets(body, secrets) : null;

    const recordDenied = async (err: PolicyError, modelAlias: string | null, provider: string | null, zdr: boolean) => {
      const safeMsg = replaceSecrets(err.message, secrets);
      await deps.store.recordCall({
        id: callId,
        team: caller.team,
        principal: caller.principal,
        sessionKey: caller.sessionKey,
        source: caller.source,
        apiFormat: format,
        endpoint,
        requestedModel,
        modelAlias,
        provider,
        upstreamModel: null,
        zdr,
        stream: streaming,
        httpStatus: err.status,
        error: safeMsg,
        deniedReason: err.code,
        requestJson: safeRequest,
        responseJson: null,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        costUsd: 0,
        latencyMs: 0,
      });
      deps.metrics.recordRequest({
        team: caller.team,
        model: modelAlias ?? requestedModel,
        provider: provider ?? "unknown",
        apiFormat: format,
        status: err.status,
        latencyMs: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        costUsd: 0,
        budgetRefused: err.status === 402 ? err.code : null,
      });
      c.header("X-Llm-Gateway-Call-Id", callId);
      const errType =
        err.status === 402 ? "budget_exceeded" : err.status === 429 ? "rate_limit_exceeded" : "gateway_policy_error";
      return errorJson(c, err.status, safeMsg, errType);
    };

    const effective: EffectiveTeamPolicy = (await policyCache.getForTeam(caller.team)) ?? {
      team: caller.team,
      enabled: true,
      requireZdr: caller.policy.requireZdr,
      dailyBudgetUsd: caller.policy.dailyBudgetUsd,
      monthlyBudgetUsd: caller.policy.monthlyBudgetUsd,
      userDailyBudgetUsd: caller.policy.userDailyBudgetUsd,
      userMonthlyBudgetUsd: caller.policy.userMonthlyBudgetUsd,
      allowedModels: caller.policy.allowedModels,
      providerLimits: new Map(),
      updatedBy: "config",
      updatedAt: new Date(0).toISOString(),
    };

    if (!effective.enabled) {
      return recordDenied(
        new PolicyError(`team '${caller.team}' is disabled`, 403, "team_disabled"),
        null,
        null,
        false,
      );
    }

    const effectiveTokenPolicy: TeamTokenPolicy = {
      ...caller.policy,
      requireZdr: effective.requireZdr,
      dailyBudgetUsd: effective.dailyBudgetUsd,
      monthlyBudgetUsd: effective.monthlyBudgetUsd,
      userDailyBudgetUsd: effective.userDailyBudgetUsd,
      userMonthlyBudgetUsd: effective.userMonthlyBudgetUsd,
      allowedModels: effective.allowedModels,
    };

    let resolved;
    try {
      resolved = resolveModel(deps.modelsFile, requestedModel, effectiveTokenPolicy, format);
    } catch (err) {
      if (err instanceof PolicyError) return recordDenied(err, null, null, false);
      throw err;
    }

    try {
      const settings = await policyCache.getSettings();
      await checkBudgets(deps.store, caller, effective, settings, resolved.provider.id);
    } catch (err) {
      if (err instanceof PolicyError) {
        return recordDenied(err, resolved.model.alias, resolved.provider.id, resolved.provider.zdr);
      }
      throw err;
    }

    let built;
    try {
      built = buildUpstream(resolved, endpoint, body, c.req.raw.headers, streaming, providerEnv);
    } catch (err) {
      if (err instanceof PolicyError) {
        return recordDenied(err, resolved.model.alias, resolved.provider.id, resolved.provider.zdr);
      }
      throw err;
    }
    if (!secrets.includes(built.key)) secrets.push(built.key);

    const persistOutcome = async (opts: { status: number; body: unknown; error: string | null; latencyMs: number }) => {
      const usage = extractUsage(endpoint, opts.body);
      const costUsd = computeCostUsd(resolved.model, usage);
      const safeResponse = captureBodies ? scrubSecrets(opts.body, secrets) : null;
      await deps.store.recordCall({
        id: callId,
        team: caller.team,
        principal: caller.principal,
        sessionKey: caller.sessionKey,
        source: caller.source,
        apiFormat: format,
        endpoint,
        requestedModel,
        modelAlias: resolved.model.alias,
        provider: resolved.provider.id,
        upstreamModel: resolved.model.upstream_model,
        zdr: resolved.provider.zdr,
        stream: streaming,
        httpStatus: opts.status,
        error: opts.error ? replaceSecrets(opts.error, secrets) : null,
        deniedReason: null,
        requestJson: safeRequest,
        responseJson: safeResponse,
        inputTokens: usage.inputTokens,
        outputTokens: usage.outputTokens,
        cacheReadTokens: usage.cacheReadTokens,
        cacheWriteTokens: usage.cacheWriteTokens,
        costUsd,
        latencyMs: opts.latencyMs,
      });
      deps.metrics.recordRequest({
        team: caller.team,
        model: resolved.model.alias,
        provider: resolved.provider.id,
        apiFormat: format,
        status: opts.status,
        latencyMs: opts.latencyMs,
        inputTokens: usage.inputTokens,
        outputTokens: usage.outputTokens,
        cacheReadTokens: usage.cacheReadTokens,
        costUsd,
      });
      return costUsd;
    };

    if (!streaming) {
      const result = await callUpstream(built, deps.upstreamTimeoutMs, secrets, fetchImpl);
      const costUsd = await persistOutcome({
        status: result.status,
        body: result.body,
        error: result.error,
        latencyMs: result.latencyMs,
      });
      return new Response(JSON.stringify(result.body), {
        status: result.status,
        headers: {
          "content-type": "application/json",
          "x-llm-gateway-call-id": callId,
          "x-llm-gateway-cost-usd": costUsd.toFixed(8),
        },
      });
    }

    const opened = await openUpstreamStream(built, deps.upstreamTimeoutMs, secrets, fetchImpl);
    if (!opened.ok) {
      await persistOutcome({
        status: opened.result.status,
        body: opened.result.body,
        error: opened.result.error,
        latencyMs: opened.result.latencyMs,
      });
      return new Response(JSON.stringify(opened.result.body), {
        status: opened.result.status,
        headers: {
          "content-type": "application/json",
          "x-llm-gateway-call-id": callId,
        },
      });
    }

    const assembler = assemblerFor(endpoint);
    const decoder = new SseDecoder();
    const redactor = new SecretStreamRedactor(secrets);
    const sourceStream =
      built.upstreamProtocol === "bedrock-anthropic"
        ? opened.response.body!.pipeThrough(createBedrockAnthropicSseTransform())
        : opened.response.body!;
    const reader = sourceStream.getReader();
    let recorded = false;

    const finish = async (streamError: string | null) => {
      if (recorded) return null;
      recorded = true;
      const tail = redactor.flush();
      if (tail.length) {
        for (const ev of decoder.push(tail)) assembler.feed(ev);
      }
      for (const ev of decoder.flush()) assembler.feed(ev);
      await persistOutcome({
        status: opened.response.status,
        body: assembler.result(),
        error: streamError ?? assembler.error,
        latencyMs: Math.round(performance.now() - opened.started),
      }).catch((err) => {
        console.error(JSON.stringify({ level: "error", event: "record_call_failed", call_id: callId, error: replaceSecrets(String(err), secrets) }));
      });
      return tail;
    };

    const stream = new ReadableStream<Uint8Array>({
      async pull(controller) {
        try {
          const { done, value } = await reader.read();
          if (done) {
            const tail = await finish(null);
            if (tail?.length) controller.enqueue(tail);
            controller.close();
            return;
          }
          const safe = redactor.push(value);
          if (safe.length) {
            controller.enqueue(safe);
            for (const ev of decoder.push(safe)) assembler.feed(ev);
          }
        } catch (err) {
          await finish(replaceSecrets(`stream interrupted: ${err}`, secrets));
          controller.error(err);
        }
      },
      async cancel() {
        await finish("client disconnected before stream finished");
        await reader.cancel().catch(() => {});
      },
    });

    return new Response(stream, {
      status: opened.response.status,
      headers: {
        "content-type": "text/event-stream",
        "cache-control": "no-cache",
        "x-llm-gateway-call-id": callId,
      },
    });
  }

  app.post("/v1/openai/chat/completions", (c) => handleLlm(c, "openai", "chat_completions"));
  app.post("/v1/openai/v1/chat/completions", (c) => handleLlm(c, "openai", "chat_completions"));
  app.post("/v1/openai/responses", (c) => handleLlm(c, "openai", "responses"));
  app.post("/v1/openai/v1/responses", (c) => handleLlm(c, "openai", "responses"));
  app.post("/v1/anthropic/v1/messages", (c) => handleLlm(c, "anthropic", "messages"));

  return app;
}

export function createOpsApp(deps: Pick<GatewayDeps, "store" | "metrics">): Hono {
  const ops = new Hono();

  ops.get("/healthz", async (c) => {
    const ok = await deps.store.ping();
    return c.json({ status: ok ? "ok" : "degraded" }, ok ? 200 : 503);
  });

  ops.get("/metrics", (c) => {
    return new Response(deps.metrics.render(), {
      status: 200,
      headers: { "content-type": "text/plain; version=0.0.4; charset=utf-8" },
    });
  });

  return ops;
}
