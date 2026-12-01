import { describe, expect, test } from "bun:test";
import { createGatewayApp, createOpsApp } from "../src/app";
import { parseTeamsConfig, sha256Hex } from "../src/auth";
import { encodeEventStreamFrame } from "../src/bedrock-stream";
import { MemoryLlmStore } from "../src/db";
import { MetricsRegistry } from "../src/metrics";
import { parseModelsFile } from "../src/models-file";
import type { EnvMap, FetchLike } from "../src/providers";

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
    anthropic: {
      name: "Anthropic",
      upstream: "https://api.anthropic.com",
      format: "anthropic",
      zdr: true,
      force_params: {},
      key_env: "ANTHROPIC_API_KEY",
      key_header: "X-Anthropic-Api-Key",
    },
    non_zdr: {
      name: "NonZdr",
      upstream: "https://api.nonzdr.example/v1",
      format: "openai",
      zdr: false,
      force_params: {},
      key_env: "NON_ZDR_API_KEY",
      key_header: "X-Non-Zdr-Api-Key",
    },
    bedrock_claude: {
      name: "AWS Bedrock Claude",
      upstream: "https://bedrock-runtime.us-east-1.amazonaws.com",
      format: "anthropic",
      upstream_protocol: "bedrock-anthropic",
      zdr: true,
      force_params: {},
      key_env: "BEDROCK_API_KEY",
      key_header: "X-Bedrock-Api-Key",
    },
    bedrock_openai: {
      name: "AWS Bedrock OpenAI",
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
      omp: { reasoning: true, tokenizer: "deepseek-v3", contextWindow: 131072, maxTokens: 32768, supportsReasoningEffort: true },
    },
    {
      alias: "claude-sonnet-4-6",
      provider: "anthropic",
      upstream_model: "claude-sonnet-4-6",
      name: "Claude Sonnet 4.6",
      price: { input: 3.0, output: 15.0, cached_input: 0.3 },
      omp: { reasoning: true, tokenizer: "claude", contextWindow: 200000, maxTokens: 16384, supportsReasoningEffort: true },
    },
    {
      alias: "leaky-model",
      provider: "non_zdr",
      upstream_model: "leaky-1",
      name: "Leaky Model",
      price: { input: 0.5, output: 1.0, cached_input: 0.1 },
      omp: { reasoning: false, tokenizer: "gpt", contextWindow: 64000, maxTokens: 8192, supportsReasoningEffort: false },
    },
    {
      alias: "claude-sonnet-5-5",
      provider: "bedrock_claude",
      upstream_model: "global.anthropic.claude-sonnet-5-5",
      name: "Claude Sonnet 5.5",
      price: { input: 2.0, output: 10.0, cached_input: 0.1 },
      omp: { reasoning: true, tokenizer: "claude", contextWindow: 1000000, maxTokens: 64000, supportsReasoningEffort: true },
    },
    {
      alias: "gpt-6.2-sol",
      provider: "bedrock_openai",
      upstream_model: "openai.gpt-6.2-sol",
      name: "GPT-6.2 Sol",
      price: { input: 2.0, output: 10.0, cached_input: 0.1 },
      omp: { reasoning: true, tokenizer: "gpt", contextWindow: 1000000, maxTokens: 64000, supportsReasoningEffort: true },
    },
  ],
  default_model: "deepseek-v4p1-flash-1017",
  roles: { smol: "deepseek-v4p1-flash-1017" },
  retired: { "deepseek-v4.1-flash": "deepseek-v4p1-flash-1017" },
});

const TEAM_TOKEN = "team-lighthouse-secret-token-0123456789";
const BUDGET_TOKEN = "team-capped-secret-token-0123456789abcdef";
const PINNED_USER_TOKEN = "user-alice-secret-token-0123456789abcdef";
const NO_CAPTURE_TOKEN = "team-slipway-secret-token-0123456789abcd";

