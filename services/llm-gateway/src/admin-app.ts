import { readFileSync } from "fs";
import { Hono, type Context } from "hono";
import { join } from "path";
import type { TeamTokenPolicy } from "./auth";
import { AccessAuthError, type AdminAuthenticator, type AdminIdentity } from "./cf-access";
import type { LlmStore, TeamPolicyPatch, TeamProviderLimitPatch } from "./db";
import type { ModelsFile } from "./models-file";
import type { PolicyCache } from "./policy-cache";
import { renderAdminUiHtml } from "./ui";

export interface AdminAppDeps {
  modelsFile: ModelsFile;
  teamPolicies: TeamTokenPolicy[];
  store: LlmStore;
  policyCache: PolicyCache;
  authenticate: AdminAuthenticator;
  environment?: string;
}

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;

function parseNonNegNumber(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
    throw new Error(`${field} must be a non-negative number`);
  }
  return value;
}

function parseOptionalNonNegNumber(value: unknown, field: string): number | null {
  if (value === null || value === "") return null;
  return parseNonNegNumber(value, field);
}

function parseOptionalPositiveInt(value: unknown, field: string): number | null {
  if (value === null || value === "") return null;
  if (typeof value !== "number" || !Number.isInteger(value) || value <= 0) {
    throw new Error(`${field} must be a positive integer or null`);
  }
  return value;
}

