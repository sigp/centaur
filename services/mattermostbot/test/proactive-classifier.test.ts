import { describe, expect, it } from "bun:test";
import { createChatCompletionsProactiveClassifier } from "../src/proactive-classifier";

describe("createChatCompletionsProactiveClassifier", () => {
  it("posts to /chat/completions with gateway attribution headers and parses boolean respond JSON", async () => {
    const calls: Array<{ url: string; headers: HeadersInit | undefined; body: Record<string, unknown> }> = [];
    const classifier = createChatCompletionsProactiveClassifier({
      apiKey: "gw-test-token",
      baseUrl: "https://ai-gateway.internal/v1/openai/",
      model: "gpt-6-luna",
      fetch: (async (url, init) => {
        calls.push({
          url: String(url),
          headers: init?.headers,
          body: JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>,
        });
        return new Response(
          JSON.stringify({
            choices: [
              {
                message: {
                  content: '<think>User is following up directly on the bot output.</think>\n{"respond": true}',
                },
              },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }) as typeof fetch,
    });

    const decision = await classifier(
      {
        botName: "centaur-builder",
        history: [{ author: "centaur-builder", fromBot: true, text: "Here is the diff." }],
        message: { author: "kingy", fromBot: false, text: "can you also add a unit test?" },
      },
      new AbortController().signal,
    );

    expect(decision).toEqual({ probability: 1, respond: true });
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe("https://ai-gateway.internal/v1/openai/chat/completions");
    expect(calls[0]!.body.model).toBe("gpt-6-luna");
    expect(calls[0]!.headers).toMatchObject({
      authorization: "Bearer gw-test-token",
      "x-gateway-principal": "mattermostbot-proactivity",
      "x-gateway-source": "mattermostbot-proactivity",
    });
  });

  it("parses fenced JSON decline and matched rule index", async () => {
    const declineClassifier = createChatCompletionsProactiveClassifier({
      apiKey: "gw-test-token",
      baseUrl: "https://ai-gateway.internal/v1/openai",
      model: "gpt-6-luna",
      fetch: (async () =>
        new Response(
          JSON.stringify({
            choices: [{ message: { content: '```json\n{"respond": false}\n```' } }],
          }),
          { status: 200 },
        )) as unknown as typeof fetch,
    });

    const decline = await declineClassifier(
      {
        botName: "centaur-builder",
        history: [],
        message: { author: "kingy", fromBot: false, text: "thanks @sean!" },
      },
      new AbortController().signal,
    );
    expect(decline).toEqual({ probability: 0, respond: false });

    const ruleClassifier = createChatCompletionsProactiveClassifier({
      apiKey: "gw-test-token",
      baseUrl: "https://ai-gateway.internal/v1/openai",
      model: "gpt-6-luna",
      fetch: (async () =>
        new Response(
          JSON.stringify({
            choices: [{ message: { content: '{"matched_rule": 2}' } }],
          }),
          { status: 200 },
        )) as unknown as typeof fetch,
    });

    const ruleMatch = await ruleClassifier(
      {
        botName: "centaur-builder",
        history: [],
        message: { author: "kingy", fromBot: false, text: "prod alert firing" },
        rules: [
          { name: "prs", when: "PR link shared" },
          { name: "incident", when: "Alert or outage mentioned" },
        ],
      },
      new AbortController().signal,
    );
    expect(ruleMatch).toEqual({ probability: 1, respond: true, rule: "incident" });
  });

  it("throws (fails closed) on malformed JSON responses", async () => {
    const broken = createChatCompletionsProactiveClassifier({
      apiKey: "gw-test-token",
      baseUrl: "https://ai-gateway.internal/v1/openai",
      model: "gpt-6-luna",
      fetch: (async () =>
        new Response(
          JSON.stringify({ choices: [{ message: { content: "I think yes" } }] }),
          { status: 200 },
        )) as unknown as typeof fetch,
    });

    await expect(
      broken(
        {
          botName: "centaur-builder",
          history: [],
          message: { author: "kingy", fromBot: false, text: "hello" },
        },
        new AbortController().signal,
      ),
    ).rejects.toThrow(/not a JSON object/);
  });
});