function buildTestHarness(fetchImpl: FetchLike, providerEnv: EnvMap = {}) {
  const store = new MemoryLlmStore();
  const metrics = new MetricsRegistry();
  const teamPolicies = parseTeamsConfig({
    tokens: [
      {
        team: "lighthouse",
        token_sha256: sha256Hex(TEAM_TOKEN),
        require_zdr: true,
        daily_budget_usd: 50,
        monthly_budget_usd: 500,
      },
      {
        team: "capped",
        token_sha256: sha256Hex(BUDGET_TOKEN),
        require_zdr: true,
        daily_budget_usd: 0.001,
        monthly_budget_usd: 10,
      },
      {
        team: "builder",
        token_sha256: sha256Hex(PINNED_USER_TOKEN),
        principal: "alice",
        require_zdr: true,
        daily_budget_usd: 100,
        monthly_budget_usd: 1000,
        user_daily_budget_usd: 0.001,
      },
      {
        team: "slipway",
        token_sha256: sha256Hex(NO_CAPTURE_TOKEN),
        require_zdr: true,
        capture_bodies: false,
        daily_budget_usd: 200,
        monthly_budget_usd: 2000,
      },
    ],
  });
  const app = createGatewayApp({
    modelsFile: TEST_MODELS,
    teamPolicies,
    store,
    metrics,
    upstreamTimeoutMs: 10_000,
    maxBodyBytes: 1024 * 1024,
    captureBodies: true,
    fetchImpl,
    providerEnv,
  });
  const ops = createOpsApp({ store, metrics });
  return { app, ops, store, metrics };
}

