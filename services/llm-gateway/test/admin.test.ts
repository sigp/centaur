import { describe, expect, test } from "bun:test";
import { createAdminApp } from "../src/admin-app";
import { createGatewayApp } from "../src/app";
import { parseTeamsConfig, sha256Hex } from "../src/auth";
import { createCfAccessAuthenticator, extractGithubIdentity, resolveAdminRole } from "../src/cf-access";
import { MemoryLlmStore } from "../src/db";
import { MetricsRegistry } from "../src/metrics";
import { parseModelsFile } from "../src/models-file";
import { PolicyCache } from "../src/policy-cache";

const TEST_MODELS = parseModelsFile({
  providers: {
    fireworks: {
      name: "Fireworks",
      upstream: "https://api.fireworks.ai/inference/v1",
      format: "openai",
      zdr: true,
      force_params: { store: false },
      key_env: "FIREWORKS_API_KEY",
      key_header: "X-Fireworks-Api-Key",
    },
    bedrock_openai: {
      name: "AWS Bedrock (OpenAI)",
      upstream: "https://bedrock-mantle.us-east-1.api.aws/openai/v1",
      format: "openai",
      max_tokens_field: "max_completion_tokens",
      omp_api: "openai-responses",
      zdr: true,
      force_params: { store: false },
      key_env: "BEDROCK_API_KEY",
      key_header: "X-Bedrock-Api-Key",
    },
  },
  models: [
    {
      alias: "deepseek-v4p1-flash-1017",
      provider: "fireworks",
      upstream_model: "accounts/fireworks/models/deepseek-v4p1-flash-1017",
      name: "DeepSeek V4.1 Flash",
      price: { input: 1.0, output: 2.0, cached_input: 0.1 },
      omp: {},
    },
    {
      alias: "gpt-6.2-sol",
      provider: "bedrock_openai",
      upstream_model: "openai.gpt-6.2-sol",
      name: "GPT-6.2 Sol",
      price: { input: 2.0, output: 10.0, cached_input: 0.1 },
      omp: {},
    },
  ],
  default_model: "deepseek-v4p1-flash-1017",
  roles: { smol: "deepseek-v4p1-flash-1017" },
  retired: { sol: "gpt-6.2-sol" },
});

const TEAM_TOKEN = "slgw_admin_test_token_1234567890";
const TEAM2_TOKEN = "slgw_admin_test_token_second_team";

