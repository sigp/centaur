import { expect, test } from "bun:test";
import { createMemoryState } from "@chat-adapter/state-memory";
import { card, configFromEnv, identity, runAction, updateCards, type Run } from "../src/run-control";
import { startRunServer, webAsset } from "../src/run-server";
import type { MattermostbotOptions } from "../src/types";

const rule = { command: "optimize", channel: "c".repeat(26), workflow: "offline" };
const root = "r".repeat(26),
  user = "u".repeat(26),
  post = "p".repeat(26),
  bot = "b".repeat(26);
const id = "123e4567-e89b-12d3-a456-426614174000";
const run: Run = {
  author: user,
  root_id: root,
  started: 100,
  attachable: true,
  status: {
    state: "running",
    run_id: id,
    hand: "hnd_abcdef123456",
    profile: "perf",
    turns: 3,
    max_turns: 8,
  },
};
const conf = {
  port: 0,
  origin: "https://work.example.org",
  issuer: "https://work.cloudflareaccess.com",
  audience: "test",
  callbacks: "http://bot:3001",
};
function fixture(shared = false, controls = false) {
  const actors: string[] = [];
  const calls: string[] = [];
  const channel = { id: rule.channel, type: "P", team_id: "team", delete_at: 0 };
  const member = { active: true };
  const row = { ...run, channel_terminal: shared, channel_controls: controls };
  const options = {
    baseUrl: "https://chat.example.org",
    botToken: "dummy",
    apiKey: "sample",
    apiUrl: "http://internal",
    workflowCommands: [{ ...rule, channel_terminal: shared, channel_controls: controls }],
    teamAllowlist: ["team"],
    runControl: conf,
    userName: "helper",
    fetch: async (input: URL, init: RequestInit) => {
      const url = new URL(input);
      if (url.pathname.endsWith("/command")) {
        const cmd = JSON.parse(String(init.body));
        calls.push(cmd.action);
        if (cmd.action === "runs") return Response.json({ runs: [row] });
        expect(cmd.expected_run).toBe(id);
        if (cmd.action === "stop") actors.push(cmd.user_id);
        return Response.json({ ...run.status, state: cmd.action === "stop" ? "cancelled" : "running" });
      }
      if (url.pathname.endsWith("/artifacts")) {
        expect(url.searchParams.get("user_id")).toBe(user);
        expect(url.searchParams.get("channel_id")).toBe(rule.channel);
        expect(url.searchParams.get("run_id")).toBe(id);
        return url.searchParams.has("id") ? new Response("evidence") : Response.json([{ id }]);
      }
      if (url.pathname.endsWith("/output")) {
        expect(url.searchParams.get("hand")).toBe(run.status.hand!);
        actors.push(url.searchParams.get("user_id")!);
        expect(url.searchParams.get("run_id")).toBe(id);
        return Response.json({ output: "build complete" });
      }
      if (url.pathname.endsWith("/users/me")) return Response.json({ id: bot });
      if (url.pathname.includes("/posts/"))
        return Response.json({
          root_id: root,
          user_id: bot,
          channel_id: rule.channel,
          props: { centaur_run_id: id },
        });
      if (url.pathname.includes("/users/email/")) {
        const email = decodeURIComponent(url.pathname.split("/").pop()!);
        return Response.json({
          id: email.startsWith("owner") ? user : "x".repeat(26),
          email,
          delete_at: 0,
          email_verified: email !== "invalid@example.org",
        });
      }
      if (url.pathname.endsWith("/channels/" + rule.channel)) return Response.json(channel);
      if (url.pathname.includes("/members/")) {
        if (!member.active) return new Response(null, { status: 404 });
        return Response.json({ channel_id: rule.channel, user_id: url.pathname.split("/").pop() });
      }
      throw Error("unexpected path");
    },
  } as unknown as MattermostbotOptions;
  return { options, calls, channel, member, row, actors };
}
test("binding requires a verified active identity and strict origins", async () => {
  expect(configFromEnv({})).toBeUndefined();
  expect(() => configFromEnv({ WORKFLOW_WEB_ORIGIN: "http://unsafe" })).toThrow();
  const baseEnv = {
    WORKFLOW_WEB_ORIGIN: "https://work.example.org",
    WORKFLOW_CALLBACK_ORIGIN: "http://bot:3001",
    WORKFLOW_ACCESS_ISSUER: "https://work.cloudflareaccess.com",
    WORKFLOW_ACCESS_AUD: "test",
  };
  expect(configFromEnv(baseEnv)?.opener).toBeUndefined();
  expect(
    configFromEnv({
      ...baseEnv,
      WORKFLOW_CLIENT_OPEN_LABEL: "Terminal App",
      WORKFLOW_CLIENT_OPEN_SCHEME: "centaur-hand",
    })?.opener,
  ).toEqual({ label: "Terminal App", scheme: "centaur-hand" });
  expect(() => configFromEnv({ ...baseEnv, WORKFLOW_CLIENT_OPEN_LABEL: "OnlyLabel" })).toThrow();
  expect(() =>
    configFromEnv({
      ...baseEnv,
      WORKFLOW_CLIENT_OPEN_LABEL: "Bad",
      WORKFLOW_CLIENT_OPEN_SCHEME: "javascript",
    }),
  ).toThrow();
  await expect(identity(fixture().options, "invalid@example.org")).rejects.toThrow();
});
test("card uses configured title and includes local opener link only when configured", () => {
  const { options } = fixture();
  const plain = card(options, rule, root, id, run);
  expect(plain.message).toContain("**offline**");
  expect(plain.message).not.toContain("#open-");
  expect(plain.message).not.toContain("#rex-");

  const withOpener = card(
    { ...options, runControl: { ...conf, opener: { label: "Terminal App", scheme: "centaur-hand" } } },
    { ...rule, title: "Benchmark run" },
    root,
    id,
    run,
  );
  expect(withOpener.message).toContain("**Benchmark run**");
  expect(withOpener.message).toContain("[Open in Terminal App](https://work.example.org/runs/" + id + "#open-" + run.status.hand + ")");
});
test("card action is scoped to its signed context and stop can only link to confirmation", async () => {
  const { options, calls } = fixture();
  const data = card(options, rule, root, id, run);
  const context = data.props.attachments[0]!.actions[1]!.integration.context;
  const body = { context, channel_id: rule.channel, user_id: user, post_id: post };
  expect((await runAction(options, body)).ephemeral_text).toContain("#stop");
  expect(calls).toEqual(["status"]);
  await expect(runAction(options, { ...body, context: { ...context, action: "status" } })).rejects.toThrow();
  await expect(
    runAction(options, { ...body, context: { ...context, root: "a".repeat(26) } }),
  ).rejects.toThrow();
});
test("workflow listener checks owner, origin, explicit confirmation and Hand ID", async () => {
  const { options, calls, actors } = fixture();
  const server = startRunServer(options, async (email) => ({ email, expires: Date.now() / 1000 + 120 }));
  const request = (path: string, subject = "owner", method = "GET", origin = conf.origin, confirm = "") =>
    fetch(new URL("/api/runs/" + id + path, server.url), {
      method,
      headers: {
        ...(subject ? { "cf-access-jwt-assertion": subject + "@example.org" } : {}),
        origin,
        "x-centaur-confirm": confirm,
      },
    });
  try {
    expect((await request("", "")).status).toBe(401);
    expect((await request("", "member")).status).toBe(200);
    expect((await request("/artifacts")).status).toBe(200);
    const attachment = await request("/artifacts/" + id);
    expect(attachment.headers.get("content-type")).toBe("application/octet-stream");
    expect(await attachment.text()).toBe("evidence");
    expect((await request("/artifacts/" + id, "owner", "DELETE")).status).toBe(403);
    expect((await request("/artifacts/" + id, "member", "DELETE", conf.origin, id)).status).toBe(403);
    expect((await request("/artifacts/" + id, "owner", "DELETE", conf.origin, id)).status).toBe(200);
    expect((await request("/output/" + run.status.hand, "member")).status).toBe(403);
    expect((await request("/output/hnd_cccccccccccc")).status).toBe(409);
    expect((await request("/pty/" + run.status.hand, "member")).status).toBe(403);
    expect(
      (await request("/pty/" + run.status.hand, "owner", "GET", "https://elsewhere.example.org")).status,
    ).toBe(403);
    expect((await request("/output/" + run.status.hand)).status).toBe(200);
    expect((await request("/stop", "member", "POST", conf.origin, id)).status).toBe(403);
    expect((await request("/stop", "owner", "POST")).status).toBe(403);
    expect((await request("/stop", "owner", "POST", conf.origin, id)).status).toBe(200);
    expect(calls.filter((x) => x === "stop")).toHaveLength(1);
    expect(actors).toEqual([user, user]);
    expect(
      (
        await fetch(new URL("/api/mattermost/commands", server.url), {
          headers: { "cf-access-jwt-assertion": "owner@example.org" },
        })
      ).status,
    ).toBe(404);
  } finally {
    server.stop(true);
  }
});
test("channel controls require live private membership, launch policy and a confirmed exact attempt", async () => {
  const { options, channel, member, row, actors } = fixture(true, true);
  const policy = options.workflowCommands![0]!;
  const access = card(options, policy, root, id, row).props.attachments[0]!.text;
  expect(access).toContain("view Job output and stop this run");
  expect(access).not.toContain("Only the starter");
  const server = startRunServer(options, async (email) => ({ email, expires: Date.now() / 1000 + 120 }));
  const request = (path = "", confirm = id, origin = conf.origin) =>
    fetch(new URL("/api/runs/" + id + path, server.url), {
      method: path === "/stop" ? "POST" : "GET",
      headers: { "cf-access-jwt-assertion": "member@example.org", origin, "x-centaur-confirm": confirm },
    });
  const output = "/output/" + run.status.hand;
  async function denied(status = 403) {
    expect((await request(output)).status).toBe(status);
    expect((await request("/stop")).status).toBe(status);
  }
  try {
    expect(await (await request()).json()).toMatchObject({ run: { owner: false, can_manage: true, attachable: true } });
    expect((await request("/artifacts")).status).toBe(403);
    expect((await request("/artifacts/" + id)).status).toBe(403);
    expect((await request("/stop", "")).status).toBe(403);
    expect((await request("/stop", "stale")).status).toBe(403);
    expect((await request("/stop", id, "https://other.example.org")).status).toBe(403);
    expect((await request("/output/hnd_cccccccccccc")).status).toBe(409);
    expect(await (await request(output)).json()).toEqual({ output: "build complete" });
    row.attachable = false;
    expect((await request(output)).status).toBe(409);
    expect((await request("/stop")).status).toBe(200);
    row.attachable = true;
    row.channel_controls = false;
    await denied();
    row.channel_controls = true;
    options.workflowCommands = [{ ...policy, channel_controls: false }];
    await denied();
    options.workflowCommands = [policy];
    channel.type = "O";
    await denied();
    channel.type = "P";
    channel.delete_at = 1;
    await denied();
    channel.delete_at = 0;
    channel.team_id = "different-team";
    await denied();
    channel.team_id = "team";
    member.active = false;
    await denied(404);
    expect(actors).toEqual(["x".repeat(26), "x".repeat(26)]);
  } finally {
    server.stop(true);
  }
});
test("terminal-only private runs allow members to attach, never stop or read output", async () => {
  const { options, channel, member, row, calls } = fixture(true);
  const server = startRunServer(options, async (email) => ({ email, expires: Date.now() / 1000 + 120 }));
  const request = (path = "") => fetch(new URL("/api/runs/" + id + path, server.url), {
    method: path === "/stop" ? "POST" : "GET",
    headers: { "cf-access-jwt-assertion": "member@example.org", origin: conf.origin, "x-centaur-confirm": id },
  });
  const pty = "/pty/" + run.status.hand;
  try {
    expect(await (await request()).json()).toMatchObject({ run: { owner: false, attachable: true } });
    expect((await request("/artifacts")).status).toBe(403);
    expect((await request("/artifacts/" + id)).status).toBe(403);
    expect((await request("/output/" + run.status.hand)).status).toBe(403);
    expect((await request("/stop")).status).toBe(403);
    expect(calls).not.toContain("stop");
    expect((await request(pty)).status).toBe(400); // No WebSocket upgrade
    for (const type of ["O", "G", "D"]) {
      channel.type = type;
      expect((await request(pty)).status).toBe(403);
    }
    channel.type = "P";
    channel.delete_at = 1;
    expect((await request(pty)).status).toBe(403);
    channel.delete_at = 0;
    row.channel_terminal = false;
    expect((await request(pty)).status).toBe(403);
    row.channel_terminal = true;
    options.workflowCommands = [rule];
    expect((await request(pty)).status).toBe(403);
    options.workflowCommands = [{ ...rule, channel_terminal: true }];
    member.active = false;
    expect((await request(pty)).status).toBe(404);
    expect((await request()).status).toBe(404);
  } finally {
    server.stop(true);
  }
});
test.each(["owner", "member"])("interactive connection uses the actual %s identity and forwards bytes", async (subject) => {
  const { options } = fixture(subject === "member");
  const requesters: (string | null)[] = [];
  const upstream = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch(req, server) {
      if (req.headers.get("authorization") !== "Bearer sample") return new Response(null, { status: 403 });
      requesters.push(new URL(req.url).searchParams.get("user_id"));
      if (!server.upgrade(req)) return new Response(null, { status: 400 });
    },
    websocket: {
      message(ws, data) {
        ws.send(data);
      },
    },
  });
  options.apiUrl = upstream.url.href;
  const server = startRunServer(options, async (email) => ({ email, expires: Date.now() / 1000 + 120 }));
  try {
    const target = new URL("/api/runs/" + id + "/pty/" + run.status.hand, server.url);
    target.protocol = "ws:";
    const result = await new Promise<string>((resolve, reject) => {
      const ws = new WebSocket(target.href, {
        headers: { origin: conf.origin, "cf-access-jwt-assertion": subject + "@example.org" },
      } as unknown as string[]);
      ws.binaryType = "arraybuffer";
      ws.onopen = () => ws.send(new TextEncoder().encode("example"));
      ws.onmessage = (event) => {
        resolve(new TextDecoder().decode(event.data));
        ws.close();
      };
      ws.onerror = () => reject(Error("WebSocket error"));
    });
    expect(result).toBe("example");
    expect(requesters).toEqual([subject === "owner" ? user : "x".repeat(26)]);
  } finally {
    server.stop(true);
    upstream.stop(true);
  }
});

