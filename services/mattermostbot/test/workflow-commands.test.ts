import { expect, test } from "bun:test";
import { parseWorkflowCommands, parseWorkflowMention } from "../src/workflow-commands";

test("workflow commands require explicit configuration and a leading bot mention", () => {
  expect(parseWorkflowCommands()).toEqual([]);
  expect(() => parseWorkflowCommands('[{"channel":"*","command":"x","workflow":"wf"}]')).toThrow();
  expect(parseWorkflowMention("@centaur optimize x", "centaur")).toBeUndefined();
  expect(parseWorkflowMention("quote @centaur !optimize x", "centaur")).toBeUndefined();
  expect(parseWorkflowMention("@another !optimize x", "centaur")).toBeUndefined();
  expect(parseWorkflowMention("@Centaur !optimize measure\nthen improve", "centaur"))
    .toEqual({command:"optimize",goal:"measure\nthen improve"});
});

import { encodeMattermostThreadKey, handleWorkflowCommand } from "../src/index";

test("workflow launches and cancellation are scoped to the channel, original post and author", async () => {
  type Args = Parameters<typeof handleWorkflowCommand>;
  const calls: [string, unknown][] = [];
  const state = {};
  const thread = {
    id: encodeMattermostThreadKey("alpha", "post1"),
    state, setState: async (data: object) => Object.assign(state, data),
    post: async () => {},
  } as unknown as Args[0];
  const message = (userId: string, text: string, id = "post1") => ({
    id, text, author: { userId, isBot: false },
  } as Args[1]);
  const options = {
    apiUrl: "http://test.local",
    workflowCommands: [{ channel: "alpha", command: "optimize", workflow: "fixed" }],
    fetch: async (url: URL, args: RequestInit) => {
      calls.push([url.pathname, JSON.parse(String(args.body))]);
      return Response.json({ run_id: "abc" });
    },
  } as unknown as Args[2];
  const start = message("alice", "@centaur !optimize speed");
  expect(await handleWorkflowCommand(thread, start, { ...options, workflowCommands: [] })).toBe(false);
  await handleWorkflowCommand(thread, start, options);
  await handleWorkflowCommand(thread, message("bob", "@centaur !optimize stop", "post2"), options);
  await handleWorkflowCommand(thread, message("alice", "@centaur !optimize more", "post3"), options);
  expect(calls).toEqual([["/api/workflows/runs", {
    workflow_name: "fixed", idempotency_key: "mattermost.workflow:post1",
    input: { goal: "speed", mattermost: { channel_id: "alpha", root_id: "post1", user_id: "alice" } },
  }]]);
  await handleWorkflowCommand(thread, message("alice", "@centaur !optimize stop", "post4"), options);
  expect(calls[1]?.[0]).toBe("/api/workflows/runs/abc/cancel");
});
