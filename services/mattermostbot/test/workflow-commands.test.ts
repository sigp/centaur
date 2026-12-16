import { expect, test } from "bun:test";
import { parseWorkflowCommands, parseWorkflowMention, workflowStatusText } from "../src/workflow-commands";

test("workflowStatusText hides the daily start counter when starts_left is null", () => {
  const limited = workflowStatusText(
    { state: "running", profile: "fast", hand: "hnd_0123456789ab", hand_state: "leased", starts_left: 2 },
    "",
    false,
  );
  expect(limited).toContain("2 shared profile starts left today (UTC).");

  const unlimited = workflowStatusText(
    { state: "running", profile: "fast", hand: "hnd_0123456789ab", hand_state: "leased", starts_left: null },
    "",
    false,
  );
  expect(unlimited).not.toContain("shared profile starts left today");
});

test("workflow commands require explicit configuration and a leading bot mention", () => {
  expect(parseWorkflowCommands()).toEqual([]);
  expect(() => parseWorkflowCommands('[{"channel":"*","command":"x","workflow":"wf"}]')).toThrow();
  expect(() => parseWorkflowCommands('[{"channel":"a","command":"x","workflow":"wf","channel_terminal":"true"}]')).toThrow();
  expect(() => parseWorkflowCommands('[{"channel":"a","command":"x","workflow":"wf","channel_controls":"true"}]')).toThrow();
  expect(parseWorkflowMention("@centaur optimize x", "centaur")).toBeUndefined();
  expect(parseWorkflowMention("quote @centaur !optimize x", "centaur")).toBeUndefined();
  expect(parseWorkflowMention("@another !optimize x", "centaur")).toBeUndefined();
  expect(parseWorkflowMention("@Centaur !optimize measure\nthen improve", "centaur"))
    .toEqual({command:"optimize",goal:"measure\nthen improve"});
});

import { createMemoryState } from "@chat-adapter/state-memory";
import { checkWorkflowAlerts, encodeMattermostThreadKey, handleWorkflowCommand } from "../src/index";

type Args = Parameters<typeof handleWorkflowCommand>;
const rule = { channel: "alpha", command: "optimize", workflow: "fixed" };
const message = (userId: string, text: string, id = "post1") => ({
  id, text, author: { userId, isBot: false },
} as Args[1]);

test("thread commands survive a bot restart, show limits and confirm cancellation", async () => {
  const calls: [string, Record<string, unknown>][] = [];
  const replies: string[] = [];
  const thread = {
    id: encodeMattermostThreadKey("alpha", "post1"),
    post: async (text: string) => replies.push(text),
  } as unknown as Args[0]; // No in-memory state or subscription.
  const options = {
    apiUrl: "http://test.local",
    workflowCommands: [rule],
    fetch: async (url: URL, args: RequestInit) => {
      const body = JSON.parse(String(args.body));
      calls.push([url.pathname, body]);
      if (body.action === "stop" && body.user_id !== "alice") return new Response("", {status:403});
      if (body.action === "stop") return Response.json({ state: "cancelled", hand: "one", hand_state: "deleting" });
      if (body.action === "status") return Response.json({
        state: "sleeping", phase: "WAIT", turns: 12, max_turns: 48, elapsed_seconds: 4500,
        remaining_seconds: 36000, next_check_seconds: 120, last_check_seconds: 20,
        model: "example", profile: "fast", hand: "one", hand_state: "leased", starts_left: 2,
        summary: "@all private",
      });
      return Response.json({ run_id: "abc" });
    },
  } as unknown as Args[2];
  const start = message("alice", "@centaur !optimize speed");
  expect(await handleWorkflowCommand(thread, start, { ...options, workflowCommands: [] })).toBe(false);
  await handleWorkflowCommand(thread, start, options);
  expect(replies.at(-1)).toContain("!optimize status");
  await handleWorkflowCommand(thread, message("bob", "@centaur !optimize STATUS", "post2"), options);
  for (const value of ["sleeping", "36/48", "1h 15m", "10h 0m", "2m", "20s", "example", "one", "leased", "2 shared"]) {
    expect(replies.at(-1)).toContain(value);
  }
  expect(replies.at(-1)).not.toContain("private");
  await handleWorkflowCommand(thread, message("bob", "@centaur !optimize stop", "post3"), options);
  expect(replies.at(-1)).toContain("Only the person");
  await handleWorkflowCommand(thread, message("alice", "@centaur !optimize more", "post4"), options);
  await handleWorkflowCommand(thread, message("alice", "@centaur !optimize stop", "post5"), options);
  expect(replies.at(-1)).toContain("cancelled");
  expect(replies.at(-1)).toContain("deleting");
  expect(calls[0]).toEqual(["/api/workflows/runs", {
    workflow_name: "fixed", idempotency_key: "mattermost.workflow:post1",
    input: { goal: "speed", mattermost: { channel_id: "alpha", root_id: "post1", user_id: "alice" } },
  }]);
  expect(calls.slice(1)).toEqual([["status","bob"],["stop","bob"],["stop","alice"]].map(([action, user_id]) =>
    ["/api/workflows/mattermost/command", { action, user_id, root_id: "post1", channel_id: "alpha", workflow_name: "fixed" }]));
});