describe("llm-gateway", () => {
  test("rejects missing or invalid bearer token with 401", async () => {
    const { app } = buildTestHarness(async () => new Response("{}"));
    const res = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [] }),
    });
    expect(res.status).toBe(401);
  });

  test("enforces models allowlist, retired aliases, ZDR, and force_params", async () => {
    let seenUrl = "";
    let seenHeaders: Record<string, string> = {};
    let seenPayload: Record<string, unknown> = {};
    const providerKey = "fw_live_supersecret_999888777";

    const { app, store } = buildTestHarness(async (input, init) => {
      seenUrl = String(input);
      seenHeaders = (init?.headers ?? {}) as Record<string, string>;
      seenPayload = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
      return new Response(
        JSON.stringify({
          id: "cmpl_1",
          choices: [{ index: 0, message: { role: "assistant", content: `ok ${providerKey}` }, finish_reason: "stop" }],
          usage: { prompt_tokens: 1000, completion_tokens: 500, prompt_tokens_details: { cached_tokens: 200 } },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });

    // Unknown model -> 403
    const unknown = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${TEAM_TOKEN}`, "x-fireworks-api-key": providerKey },
      body: JSON.stringify({ model: "gpt-99-unapproved", messages: [] }),
    });
    expect(unknown.status).toBe(403);

    // Non-ZDR model -> 403
    const nonZdr = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${TEAM_TOKEN}`, "x-non-zdr-api-key": providerKey },
      body: JSON.stringify({ model: "leaky-model", messages: [] }),
    });
    expect(nonZdr.status).toBe(403);

    // Format mismatch (Anthropic model via OpenAI endpoint) -> 400
    const mismatch = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${TEAM_TOKEN}`, "x-anthropic-api-key": providerKey },
      body: JSON.stringify({ model: "claude-sonnet-4-6", messages: [] }),
    });
    expect(mismatch.status).toBe(400);

    // Retired alias + caller attempting store: true -> resolved + force_params overrides to store: false + scrubs secrets!
    const ok = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: {
        authorization: `Bearer ${TEAM_TOKEN}`,
        "x-fireworks-api-key": providerKey,
        "x-gateway-session": "mm:channel-1",
      },
      body: JSON.stringify({
        model: "fireworks/deepseek-v4.1-flash",
        store: true,
        messages: [{ role: "user", content: `hi ${providerKey} ${TEAM_TOKEN}` }],
      }),
    });
    expect(ok.status).toBe(200);
    expect(seenUrl).toBe("https://api.fireworks.ai/inference/v1/chat/completions");
    expect(seenHeaders.authorization).toBe(`Bearer ${providerKey}`);
    expect(seenPayload.model).toBe("accounts/fireworks/models/deepseek-v4p1-flash-1017");
    expect(seenPayload.store).toBe(false);

    const responseJson = await ok.json();
    expect(JSON.stringify(responseJson)).not.toContain(providerKey);

    const recorded = store.calls.at(-1)!;
    expect(recorded.team).toBe("lighthouse");
    expect(recorded.sessionKey).toBe("mm:channel-1");
    expect(recorded.modelAlias).toBe("deepseek-v4p1-flash-1017");
    expect(recorded.inputTokens).toBe(1000);
    expect(recorded.outputTokens).toBe(500);
    expect(recorded.cacheReadTokens).toBe(200);
    // (800 * 1.0 + 200 * 0.1 + 500 * 2.0) / 1_000_000 = 0.00182
    expect(recorded.costUsd).toBeCloseTo(0.00182, 8);
    expect(JSON.stringify(recorded.requestJson)).not.toContain(providerKey);
    expect(JSON.stringify(recorded.requestJson)).not.toContain(TEAM_TOKEN);
    expect(JSON.stringify(recorded.responseJson)).not.toContain(providerKey);
  });

  test("refuses placeholder provider key with 502", async () => {
    const { app } = buildTestHarness(async () => new Response("{}"));
    const res = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: {
        authorization: `Bearer ${TEAM_TOKEN}`,
        "x-fireworks-api-key": "FIREWORKS_API_KEY",
      },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [] }),
    });
    expect(res.status).toBe(502);
  });

  test("enforces hard team daily USD cap and user daily USD cap with 402", async () => {
    const providerKey = "fw_live_budget_test_123456";
    const { app, ops } = buildTestHarness(async () =>
      new Response(
        JSON.stringify({
          id: "cmpl_budget",
          choices: [{ index: 0, message: { role: "assistant", content: "expensive" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 1000, completion_tokens: 1000 },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );

    // First call costs $0.003 (> $0.001 cap), succeeds; second call is refused with 402!
    const first = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${BUDGET_TOKEN}`, "x-fireworks-api-key": providerKey },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [] }),
    });
    expect(first.status).toBe(200);

    const second = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${BUDGET_TOKEN}`, "x-fireworks-api-key": providerKey },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [] }),
    });
    expect(second.status).toBe(402);

    // Pinned user token cannot spoof X-Gateway-Principal to bypass user_daily_budget_usd!
    const u1 = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: {
        authorization: `Bearer ${PINNED_USER_TOKEN}`,
        "x-fireworks-api-key": providerKey,
        "x-gateway-principal": "spoofed-bob",
      },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [] }),
    });
    expect(u1.status).toBe(200);

    const u2 = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: {
        authorization: `Bearer ${PINNED_USER_TOKEN}`,
        "x-fireworks-api-key": providerKey,
        "x-gateway-principal": "spoofed-charlie",
      },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [] }),
    });
    expect(u2.status).toBe(402);

    const metricsRes = await ops.request("/metrics");
    const metricsText = await metricsRes.text();
    expect(metricsText).toContain('llm_gateway_budget_refusals_total{scope="team_daily",team="capped"} 1');
    expect(metricsText).toContain('llm_gateway_budget_refusals_total{scope="user_daily",team="builder"} 1');
  });

  test("streams OpenAI chat SSE, redacts split secrets, and records reassembled response + usage", async () => {
    const providerKey = "fw_live_stream_secret_987654321";
    const half1 = providerKey.slice(0, 12);
    const half2 = providerKey.slice(12);

    const { app, store } = buildTestHarness(async () => {
      const encoder = new TextEncoder();
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(
            encoder.encode(
              `data: {"id":"chatcmpl-s1","choices":[{"index":0,"delta":{"role":"assistant","content":"hello ${half1}"}}]}\n\n`,
            ),
          );
          controller.enqueue(
            encoder.encode(
              `data: {"id":"chatcmpl-s1","choices":[{"index":0,"delta":{"content":"${half2} world"}}]}\n\n`,
            ),
          );
          controller.enqueue(
            encoder.encode(
              `data: {"id":"chatcmpl-s1","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":500,"completion_tokens":250}}\n\n`,
            ),
          );
          controller.enqueue(encoder.encode("data: [DONE]\n\n"));
          controller.close();
        },
      });
      return new Response(body, { status: 200, headers: { "content-type": "text/event-stream" } });
    });

    const res = await app.request("/v1/openai/v1/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${TEAM_TOKEN}`, "x-fireworks-api-key": providerKey },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", stream: true, messages: [{ role: "user", content: "hi" }] }),
    });
    expect(res.status).toBe(200);
    const sseText = await res.text();
    expect(sseText).not.toContain(providerKey);
    expect(sseText).toContain("hello ");
    expect(sseText).toContain("world");

    const call = store.calls.at(-1)!;
    expect(call.stream).toBe(true);
    expect(call.inputTokens).toBe(500);
    expect(call.outputTokens).toBe(250);
    expect(call.costUsd).toBeCloseTo(0.001, 8);
    expect(JSON.stringify(call.responseJson)).not.toContain(providerKey);
  });

  test("proxies Anthropic Messages API with x-api-key auth and records Anthropic usage", async () => {
    const anthropicKey = "sk-ant-live-secret-1234567890";
    let seenHeaders: Record<string, string> = {};
    const { app, store } = buildTestHarness(async (_url, init) => {
      seenHeaders = (init?.headers ?? {}) as Record<string, string>;
      return new Response(
        JSON.stringify({
          id: "msg_1",
          type: "message",
          role: "assistant",
          content: [{ type: "text", text: "hi from claude" }],
          usage: { input_tokens: 100, cache_read_input_tokens: 400, output_tokens: 50 },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });

    const res = await app.request("/v1/anthropic/v1/messages", {
      method: "POST",
      headers: {
        "x-api-key": TEAM_TOKEN,
        "x-anthropic-api-key": anthropicKey,
        "anthropic-version": "2023-06-01",
      },
      body: JSON.stringify({ model: "claude-sonnet-4-6", max_tokens: 128, messages: [{ role: "user", content: "hello" }] }),
    });
    expect(res.status).toBe(200);
    expect(seenHeaders["x-api-key"]).toBe(anthropicKey);
    const call = store.calls.at(-1)!;
    expect(call.apiFormat).toBe("anthropic");
    expect(call.inputTokens).toBe(500);
    expect(call.cacheReadTokens).toBe(400);
    expect(call.outputTokens).toBe(50);
  });

  test("serves read-only /v1/catalog and filtered /v1/models without secrets", async () => {
    const { app } = buildTestHarness(async () => new Response("{}"));
    const res = await app.request("/v1/catalog");
    expect(res.status).toBe(200);
    const body = (await res.json()) as { default_model: string; providers: Record<string, { key_header: string; omp_api?: string }> };
    expect(body.default_model).toBe("deepseek-v4p1-flash-1017");
    expect(body.providers.fireworks!.key_header).toBe("X-Fireworks-Api-Key");
    expect(body.providers.fireworks!.omp_api).toBeUndefined();
    expect(body.providers.bedrock_openai!.omp_api).toBe("openai-responses");

    const modelsRes = await app.request("/v1/openai/models", {
      headers: { authorization: `Bearer ${TEAM_TOKEN}` },
    });
    expect(modelsRes.status).toBe(200);
    const modelsJson = (await modelsRes.json()) as { data: Array<{ id: string }> };
    const ids = modelsJson.data.map((m) => m.id);
    expect(ids).toContain("deepseek-v4p1-flash-1017");
    expect(ids).not.toContain("leaky-model");
  });

  test("proxies OpenAI Responses API streaming with force_params store=false and usage tracking", async () => {
    const providerKey = "fw_live_responses_secret_12345";
    let seenUrl = "";
    let seenStore: unknown;
    const { app, store } = buildTestHarness(async (input, init) => {
      seenUrl = String(input);
      const parsed = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
      seenStore = parsed.store;
      const encoder = new TextEncoder();
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(encoder.encode(`event: response.output_text.delta\ndata: {"type":"response.output_text.delta","delta":"hello"}\n\n`));
          controller.enqueue(
            encoder.encode(
              `event: response.completed\ndata: {"type":"response.completed","response":{"id":"resp_1","object":"response","usage":{"input_tokens":400,"output_tokens":100,"input_tokens_details":{"cached_tokens":100}}}}\n\n`,
            ),
          );
          controller.close();
        },
      });
      return new Response(body, { status: 200, headers: { "content-type": "text/event-stream" } });
    });

    const res = await app.request("/v1/openai/responses", {
      method: "POST",
      headers: { authorization: `Bearer ${TEAM_TOKEN}`, "x-fireworks-api-key": providerKey },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", stream: true, store: true, input: "hi" }),
    });
    expect(res.status).toBe(200);
    await res.text();
    expect(seenUrl).toBe("https://api.fireworks.ai/inference/v1/responses");
    expect(seenStore).toBe(false);
    const call = store.calls.at(-1)!;
    expect(call.endpoint).toBe("responses");
    expect(call.inputTokens).toBe(400);
    expect(call.cacheReadTokens).toBe(100);
    expect(call.outputTokens).toBe(100);
  });

  test("rewrites max_tokens to max_completion_tokens and falls back to central env provider key", async () => {
    const centralKey = "ABSK_central_bedrock_secret_987654321";
    let seenAuth = "";
    let seenBody: Record<string, unknown> = {};
    const { app, store } = buildTestHarness(
      async (_input, init) => {
        seenAuth = new Headers(init?.headers).get("authorization") ?? "";
        seenBody = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        return Response.json({
          id: "chatcmpl_1",
          model: "openai.gpt-6.2-sol",
          choices: [{ index: 0, message: { role: "assistant", content: `ok ${centralKey}` }, finish_reason: "stop" }],
          usage: { prompt_tokens: 100, completion_tokens: 20 },
        });
      },
      { BEDROCK_API_KEY: centralKey },
    );

    const res = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${TEAM_TOKEN}`, "x-bedrock-api-key": "BEDROCK_API_KEY" },
      body: JSON.stringify({ model: "gpt-6.2-sol", max_tokens: 128, store: true, messages: [{ role: "user", content: "hi" }] }),
    });
    expect(res.status).toBe(200);
    expect(seenAuth).toBe(`Bearer ${centralKey}`);
    expect(seenBody.max_tokens).toBeUndefined();
    expect(seenBody.max_completion_tokens).toBe(128);
    expect(seenBody.store).toBe(false);
    const bodyText = await res.text();
    expect(bodyText).not.toContain(centralKey);
    expect(JSON.stringify(store.calls.at(-1)?.responseJson)).not.toContain(centralKey);
  });

  test("proxies Bedrock Runtime Anthropic invoke and EventStream streaming to standard Anthropic SSE", async () => {
    const centralKey = "ABSK_central_bedrock_claude_secret_12345";
    let seenUrl = "";
    let seenAuth = "";
    let seenAccept = "";
    let seenBody: Record<string, unknown> = {};

    const encoder = new TextEncoder();
    const makeChunk = (obj: unknown) =>
      encodeEventStreamFrame(
        { ":message-type": "event", ":event-type": "chunk" },
        encoder.encode(JSON.stringify({ bytes: Buffer.from(JSON.stringify(obj), "utf8").toString("base64") })),
      );
    const frame1 = makeChunk({
      type: "message_start",
      message: { id: "msg_bdrk_1", type: "message", role: "assistant", model: "claude-sonnet-5-5", usage: { input_tokens: 100, cache_read_input_tokens: 50, output_tokens: 0 } },
    });
    const frame2 = makeChunk({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } });
    const frame3 = makeChunk({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: `hello ${centralKey}` } });
    const frame4 = makeChunk({ type: "content_block_stop", index: 0 });
    const frame5 = makeChunk({ type: "message_delta", delta: { stop_reason: "end_turn" }, usage: { output_tokens: 25 } });
    const frame6 = makeChunk({ type: "message_stop" });

    const merged = new Uint8Array(frame1.length + frame2.length + frame3.length + frame4.length + frame5.length + frame6.length);
    let off = 0;
    for (const f of [frame1, frame2, frame3, frame4, frame5, frame6]) {
      merged.set(f, off);
      off += f.length;
    }

    const { app, store } = buildTestHarness(
      async (input, init) => {
        seenUrl = String(input);
        const h = new Headers(init?.headers);
        seenAuth = h.get("authorization") ?? "";
        seenAccept = h.get("accept") ?? "";
        seenBody = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        const stream = new ReadableStream<Uint8Array>({
          start(controller) {
            // Split across arbitrary mid-frame byte boundaries to verify incremental framing.
            controller.enqueue(merged.subarray(0, 17));
            controller.enqueue(merged.subarray(17, 130));
            controller.enqueue(merged.subarray(130));
            controller.close();
          },
        });
        return new Response(stream, { status: 200, headers: { "content-type": "application/vnd.amazon.eventstream" } });
      },
      { BEDROCK_API_KEY: centralKey },
    );

    const res = await app.request("/v1/anthropic/v1/messages", {
      method: "POST",
      headers: {
        authorization: `Bearer ${TEAM_TOKEN}`,
        "x-bedrock-api-key": "BEDROCK_API_KEY",
        "anthropic-beta": "interleaved-thinking-2025-05-14,oauth-2025-04-20",
      },
      body: JSON.stringify({ model: "claude-sonnet-5-5", stream: true, max_tokens: 64, messages: [{ role: "user", content: "hi" }] }),
    });
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toBe("text/event-stream");
    const sseText = await res.text();
    expect(seenUrl).toBe("https://bedrock-runtime.us-east-1.amazonaws.com/model/global.anthropic.claude-sonnet-5-5/invoke-with-response-stream");
    expect(seenAuth).toBe(`Bearer ${centralKey}`);
    expect(seenAccept).toBe("application/vnd.amazon.eventstream");
    expect(seenBody.anthropic_version).toBe("bedrock-2023-05-31");
    expect(seenBody.model).toBeUndefined();
    expect(seenBody.stream).toBeUndefined();
    expect(seenBody.anthropic_beta).toEqual(["interleaved-thinking-2025-05-14"]);
    expect(sseText).toContain("event: message_start");
    expect(sseText).toContain("event: message_stop");
    expect(sseText).toContain("[redacted]");
    expect(sseText).not.toContain(centralKey);
    const call = store.calls.at(-1)!;
    expect(call.inputTokens).toBe(150);
    expect(call.cacheReadTokens).toBe(50);
    expect(call.outputTokens).toBe(25);
    expect(call.costUsd).toBeGreaterThan(0);
    expect(JSON.stringify(call.responseJson)).not.toContain(centralKey);
  });

  test("omits request and response bodies for teams with capture_bodies=false while still tracking usage and cost", async () => {
    const { app, store } = buildTestHarness(
      async (_input, init) => {
        const parsed = JSON.parse(String(init?.body ?? "{}")) as { stream?: boolean };
        if (parsed.stream) {
          const sse = [
            'data: {"id":"cmpl_1","choices":[{"delta":{"content":"secret client analysis"}}]}\n\n',
            'data: {"id":"cmpl_1","choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":200,"completion_tokens":50}}\n\n',
            "data: [DONE]\n\n",
          ].join("");
          return new Response(sse, { status: 200, headers: { "content-type": "text/event-stream" } });
        }
        return new Response(
          JSON.stringify({
            id: "cmpl_0",
            choices: [{ message: { role: "assistant", content: "confidential response" } }],
            usage: { prompt_tokens: 100, completion_tokens: 40 },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      },
      { FIREWORKS_API_KEY: "fw_test_secret_key" },
    );

    const nonStream = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: {
        authorization: `Bearer ${NO_CAPTURE_TOKEN}`,
        "x-gateway-principal": "auditor@sigmaprime.io",
        "x-gateway-session": "slipway:task:t1",
      },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", messages: [{ role: "user", content: "confidential client source code" }] }),
    });
    expect(nonStream.status).toBe(200);
    const call1 = store.calls.at(-1)!;
    expect(call1.team).toBe("slipway");
    expect(call1.principal).toBe("auditor@sigmaprime.io");
    expect(call1.sessionKey).toBe("slipway:task:t1");
    expect(call1.requestJson).toBeNull();
    expect(call1.responseJson).toBeNull();
    expect(call1.inputTokens).toBe(100);
    expect(call1.outputTokens).toBe(40);
    expect(call1.costUsd).toBeGreaterThan(0);

    const streamed = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${NO_CAPTURE_TOKEN}` },
      body: JSON.stringify({ model: "deepseek-v4p1-flash-1017", stream: true, messages: [{ role: "user", content: "more client code" }] }),
    });
    expect(streamed.status).toBe(200);
    expect(await streamed.text()).toContain("secret client analysis");
    const call2 = store.calls.at(-1)!;
    expect(call2.requestJson).toBeNull();
    expect(call2.responseJson).toBeNull();
    expect(call2.inputTokens).toBe(200);
    expect(call2.outputTokens).toBe(50);

    const denied = await app.request("/v1/openai/chat/completions", {
      method: "POST",
      headers: { authorization: `Bearer ${NO_CAPTURE_TOKEN}` },
      body: JSON.stringify({ model: "leaky-model", messages: [{ role: "user", content: "confidential denied prompt" }] }),
    });
    expect(denied.status).toBe(403);
    const call3 = store.calls.at(-1)!;
    expect(call3.requestJson).toBeNull();
    expect(call3.responseJson).toBeNull();
    expect(call3.deniedReason).toBe("zdr_required");
  });
});