test("staff assets exclude source maps, internal files, and traversal", () => {
  expect(webAsset("/runs/" + id)).toEndWith("/web/hands.html");
  expect(webAsset("/spa/assets/theme-boot-Ab_123.js")).toEndWith("/web/assets/theme-boot-Ab_123.js");
  for (const path of [
    "/spa/assets/../src/server.ts",
    "/spa/assets/file.js.map",
    "/spa/assets/a/b.js",
    "/app.js",
    "/api/health",
  ])
    expect(webAsset(path)).toBeUndefined();
});
test("commands for empty channels are visible only to members", async () => {
  const { options } = fixture();
  options.workflowCommands = [
    { ...rule, channel_name: "dev" },
    { ...rule, channel: "d".repeat(26), command: "private" },
  ];
  options.teamAllowlist = ["work"];
  const server = startRunServer(options, async (email) => ({ email, expires: Date.now() / 1000 + 120 }));
  try {
    const response = await fetch(new URL("/api/runs", server.url), {
      headers: { "cf-access-jwt-assertion": "owner@example.org" },
    });
    const data = (await response.json()) as { commands: unknown[] };
    expect(data.commands).toEqual([
      { command: "optimize", channel: "dev", team: "work", mention: "@helper !optimize" },
    ]);
  } finally {
    server.stop(true);
  }
});