export function createAdminApp(deps: AdminAppDeps): Hono {
  const app = new Hono();
  const baseTeams = new Map<string, TeamTokenPolicy>();
  for (const p of deps.teamPolicies) {
    if (!baseTeams.has(p.team)) baseTeams.set(p.team, p);
  }
  const activeProviders = new Set(deps.modelsFile.models.map((m) => m.provider));
  const validModels = new Set(deps.modelsFile.models.map((m) => m.alias));

  app.get("/healthz", async (c) => {
    const ok = await deps.store.ping();
    return c.json({ status: ok ? "ok" : "degraded" }, ok ? 200 : 503);
  });

  async function requireAuth(c: Context, opts: { adminOnly?: boolean; allowService?: boolean } = {}): Promise<AdminIdentity | Response> {
    let identity: AdminIdentity | null;
    try {
      identity = await deps.authenticate(c);
    } catch (err) {
      if (err instanceof AccessAuthError) {
        return c.json({ error: err.message }, err.status);
      }
      return c.json({ error: "authentication failed" }, 401);
    }
    if (!identity) {
      return c.json({ error: "authentication required" }, 401);
    }
    if (identity.isServiceToken && !opts.allowService) {
      return c.json({ error: "service tokens may only access billing summary endpoints" }, 403);
    }
    if (opts.adminOnly && identity.role !== "admin") {
      return c.json({ error: "admin role required" }, 403);
    }
    return identity;
  }

  // Tally-compatible billing summary endpoint (accepts CF Access service tokens as well as org users).
  app.get("/api/billing/summary", async (c) => {
    const auth = await requireAuth(c, { allowService: true });
    if (auth instanceof Response) return auth;

    const today = new Date().toISOString().slice(0, 10);
    const defaultFrom = new Date(Date.now() - 29 * 86_400_000).toISOString().slice(0, 10);
    const from = (c.req.query("from") || defaultFrom).trim();
    const to = (c.req.query("to") || today).trim();
    if (!DATE_RE.test(from) || !DATE_RE.test(to) || from > to) {
      return c.json({ error: "from and to must be YYYY-MM-DD with from <= to" }, 400);
    }
    const rows = await deps.store.getBillingSummary(from, to);
    const totalUsd = rows.reduce((sum, r) => sum + r.costUsd, 0);
    return c.json({ from, to, totalUsd, rows });
  });

  app.get("/api/admin/me", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    return c.json({
      email: auth.email,
      githubLogin: auth.githubLogin,
      githubTeams: auth.githubTeams,
      role: auth.role,
      environment: deps.environment ?? "production",
    });
  });

  app.get("/api/admin/overview", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    const rawDays = Number(c.req.query("days") || "14");
    const days = Number.isFinite(rawDays) ? Math.max(1, Math.min(90, Math.floor(rawDays))) : 14;
    const [overview, policies, teamSpend] = await Promise.all([
      deps.store.getOverview(days),
      deps.policyCache.getAll(),
      deps.store.getTeamSpendBreakdown(),
    ]);

    const teamBurn = [...policies.values()]
      .sort((a, b) => a.team.localeCompare(b.team))
      .map((p) => {
        const s = teamSpend.get(p.team);
        return {
          team: p.team,
          enabled: p.enabled,
          todayUsd: s?.todayUsd ?? 0,
          dailyBudgetUsd: p.dailyBudgetUsd,
          monthUsd: s?.monthUsd ?? 0,
          monthlyBudgetUsd: p.monthlyBudgetUsd,
          todayCalls: s?.todayCalls ?? 0,
          monthCalls: s?.monthCalls ?? 0,
        };
      });

    return c.json({
      ...overview,
      teamBurn,
      providers: Object.values(deps.modelsFile.providers).map((p) => ({
        id: p.id,
        name: p.name,
        format: p.format,
        zdr: p.zdr,
        active: activeProviders.has(p.id),
      })),
    });
  });

  app.get("/api/admin/teams", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    const [policies, teamSpend] = await Promise.all([
      deps.policyCache.getAll(),
      deps.store.getTeamSpendBreakdown(),
    ]);

    const providers = Object.values(deps.modelsFile.providers)
      .filter((p) => activeProviders.has(p.id))
      .map((p) => ({ id: p.id, name: p.name, format: p.format, zdr: p.zdr }));

    const models = deps.modelsFile.models.map((m) => ({
      alias: m.alias,
      provider: m.provider,
      name: m.name,
      price: m.price,
    }));

    const teams = [...policies.values()]
      .sort((a, b) => a.team.localeCompare(b.team))
      .map((p) => {
        const spend = teamSpend.get(p.team);
        return {
          team: p.team,
          enabled: p.enabled,
          requireZdr: p.requireZdr,
          dailyBudgetUsd: p.dailyBudgetUsd,
          monthlyBudgetUsd: p.monthlyBudgetUsd,
          userDailyBudgetUsd: p.userDailyBudgetUsd,
          userMonthlyBudgetUsd: p.userMonthlyBudgetUsd,
          allowedModels: p.allowedModels ? [...p.allowedModels].sort() : null,
          updatedBy: p.updatedBy,
          updatedAt: p.updatedAt,
          spend: {
            todayUsd: spend?.todayUsd ?? 0,
            monthUsd: spend?.monthUsd ?? 0,
            todayCalls: spend?.todayCalls ?? 0,
            monthCalls: spend?.monthCalls ?? 0,
          },
          providerLimits: providers.map((prov) => {
            const lim = p.providerLimits.get(prov.id);
            const ps = spend?.providers[prov.id];
            return {
              provider: prov.id,
              providerName: prov.name,
              configured: Boolean(lim),
              enabled: lim ? lim.enabled : true,
              dailyBudgetUsd: lim ? lim.dailyBudgetUsd : null,
              monthlyBudgetUsd: lim ? lim.monthlyBudgetUsd : null,
              rpmLimit: lim ? lim.rpmLimit : null,
              updatedBy: lim?.updatedBy ?? null,
              updatedAt: lim?.updatedAt ?? null,
              todayUsd: ps?.todayUsd ?? 0,
              monthUsd: ps?.monthUsd ?? 0,
              todayCalls: ps?.todayCalls ?? 0,
              monthCalls: ps?.monthCalls ?? 0,
            };
          }),
        };
      });

    return c.json({ teams, providers, models });
  });

  app.put("/api/admin/teams/:team", async (c) => {
    const auth = await requireAuth(c, { adminOnly: true });
    if (auth instanceof Response) return auth;
    const team = c.req.param("team");
    const base = baseTeams.get(team);
    if (!base) return c.json({ error: `unknown team '${team}'` }, 404);

    let body: Record<string, unknown>;
    try {
      const parsed = await c.req.json();
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        return c.json({ error: "body must be a JSON object" }, 400);
      }
      body = parsed as Record<string, unknown>;
    } catch {
      return c.json({ error: "invalid JSON body" }, 400);
    }

    const patch: TeamPolicyPatch = {};
    try {
      if (body.enabled !== undefined) {
        if (typeof body.enabled !== "boolean") throw new Error("enabled must be boolean");
        patch.enabled = body.enabled;
      }
      if (body.dailyBudgetUsd !== undefined) {
        patch.dailyBudgetUsd = parseNonNegNumber(body.dailyBudgetUsd, "dailyBudgetUsd");
      }
      if (body.monthlyBudgetUsd !== undefined) {
        patch.monthlyBudgetUsd = parseNonNegNumber(body.monthlyBudgetUsd, "monthlyBudgetUsd");
      }
      if (body.userDailyBudgetUsd !== undefined) {
        patch.userDailyBudgetUsd = parseOptionalNonNegNumber(body.userDailyBudgetUsd, "userDailyBudgetUsd");
      }
      if (body.userMonthlyBudgetUsd !== undefined) {
        patch.userMonthlyBudgetUsd = parseOptionalNonNegNumber(body.userMonthlyBudgetUsd, "userMonthlyBudgetUsd");
      }
      if (body.allowedModels !== undefined) {
        if (body.allowedModels === null) {
          patch.allowedModels = null;
        } else if (Array.isArray(body.allowedModels) && body.allowedModels.every((x) => typeof x === "string")) {
          const cleaned = [...new Set(body.allowedModels.map((x) => x.trim()).filter(Boolean))];
          for (const alias of cleaned) {
            if (!validModels.has(alias)) throw new Error(`unknown model '${alias}'`);
          }
          patch.allowedModels = cleaned;
        } else {
          throw new Error("allowedModels must be an array of model aliases or null");
        }
      }
    } catch (err) {
      return c.json({ error: err instanceof Error ? err.message : String(err) }, 400);
    }

    const saved = await deps.store.upsertTeamPolicy(team, base, patch, auth.email);
    deps.policyCache.invalidate();
    return c.json({ ok: true, policy: saved });
  });

  app.put("/api/admin/teams/:team/providers/:provider", async (c) => {
    const auth = await requireAuth(c, { adminOnly: true });
    if (auth instanceof Response) return auth;
    const team = c.req.param("team");
    const provider = c.req.param("provider");
    if (!baseTeams.has(team)) return c.json({ error: `unknown team '${team}'` }, 404);
    if (!deps.modelsFile.providers[provider]) return c.json({ error: `unknown provider '${provider}'` }, 404);

    let body: Record<string, unknown>;
    try {
      const parsed = await c.req.json();
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        return c.json({ error: "body must be a JSON object" }, 400);
      }
      body = parsed as Record<string, unknown>;
    } catch {
      return c.json({ error: "invalid JSON body" }, 400);
    }

    const patch: TeamProviderLimitPatch = {};
    try {
      if (body.enabled !== undefined) {
        if (typeof body.enabled !== "boolean") throw new Error("enabled must be boolean");
        patch.enabled = body.enabled;
      }
      if (body.dailyBudgetUsd !== undefined) {
        patch.dailyBudgetUsd = parseOptionalNonNegNumber(body.dailyBudgetUsd, "dailyBudgetUsd");
      }
      if (body.monthlyBudgetUsd !== undefined) {
        patch.monthlyBudgetUsd = parseOptionalNonNegNumber(body.monthlyBudgetUsd, "monthlyBudgetUsd");
      }
      if (body.rpmLimit !== undefined) {
        patch.rpmLimit = parseOptionalPositiveInt(body.rpmLimit, "rpmLimit");
      }
    } catch (err) {
      return c.json({ error: err instanceof Error ? err.message : String(err) }, 400);
    }

    const saved = await deps.store.upsertTeamProviderLimit(team, provider, patch, auth.email);
    deps.policyCache.invalidate();
    return c.json({ ok: true, limit: saved });
  });

  app.delete("/api/admin/teams/:team/providers/:provider", async (c) => {
    const auth = await requireAuth(c, { adminOnly: true });
    if (auth instanceof Response) return auth;
    const team = c.req.param("team");
    const provider = c.req.param("provider");
    if (!baseTeams.has(team)) return c.json({ error: `unknown team '${team}'` }, 404);
    const deleted = await deps.store.deleteTeamProviderLimit(team, provider, auth.email);
    deps.policyCache.invalidate();
    return c.json({ ok: true, deleted });
  });

  app.get("/api/admin/calls", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    const statusRaw = c.req.query("status") || "all";
    const statusClass =
      statusRaw === "ok" || statusRaw === "error" || statusRaw === "denied" ? statusRaw : "all";
    const limit = Number(c.req.query("limit") || "50");
    const offset = Number(c.req.query("offset") || "0");
    const result = await deps.store.listCalls({
      team: c.req.query("team") || undefined,
      provider: c.req.query("provider") || undefined,
      model: c.req.query("model") || undefined,
      principal: c.req.query("principal") || undefined,
      statusClass,
      limit: Number.isFinite(limit) ? limit : 50,
      offset: Number.isFinite(offset) ? offset : 0,
    });
    return c.json(result);
  });

  app.get("/api/admin/calls/:id", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    const includeBodies = auth.role === "admin" && c.req.query("bodies") === "1";
    const detail = await deps.store.getCallDetail(c.req.param("id"), includeBodies);
    if (!detail) return c.json({ error: "call not found" }, 404);
    return c.json(detail);
  });

  app.get("/api/admin/audit", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    const limit = Number(c.req.query("limit") || "100");
    const team = c.req.query("team") || undefined;
    const items = await deps.store.listAuditLog(Number.isFinite(limit) ? limit : 100, team);
    return c.json({ items });
  });

  const FONT_FILES = new Set([
    "GeneralSans-Extralight.woff2",
    "GeneralSans-Regular.woff2",
    "GeneralSans-Medium.woff2",
    "GeneralSans-Bold.woff2",
  ]);
  const fontCache = new Map<string, Uint8Array>();
  app.get("/assets/fonts/:name", (c) => {
    const name = c.req.param("name");
    if (!FONT_FILES.has(name)) return c.notFound();
    let bytes = fontCache.get(name);
    if (!bytes) {
      try {
        bytes = new Uint8Array(readFileSync(join(import.meta.dir, "assets", "fonts", name)));
        fontCache.set(name, bytes);
      } catch {
        return c.notFound();
      }
    }
    return new Response(bytes as unknown as BodyInit, {
      status: 200,
      headers: {
        "content-type": "font/woff2",
        "cache-control": "public, max-age=31536000, immutable",
      },
    });
  });

  app.get("/", async (c) => {
    const auth = await requireAuth(c);
    if (auth instanceof Response) return auth;
    return c.html(renderAdminUiHtml(), 200, {
      "content-security-policy":
        "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none';",
      "x-content-type-options": "nosniff",
      "x-frame-options": "DENY",
      "cache-control": "no-store",
    });
  });

  return app;
}