function buildStack() {
  const store = new MemoryLlmStore();
  const teamPolicies = parseTeamsConfig({
    tokens: [
      {
        team: "builder",
        token_sha256: sha256Hex(TEAM_TOKEN),
        require_zdr: true,
        daily_budget_usd: 100,
        monthly_budget_usd: 1000,
      },
      {
        team: "research",
        token_sha256: sha256Hex(TEAM2_TOKEN),
        require_zdr: true,
        daily_budget_usd: 100,
        monthly_budget_usd: 1000,
      },
    ],
  });
  const settingsDefaults = {
    globalDailyBudgetUsd: null,
    globalMonthlyBudgetUsd: 5000,
    adminEmails: ["sean@sigmaprime.io"],
    adminGithubTeams: ["devops"],
    allowOrgViewers: true,
  };
  const policyCache = new PolicyCache(store, teamPolicies, 60_000, settingsDefaults);
  const metrics = new MetricsRegistry();
  const gateway = createGatewayApp({
    modelsFile: TEST_MODELS,
    teamPolicies,
    store,
    metrics,
    upstreamTimeoutMs: 5_000,
    maxBodyBytes: 1_000_000,
    captureBodies: true,
    policyCache,
    providerEnv: {
      FIREWORKS_API_KEY: "fw_test_secret_1234567890",
      BEDROCK_API_KEY: "ABSK_test_secret_1234567890",
    },
    fetchImpl: async () =>
      new Response(
        JSON.stringify({
          id: "cmpl_1",
          choices: [{ index: 0, message: { role: "assistant", content: "ok" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 1_000_000, completion_tokens: 0 },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
  });

  const admin = createAdminApp({
    modelsFile: TEST_MODELS,
    teamPolicies,
    store,
    policyCache,
    settingsDefaults,
    environment: "staging",
    authenticate: createCfAccessAuthenticator({
      teamDomain: null,
      audience: null,
      githubOrg: "sigp",
      adminEmails: new Set(settingsDefaults.adminEmails),
      adminGithubTeams: new Set(settingsDefaults.adminGithubTeams),
      allowOrgViewers: settingsDefaults.allowOrgViewers,
      getPolicy: async () => {
        const s = await policyCache.getSettings();
        return {
          adminEmails: new Set(s.adminEmails),
          adminGithubTeams: new Set(s.adminGithubTeams),
          allowOrgViewers: s.allowOrgViewers,
        };
      },
    }),
  });

  return { store, gateway, admin, policyCache };
}

describe("llm-gateway admin UI & per-provider limits", () => {
  test("enforces RBAC: viewer is read-only, admin can edit, service token only accesses billing", async () => {
    const { admin } = buildStack();

    const uiRes = await admin.request("/", { headers: { "x-admin-user": "viewer@sigmaprime.io" } });
    expect(uiRes.status).toBe(200);
    const html = await uiRes.text();
    expect(html).toContain("LLM Gateway");
    expect(html).toContain('data-product="sigma-prime"');
    expect(html).toContain('type="range"');
    expect(html).toContain('data-tab="access"');
    // Verify embedded browser scripts parse cleanly with zero syntax errors.
    const scripts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]!);
    expect(scripts.length).toBeGreaterThanOrEqual(2);
    for (const src of scripts) {
      expect(() => new Function(src)).not.toThrow();
    }

    const fontRes = await admin.request("/assets/fonts/GeneralSans-Regular.woff2");
    expect(fontRes.status).toBe(200);
    expect(fontRes.headers.get("content-type")).toBe("font/woff2");
    expect((await admin.request("/assets/fonts/../index.ts")).status).toBe(404);

    const viewerPut = await admin.request("/api/admin/teams/builder", {
      method: "PUT",
      headers: { "x-admin-user": "viewer@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ dailyBudgetUsd: 50 }),
    });
    expect(viewerPut.status).toBe(403);

    const adminPut = await admin.request("/api/admin/teams/builder", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ dailyBudgetUsd: 50 }),
    });
    expect(adminPut.status).toBe(200);

    const svcAdmin = await admin.request("/api/admin/teams", {
      headers: { "x-admin-role": "service", "x-admin-user": "service:tally" },
    });
    expect(svcAdmin.status).toBe(403);

    const svcBilling = await admin.request("/api/billing/summary?from=2026-01-01&to=2026-12-31", {
      headers: { "x-admin-role": "service", "x-admin-user": "service:tally" },
    });
    expect(svcBilling.status).toBe(200);
  });

  test("enforces per-team per-provider daily budget, disable toggle, and RPM limit immediately after UI edit", async () => {
    const { gateway, admin, store } = buildStack();
    const callModel = (model: string) =>
      gateway.request("/v1/openai/chat/completions", {
        method: "POST",
        headers: { authorization: `Bearer ${TEAM_TOKEN}`, "content-type": "application/json" },
        body: JSON.stringify({ model, messages: [{ role: "user", content: "hi" }] }),
      });

    // Cap builder's bedrock_openai daily spend at $1.50 (each call costs $2.00 for 1M input tokens)
    const setCap = await admin.request("/api/admin/teams/builder/providers/bedrock_openai", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ enabled: true, dailyBudgetUsd: 1.5, monthlyBudgetUsd: 50, rpmLimit: 10 }),
    });
    expect(setCap.status).toBe(200);

    // First Bedrock call passes ($0 < $1.50) and records $2.00 spend.
    expect((await callModel("gpt-6.2-sol")).status).toBe(200);

    // Second Bedrock call hits 402 provider_daily!
    const denied = await callModel("gpt-6.2-sol");
    expect(denied.status).toBe(402);
    expect(await denied.text()).toContain("provider 'bedrock_openai'");

    // Meanwhile Fireworks is unaffected and still succeeds!
    expect((await callModel("deepseek-v4p1-flash-1017")).status).toBe(200);

    // Disabling fireworks for builder blocks it immediately with 403.
    await admin.request("/api/admin/teams/builder/providers/fireworks", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ enabled: false }),
    });
    const fwDisabled = await callModel("deepseek-v4p1-flash-1017");
    expect(fwDisabled.status).toBe(403);
    expect(await fwDisabled.text()).toContain("disabled");

    // Resetting bedrock_openai limit and applying rpmLimit = 1 blocks next call with 429.
    await admin.request("/api/admin/teams/builder/providers/bedrock_openai", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ enabled: true, dailyBudgetUsd: null, rpmLimit: 1 }),
    });
    const rpmHit = await callModel("gpt-6.2-sol");
    expect(rpmHit.status).toBe(429);

    // Deleting provider override restores access and writes audit entry.
    const del = await admin.request("/api/admin/teams/builder/providers/bedrock_openai", {
      method: "DELETE",
      headers: { "x-admin-user": "sean@sigmaprime.io" },
    });
    expect(del.status).toBe(200);
    expect((await callModel("gpt-6.2-sol")).status).toBe(200);

    // Audit log captured every edit.
    const auditRes = await admin.request("/api/admin/audit?team=builder", {
      headers: { "x-admin-user": "sean@sigmaprime.io" },
    });
    const auditJson = (await auditRes.json()) as { items: Array<{ action: string }> };
    expect(auditJson.items.length).toBe(4);
    expect(auditJson.items[0]!.action).toBe("delete_provider_limit");

    // Overview & billing summary reflect recorded calls.
    const ov = (await (
      await admin.request("/api/admin/overview?days=7", { headers: { "x-admin-user": "sean@sigmaprime.io" } })
    ).json()) as { rangeCalls: number; rangeDenied: number; todayUsd: number };
    expect(ov.rangeCalls).toBe(store.calls.length);
    expect(ov.rangeDenied).toBe(3);
    expect(ov.todayUsd).toBeCloseTo(5.0, 4);
  });

  test("enforces team kill switch and dynamic allowedModels list", async () => {
    const { gateway, admin } = buildStack();
    const callModel = (model: string) =>
      gateway.request("/v1/openai/chat/completions", {
        method: "POST",
        headers: { authorization: `Bearer ${TEAM_TOKEN}`, "content-type": "application/json" },
        body: JSON.stringify({ model, messages: [{ role: "user", content: "hi" }] }),
      });

    // Restrict builder to only deepseek-v4p1-flash-1017
    await admin.request("/api/admin/teams/builder", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ allowedModels: ["deepseek-v4p1-flash-1017"] }),
    });
    expect((await callModel("gpt-6.2-sol")).status).toBe(403);
    expect((await callModel("deepseek-v4p1-flash-1017")).status).toBe(200);

    // Disable team entirely
    await admin.request("/api/admin/teams/builder", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ enabled: false }),
    });
    expect((await callModel("deepseek-v4p1-flash-1017")).status).toBe(403);
  });

  test("enforces global pooled budget across multiple teams after live UI edit", async () => {
    const { gateway, admin } = buildStack();
    const callAs = (token: string, model: string) =>
      gateway.request("/v1/openai/chat/completions", {
        method: "POST",
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        body: JSON.stringify({ model, messages: [{ role: "user", content: "hi" }] }),
      });

    // Set shared global monthly pool cap to $2.50 (each gpt-6.2-sol call = $2, deepseek = $1)
    const setGlobal = await admin.request("/api/admin/settings", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ globalMonthlyBudgetUsd: 2.5, globalDailyBudgetUsd: null }),
    });
    expect(setGlobal.status).toBe(200);

    // builder spends $2.00 -> allowed ($0 < $2.50)
    expect((await callAs(TEAM_TOKEN, "gpt-6.2-sol")).status).toBe(200);
    // research spends $1.00 -> allowed ($2.00 < $2.50), total now $3.00
    expect((await callAs(TEAM2_TOKEN, "deepseek-v4p1-flash-1017")).status).toBe(200);
    // research next call -> blocked by global monthly pool cap even though research only spent $1 of its $1000 cap!
    const denied = await callAs(TEAM2_TOKEN, "deepseek-v4p1-flash-1017");
    expect(denied.status).toBe(402);
    expect(await denied.text()).toContain("organization monthly budget");

    // Raising global monthly cap to $5000 restores access immediately
    const raiseGlobal = await admin.request("/api/admin/settings", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ globalMonthlyBudgetUsd: 5000 }),
    });
    expect(raiseGlobal.status).toBe(200);
    expect((await callAs(TEAM2_TOKEN, "deepseek-v4p1-flash-1017")).status).toBe(200);
  });

  test("supports live UI access settings editing and prevents admin self-lockout", async () => {
    const { admin } = buildStack();

    // Viewer can initially open the console
    expect((await admin.request("/", { headers: { "x-admin-user": "alice@sigmaprime.io" } })).status).toBe(200);

    // Admin disables org-wide viewers and adds bob@sigmaprime.io as an admin
    const updateRes = await admin.request("/api/admin/settings", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({
        allowOrgViewers: false,
        adminEmails: ["sean@sigmaprime.io", "bob@sigmaprime.io"],
        adminGithubTeams: ["devops"],
      }),
    });
    expect(updateRes.status).toBe(200);

    // Non-admin viewer is immediately blocked with 403 HTML on / and 403 JSON on API
    const blockedUi = await admin.request("/", { headers: { "x-admin-user": "alice@sigmaprime.io" } });
    expect(blockedUi.status).toBe(403);
    expect(await blockedUi.text()).toContain("Access Restricted");
    const blockedApi = await admin.request("/api/admin/overview", {
      headers: { "x-admin-user": "alice@sigmaprime.io" },
    });
    expect(blockedApi.status).toBe(403);

    // Newly added admin bob@sigmaprime.io immediately has admin access
    const bobMe = await admin.request("/api/admin/me", { headers: { "x-admin-user": "bob@sigmaprime.io" } });
    expect(bobMe.status).toBe(200);
    expect(((await bobMe.json()) as { role: string }).role).toBe("admin");

    // Admin attempting to remove themselves is rejected with 400
    const lockoutAttempt = await admin.request("/api/admin/settings", {
      method: "PUT",
      headers: { "x-admin-user": "sean@sigmaprime.io", "content-type": "application/json" },
      body: JSON.stringify({ adminEmails: ["bob@sigmaprime.io"], adminGithubTeams: ["other-team"] }),
    });
    expect(lockoutAttempt.status).toBe(400);
    expect(await lockoutAttempt.text()).toContain("cannot remove your own admin access");
  });

  test("extracts sigp GitHub teams and resolves admin vs viewer role", () => {
    const gh = extractGithubIdentity(
      {
        idp: { username: "shousper" },
        orgs: [
          { id: 1, name: "sigp" },
          { id: 2, name: "other-org" },
        ],
        teams: [
          { org_id: 1, name: "DevOps", slug: "sigp-devops" },
          { org_id: 2, name: "devops", slug: "devops" },
        ],
      },
      "sigp",
    );
    expect(gh.githubLogin).toBe("shousper");
    expect(gh.githubTeams).toEqual(["devops", "sigp-devops"]);

    const role = resolveAdminRole("dev@sigmaprime.io", gh.githubTeams, {
      adminEmails: new Set(["sean@sigmaprime.io"]),
      adminGithubTeams: new Set(["sigp-devops"]),
    });
    expect(role).toBe("admin");
    expect(
      resolveAdminRole("someone@sigmaprime.io", ["lighthouse"], {
        adminEmails: new Set(["sean@sigmaprime.io"]),
        adminGithubTeams: new Set(["sigp-devops"]),
      }),
    ).toBe("viewer");
  });
});