test("commandless workflow rules expose sandbox runs to private channel members without bang commands", async () => {
  const { options } = fixture(true, true);
  const state = createMemoryState();
  await state.connect();
  const sandboxRule = {
    channel: rule.channel,
    workflow: "lighthouse_poc",
    title: "Lighthouse PoC",
    channel_terminal: true,
    channel_controls: true,
  };
  options.workflowCommands = [sandboxRule];
  const posted: Array<{ url: string; body: unknown }> = [];
  const sandboxRun = {
    author: "",
    root_id: root,
    sandbox: true,
    started: Math.floor(Date.now() / 1000) - 10,
    attachable: true,
    channel_terminal: true,
    channel_controls: true,
    status: { run_id: id, state: "running", hand: "hnd_0123456789ab" },
  };
  const baseFetch = options.fetch!;
  options.fetch = (async (input: string | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/workflows/mattermost/command")) {
      return Response.json({ runs: [sandboxRun] });
    }
    if (url.endsWith("/api/v4/posts") && init?.method === "POST") {
      posted.push({ url, body: JSON.parse(String(init.body)) });
      return Response.json({ id: "p".repeat(26) });
    }
    if (url.endsWith("/api/v4/posts/" + "p".repeat(26) + "/patch")) {
      return Response.json({ id: "p".repeat(26) });
    }
    if (url.includes("/api/workflows/mattermost/artifacts")) {
      return Response.json({ artifacts: [{ id: "11111111-1111-1111-1111-111111111111", name: "poc.patch" }] });
    }
    return baseFetch(input, init);
  }) as typeof fetch;

  await updateCards(options, state);
  expect(posted.length).toBe(1);

  const server = startRunServer(options, async (email) => ({ email, expires: Date.now() / 1000 + 120 }));
  try {
    const listRes = await fetch(new URL("/api/runs", server.url), {
      headers: { "cf-access-jwt-assertion": "owner@example.org" },
    });
    const listData = (await listRes.json()) as { runs: Array<Record<string, unknown>>; commands: unknown[] };
    expect(listData.commands).toEqual([]);
    expect(listData.runs.length).toBe(1);
    expect(listData.runs[0]?.command).toBe("lighthouse_poc");
    expect(listData.runs[0]?.owner).toBe(true);
    expect(listData.runs[0]?.can_manage).toBe(true);

    const artRes = await fetch(new URL("/api/runs/" + id + "/artifacts", server.url), {
      headers: { "cf-access-jwt-assertion": "owner@example.org" },
    });
    expect(artRes.status).toBe(200);
  } finally {
    server.stop(true);
  }
});