test("mentions take the terminal policy from the configured binding", async () => {
  const thread = { id: encodeMattermostThreadKey("alpha", "post1"),
    post: async () => {} } as unknown as Args[0];
  const inputs: unknown[] = [];
  const options = { apiUrl: "http://test.local", workflowCommands: [{ ...rule, channel_terminal: true }],
    fetch: async (_url: URL, args: RequestInit) => {
      inputs.push(JSON.parse(String(args.body)).input);
      return Response.json({ run_id: "abc" });
    } } as unknown as Args[2];
  await handleWorkflowCommand(thread, message("alice", "@centaur !optimize speed"), options);
  expect(inputs).toEqual([{ goal: "speed", mattermost: {
    channel_id: "alpha", user_id: "alice", root_id: "post1", terminal_access: "channel",
  } }]);
});

test("shared mentions stamp the policy and send both users to the exact run for confirmation", async () => {
  const replies: string[] = [];
  const thread = { id: encodeMattermostThreadKey("alpha", "post1"),
    post: async (text: string) => replies.push(text) } as unknown as Args[0];
  const id = "123e4567-e89b-12d3-a456-426614174000";
  const requests: Record<string, unknown>[] = [];
  const options = { apiUrl: "http://test.local", workflowCommands: [{ ...rule, channel_controls: true }],
    runControl: { origin: "https://hands.example.org" },
    fetch: async (_url: URL, args: RequestInit) => {
      requests.push(JSON.parse(String(args.body)));
      return Response.json({ run_id: id, state: "running" });
    } } as unknown as Args[2];
  await handleWorkflowCommand(thread, message("alice", "@centaur !optimize speed"), options);
  expect(requests[0]?.input).toMatchObject({
    mattermost: { user_id: "alice", terminal_access: "channel", control_access: "channel" },
  });
  for (const user of ["bob", "alice"]) {
    await handleWorkflowCommand(thread, message(user, "@centaur !optimize stop", "post2"), options);
    expect(replies.at(-1)).toContain("https://hands.example.org/runs/" + id + "#stop");
    expect(requests.at(-1)).toMatchObject({ action: "status", user_id: user, root_id: "post1" });
  }
  expect(requests).toHaveLength(3);
});

test("top-level status and stop never launch jobs; lookup failures never claim success", async () => {
  const replies: string[] = [];
  const thread = { id: encodeMattermostThreadKey("alpha", "post1"),
    post: async (text: string) => replies.push(text) } as unknown as Args[0];
  let calls = 0;
  const options = { apiUrl:"http://api.local", workflowCommands: [rule], fetch: async () => {
    calls++; return new Response("", {status:503});
  }} as unknown as Args[2];
  for (const action of ["status", "stop"]) {
    await handleWorkflowCommand(thread, message("bob", `@centaur !optimize ${action}`), options);
    expect(replies.at(-1)).toContain("original");
  }
  expect(calls).toBe(0);
  await handleWorkflowCommand(thread, message("bob", "@centaur !optimize stop", "post2"), options);
  expect(replies.at(-1)).toContain("Could not confirm");
  expect(calls).toBe(1);
});

test("alerts recheck team visibility, ignore unknown reasons and deduplicate across polls", async () => {
  const state = createMemoryState();
  await state.connect();
  const posts: unknown[] = [];
  const root = "x".repeat(26);
  const alert = { root_id: root, run_id: "01dbdf44-2fe2-4a4c-8b43-bcd386077852", reason: "stalled" };
  const options = {
    workflowCommands: [rule], apiUrl: "http://api.local", baseUrl: "http://alerts.local", teamAllowlist: ["team"],
    fetch: async (url: string | URL, args: RequestInit) => {
      if (String(url).includes("/channels/")) return Response.json({ id: rule.channel, team_id: "team", type: "O" });
      if (String(url).endsWith("/posts")) {
        posts.push(JSON.parse(String(args.body)));
        return Response.json({id:"posted"});
      }
      return Response.json({alerts: [alert, {...alert,reason:"private"}, {...alert,root_id:""}]});
    },
  } as unknown as Args[2];
  try {
    await checkWorkflowAlerts({...options, teamAllowlist:[]}, state);
    expect(posts).toHaveLength(0);
    await checkWorkflowAlerts(options, state);
    await checkWorkflowAlerts(options, state);
    expect(posts).toEqual([{channel_id:"alpha",root_id:root,message:expect.stringContaining("!optimize status")}]);
  } finally {
    await state.disconnect();
  }
});