test("updateCards tracks cards by task_id across retries without posting duplicates", async () => {
  const { options } = fixture(true, true);
  const state = createMemoryState();
  await state.connect();
  const sandboxRule = {
    channel: rule.channel,
    workflow: "lighthouse_mainnet_ab",
    title: "Lighthouse Live-Network A/B",
    channel_terminal: true,
    channel_controls: true,
  };
  options.workflowCommands = [sandboxRule];
  const taskId = "22222222-2222-4222-8222-222222222222";
  const attempt1 = "11111111-1111-4111-8111-111111111111";
  const attempt2 = "33333333-3333-4333-8333-333333333333";
  const secondTaskId = "44444444-4444-4444-8444-444444444444";
  const secondTaskRun = "55555555-5555-4555-8555-555555555555";
  const card1PostId = "p".repeat(26);
  const card2PostId = "q".repeat(26);
  const threadPosts: Record<string, Record<string, unknown>> = {};
  const posted: Array<Record<string, unknown>> = [];
  const patched: Array<{ postId: string; body: Record<string, unknown> }> = [];
  let currentRuns: Run[] = [
    {
      task_id: taskId,
      author: "",
      root_id: root,
      sandbox: true,
      started: Math.floor(Date.now() / 1000) - 60,
      attachable: true,
      channel_terminal: true,
      channel_controls: true,
      status: { run_id: attempt1, state: "running", hand: "hnd_0123456789ab", turns: 4, max_turns: 48 },
    },
  ];
  const baseFetch = options.fetch!;
  options.fetch = (async (input: string | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/workflows/mattermost/command")) {
      return Response.json({ runs: currentRuns });
    }
    if (url.endsWith(`/api/v4/posts/${root}/thread`)) {
      return Response.json({ order: Object.keys(threadPosts), posts: threadPosts });
    }
    if (url.endsWith("/api/v4/posts") && init?.method === "POST") {
      const body = JSON.parse(String(init.body)) as Record<string, unknown>;
      const newPostId = posted.length === 0 ? card1PostId : card2PostId;
      posted.push(body);
      threadPosts[newPostId] = {
        id: newPostId,
        channel_id: rule.channel,
        root_id: root,
        user_id: bot,
        delete_at: 0,
        create_at: Date.now() + posted.length,
        ...body,
      };
      return Response.json({ id: newPostId });
    }
    const patchMatch = /\/api\/v4\/posts\/([a-z0-9]{26})\/patch$/.exec(url);
    if (patchMatch && init?.method === "PUT") {
      const body = JSON.parse(String(init.body)) as Record<string, unknown>;
      patched.push({ postId: patchMatch[1]!, body });
      threadPosts[patchMatch[1]!] = { ...threadPosts[patchMatch[1]!], ...body };
      return Response.json({ id: patchMatch[1]! });
    }
    return baseFetch(input, init);
  }) as typeof fetch;

  try {
    // Initial poll posts one card with live status and task_id.
    await updateCards(options, state);
    expect(posted).toHaveLength(1);
    expect(patched).toHaveLength(0);
    expect(posted[0]).toMatchObject({
      root_id: root,
      props: { centaur_run_id: attempt1, centaur_task_id: taskId },
    });

    // Workflow retry changes run_id while task_id stays the same: must patch in place, never post a duplicate.
    currentRuns = [
      {
        ...currentRuns[0]!,
        status: { ...currentRuns[0]!.status, run_id: attempt2, state: "sleeping", turns: 5 },
      },
    ];
    await updateCards(options, state);
    expect(posted).toHaveLength(1);
    expect(patched).toHaveLength(1);
    expect(patched[0]!.postId).toBe(card1PostId);
    expect(patched[0]!.body).toMatchObject({
      props: { centaur_run_id: attempt2, centaur_task_id: taskId },
    });
    expect(String(patched[0]!.body.message)).toContain("/runs/" + attempt2);

    // Even if state is lost, thread recovery adopts the existing card by centaur_task_id instead of duplicating.
    const freshState = createMemoryState();
    await freshState.connect();
    try {
      currentRuns = [
        {
          ...currentRuns[0]!,
          status: { ...currentRuns[0]!.status, run_id: attempt2, state: "running", turns: 6 },
        },
      ];
      await updateCards(options, freshState);
      expect(posted).toHaveLength(1);
      expect(patched).toHaveLength(2);
      expect(patched[1]!.postId).toBe(card1PostId);

      // A genuinely separate workflow task in the same thread still gets its own card.
      currentRuns = [
        currentRuns[0]!,
        {
          task_id: secondTaskId,
          author: "",
          root_id: root,
          sandbox: true,
          started: Math.floor(Date.now() / 1000) - 5,
          attachable: true,
          channel_terminal: true,
          channel_controls: true,
          status: { run_id: secondTaskRun, state: "running", hand: "hnd_fedcba987654", turns: 1, max_turns: 48 },
        },
      ];
      await updateCards(options, freshState);
      expect(posted).toHaveLength(2);
      expect(posted[1]).toMatchObject({
        root_id: root,
        props: { centaur_run_id: secondTaskRun, centaur_task_id: secondTaskId },
      });
    } finally {
      await freshState.disconnect();
    }
  } finally {
    await state.disconnect();
  }
});

test("updateCards recovers a pre-upgrade card without centaur_task_id by Hand ID when a task retries", async () => {
  const { options } = fixture(true, true);
  const state = createMemoryState();
  await state.connect();
  const sandboxRule = {
    channel: rule.channel,
    workflow: "lighthouse_mainnet_ab",
    title: "Lighthouse Live-Network A/B",
    channel_terminal: true,
    channel_controls: true,
  };
  options.workflowCommands = [sandboxRule];
  const taskId = "66666666-6666-4666-8666-666666666666";
  const oldAttempt = "77777777-7777-4777-8777-777777777777";
  const newAttempt = "88888888-8888-4888-8888-888888888888";
  const legacyPostId = "z".repeat(26);
  const posted: unknown[] = [];
  const patched: Array<{ postId: string; body: Record<string, unknown> }> = [];
  const baseFetch = options.fetch!;
  options.fetch = (async (input: string | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/workflows/mattermost/command")) {
      return Response.json({
        runs: [
          {
            task_id: taskId,
            author: "",
            root_id: root,
            sandbox: true,
            started: Math.floor(Date.now() / 1000) - 1800,
            attachable: true,
            channel_terminal: true,
            channel_controls: true,
            status: { run_id: newAttempt, state: "sleeping", hand: "hnd_c595a5ca57ca", turns: 5, max_turns: 48 },
          },
        ],
      });
    }
    if (url.endsWith(`/api/v4/posts/${root}/thread`)) {
      return Response.json({
        order: [legacyPostId],
        posts: {
          [legacyPostId]: {
            id: legacyPostId,
            channel_id: rule.channel,
            root_id: root,
            user_id: bot,
            delete_at: 0,
            create_at: Date.now() - 1800_000,
            props: {
              centaur_run_id: oldAttempt,
              attachments: [{ text: "Hand `hnd_c595a5ca57ca` (leased) · profile `lighthouse-mainnet-ab`" }],
            },
          },
        },
      });
    }
    if (url.endsWith("/api/v4/posts") && init?.method === "POST") {
      posted.push(JSON.parse(String(init.body)));
      return Response.json({ id: "w".repeat(26) });
    }
    const patchMatch = /\/api\/v4\/posts\/([a-z0-9]{26})\/patch$/.exec(url);
    if (patchMatch && init?.method === "PUT") {
      patched.push({ postId: patchMatch[1]!, body: JSON.parse(String(init.body)) as Record<string, unknown> });
      return Response.json({ id: patchMatch[1]! });
    }
    return baseFetch(input, init);
  }) as typeof fetch;

  try {
    await updateCards(options, state);
    expect(posted).toHaveLength(0);
    expect(patched).toHaveLength(1);
    expect(patched[0]!.postId).toBe(legacyPostId);
    expect(patched[0]!.body).toMatchObject({
      props: { centaur_run_id: newAttempt, centaur_task_id: taskId },
    });
  } finally {
    await state.disconnect();
  }
});
