import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import { createMemoryState } from "@chat-adapter/state-memory";
import { createMattermostbot } from "../src/index";
import {
  clearMattermostChannelCacheForTests,
  resolveMattermostDirectMessageIdentity,
} from "../src/mattermost-allowlist";
import { forwardToSessionApi } from "../src/session-api";
import type {
  ForwardSessionInput,
  MattermostbotFetch,
  MattermostbotOptions,
} from "../src/types";

const CHANNEL_ID = "dmchannel1";
const USER_ID = "user-1";
const BOT_ID = "bot-id";
const THREAD_KEY = `mattermost:${Buffer.from(CHANNEL_ID).toString("base64url")}:${Buffer.from("root1").toString("base64url")}`;

type FakeUser = Record<string, unknown>;

function fakeMattermost(input: {
  channel: Record<string, unknown>;
  users?: Record<string, FakeUser>;
  /** Client config body; `"fail"` makes the call return 500. */
  config?: Record<string, unknown> | "fail";
}) {
  const requested: string[] = [];
  const fetch = (async (request: RequestInfo | URL) => {
    const url = new URL(typeof request === "string" ? request : String(request));
    requested.push(url.pathname);
    if (url.pathname === "/api/v4/config/client") {
      if (url.searchParams.get("format") !== "old") {
        return new Response("bad format", { status: 400 });
      }
      if (input.config === "fail") return new Response("no", { status: 500 });
      return Response.json(input.config ?? {});
    }
    if (url.pathname === `/api/v4/channels/${CHANNEL_ID}`) {
      return Response.json({ id: CHANNEL_ID, ...input.channel });
    }
    const userId = /^\/api\/v4\/users\/([^/]+)$/.exec(url.pathname)?.[1];
    const user = userId ? input.users?.[userId] : undefined;
    if (user) return Response.json(user);
    return new Response("not found", { status: 404 });
  }) as unknown as MattermostbotFetch;
  const options = {
    apiUrl: "http://api.test",
    baseUrl: "http://mattermost.test",
    botToken: "token",
    fetch,
  } as MattermostbotOptions;
  const configLookups = () =>
    requested.filter((path) => path === "/api/v4/config/client").length;
  const userLookups = () =>
    requested.filter((path) => path.startsWith("/api/v4/users/")).length;
  return { options, requested, userLookups, configLookups };
}

const dmChannel = { type: "D", name: `${BOT_ID}__${USER_ID}` };
const verifiedUser = {
  id: USER_ID,
  email: "ada@example.com",
  email_verified: true,
};
const author = { userId: USER_ID, isBot: false, isMe: false };

beforeEach(() => clearMattermostChannelCacheForTests());

describe("Mattermost DM identity lookup", () => {
  it("returns the verified email of the DM author, trimmed", async () => {
    const mm = fakeMattermost({
      channel: dmChannel,
      users: { [USER_ID]: { ...verifiedUser, email: " ada@example.com " } },
    });
    expect(
      await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
    ).toEqual({ email: "ada@example.com" });
  });

  it("omits the email unless Mattermost reports it verified", async () => {
    for (const user of [
      { ...verifiedUser, email_verified: false },
      { ...verifiedUser, email_verified: "true" },
      { id: USER_ID, email: "ada@example.com" },
      { ...verifiedUser, email: "" },
      { ...verifiedUser, email: "   " },
      { id: USER_ID, email_verified: true },
      { ...verifiedUser, id: "someone-else" },
    ]) {
      clearMattermostChannelCacheForTests();
      const mm = fakeMattermost({
        channel: dmChannel,
        users: { [USER_ID]: user },
      });
      expect(
        await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
      ).toEqual({});
    }
  });

  describe("when Mattermost omits email_verified", () => {
    const hidden = { id: USER_ID, email: "ada@example.com" };
    const identity = (config: Record<string, unknown> | "fail" | undefined, user: FakeUser = hidden) => {
      const mm = fakeMattermost({
        channel: dmChannel,
        users: { [USER_ID]: user },
        config,
      });
      return resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author);
    };

    it("trusts the address when the server requires verification", async () => {
      expect(await identity({ RequireEmailVerification: "true" })).toEqual({
        email: "ada@example.com",
      });
    });

    it("does not trust it when verification is not required", async () => {
      expect(await identity({ RequireEmailVerification: "false" })).toEqual({});
      expect(await identity({})).toEqual({});
    });

    it("does not trust it when the config call fails", async () => {
      expect(await identity("fail")).toEqual({});
    });

    it("keeps an explicit true verified without reading the config", async () => {
      const mm = fakeMattermost({
        channel: dmChannel,
        users: { [USER_ID]: verifiedUser },
        config: "fail",
      });
      expect(
        await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
      ).toEqual({ email: "ada@example.com" });
      expect(mm.configLookups()).toBe(0);
    });

    it("keeps an explicit false unverified even when the server requires verification", async () => {
      const mm = fakeMattermost({
        channel: dmChannel,
        users: { [USER_ID]: { ...hidden, email_verified: false } },
        config: { RequireEmailVerification: "true" },
      });
      expect(
        await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
      ).toEqual({});
      expect(mm.configLookups()).toBe(0);
    });

    it("caches the setting", async () => {
      const mm = fakeMattermost({
        channel: dmChannel,
        users: { [USER_ID]: hidden },
        config: { RequireEmailVerification: "true" },
      });
      await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author);
      await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author);
      expect(mm.configLookups()).toBe(1);
    });

    it("does not read the config for non-DM channels or non-members", async () => {
      const mm = fakeMattermost({
        channel: { type: "O", name: "ops" },
        users: { [USER_ID]: hidden },
        config: { RequireEmailVerification: "true" },
      });
      expect(
        await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
      ).toBeUndefined();
      expect(mm.configLookups()).toBe(0);
    });
  });

  it("still marks the DM when the user lookup fails", async () => {
    const mm = fakeMattermost({ channel: dmChannel });
    expect(
      await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
    ).toEqual({});
    expect(mm.userLookups()).toBe(1);
  });

  it("never looks up a user outside a one-to-one DM", async () => {
    for (const type of ["O", "P", "G", undefined]) {
      clearMattermostChannelCacheForTests();
      const mm = fakeMattermost({
        channel: { type, name: `${BOT_ID}__${USER_ID}` },
        users: { [USER_ID]: verifiedUser },
      });
      expect(
        await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author),
      ).toBeUndefined();
      expect(mm.userLookups()).toBe(0);
    }
  });

  it("never looks up the channel's bots, the bot itself or a non-member", async () => {
    for (const who of [
      { userId: USER_ID, isBot: true },
      { userId: USER_ID, isMe: true },
      { userId: undefined },
      { userId: "outsider" },
    ]) {
      clearMattermostChannelCacheForTests();
      const mm = fakeMattermost({
        channel: dmChannel,
        users: { [USER_ID]: verifiedUser, outsider: verifiedUser },
      });
      expect(
        await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, who),
      ).toEqual({});
      expect(mm.userLookups()).toBe(0);
    }
  });

  it("caches the user by id", async () => {
    const mm = fakeMattermost({
      channel: dmChannel,
      users: { [USER_ID]: verifiedUser },
    });
    await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author);
    await resolveMattermostDirectMessageIdentity(mm.options, THREAD_KEY, author);
    expect(mm.userLookups()).toBe(1);
  });

  it("returns nothing for a thread key that is not Mattermost's", async () => {
    const mm = fakeMattermost({ channel: dmChannel });
    expect(
      await resolveMattermostDirectMessageIdentity(mm.options, "slack:T1:D1:1.1", author),
    ).toBeUndefined();
    expect(mm.requested).toEqual([]);
  });
});

describe("create-session metadata", () => {
  async function createBody(directMessage?: ForwardSessionInput["directMessage"]) {
    const bodies: Array<{ metadata: Record<string, unknown> }> = [];
    const fetch = (async (_url: unknown, init?: RequestInit) => {
      bodies.push(JSON.parse(String(init?.body)));
      return Response.json({ ok: true });
    }) as unknown as MattermostbotFetch;
    await forwardToSessionApi(
      { apiUrl: "http://api.test", baseUrl: "http://mattermost.test", botToken: "t", fetch } as MattermostbotOptions,
      {
        afterEventId: 0,
        conversationName: "Direct",
        directMessage,
        messages: [],
        onEventId: () => undefined,
        openStream: false,
        threadId: THREAD_KEY,
      },
    );
    return bodies[0]!.metadata;
  }

  it("sends the DM marker and verified email", async () => {
    expect(await createBody({ email: "ada@example.com" })).toMatchObject({
      mattermost_channel_type: "D",
      mattermost_user_email: "ada@example.com",
    });
  });

  it("sends only the DM marker without a verified email", async () => {
    const metadata = await createBody({});
    expect(metadata.mattermost_channel_type).toBe("D");
    expect("mattermost_user_email" in metadata).toBe(false);
  });

  it("sends neither field outside a DM", async () => {
    const metadata = await createBody(undefined);
    expect("mattermost_channel_type" in metadata).toBe(false);
    expect("mattermost_user_email" in metadata).toBe(false);
  });
});

let activeServer: ReturnType<typeof Bun.serve> | undefined;
let activeBot: ReturnType<typeof createMattermostbot> | undefined;

afterEach(async () => {
  await activeBot?.chat.shutdown().catch(() => undefined);
  activeBot = undefined;
  activeServer?.stop(true);
  activeServer = undefined;
});

function waitFor(predicate: () => boolean, timeoutMs = 5_000): Promise<void> {
  const started = Date.now();
  return new Promise((resolve, reject) => {
    const check = (): void => {
      if (predicate()) return resolve();
      if (Date.now() - started >= timeoutMs) {
        return reject(new Error("timed out waiting for fake Mattermost event"));
      }
      setTimeout(check, 10);
    };
    check();
  });
}

async function runTurn(input: {
  channelType: "D" | "O";
  user: Record<string, unknown>;
}): Promise<{ metadata: Record<string, unknown> }> {
  const sockets: Array<{ send(data: string): void }> = [];
  const creates: Array<Record<string, unknown>> = [];
  let executes = 0;
  const channelId = "channelabc1";
  const rootPost = {
    id: "rootpost1",
    channel_id: channelId,
    user_id: USER_ID,
    message: "@centaur hello",
    type: "",
    create_at: Date.now(),
    update_at: 0,
    edit_at: 0,
    delete_at: 0,
    is_pinned: false,
    root_id: "",
  };

  activeServer = Bun.serve<undefined>({
    port: 0,
    fetch: async (request, server) => {
      const url = new URL(request.url);
      if (url.pathname === "/api/v4/websocket") {
        if (server.upgrade(request)) return undefined;
        return new Response("upgrade failed", { status: 400 });
      }
      if (url.pathname.startsWith("/api/session/")) {
        const suffix = url.pathname.split("/").filter(Boolean)[3] ?? "";
        if (request.method === "POST" && !suffix) {
          creates.push(((await request.json()) as { metadata: Record<string, unknown> }).metadata);
          return Response.json({ ok: true });
        }
        if (request.method === "POST" && suffix === "messages") return Response.json({ ok: true });
        if (request.method === "POST" && suffix === "execute") {
          executes += 1;
          return Response.json({ execution_id: "exec-1", ok: true, status: "running" });
        }
        if (suffix === "events") {
          return new Response("id: 1\nevent: session.execution_completed\ndata: {}\n\n", {
            headers: { "content-type": "text/event-stream" },
          });
        }
      }
      if (url.pathname === "/api/v4/users/me") {
        return Response.json({ id: BOT_ID, username: "centaur", is_bot: true });
      }
      if (url.pathname === `/api/v4/users/${USER_ID}`) {
        return Response.json(input.user);
      }
      if (url.pathname === `/api/v4/channels/${channelId}`) {
        return Response.json({
          id: channelId,
          name: input.channelType === "D" ? `${BOT_ID}__${USER_ID}` : "ops",
          display_name: input.channelType === "D" ? "" : "Ops",
          team_id: input.channelType === "D" ? "" : "team-allowed",
          type: input.channelType,
        });
      }
      if (url.pathname.startsWith("/api/v4/posts/rootpost1")) {
        return Response.json(
          url.pathname.endsWith("/thread")
            ? { order: [rootPost.id], posts: { [rootPost.id]: rootPost } }
            : rootPost,
        );
      }
      if (url.pathname === "/api/v4/posts" && request.method === "POST") {
        return Response.json({ ...rootPost, id: "reply-1", user_id: BOT_ID });
      }
      if (url.pathname.startsWith("/api/v4/posts/reply-1")) {
        return Response.json({ ...rootPost, id: "reply-1", user_id: BOT_ID });
      }
      return new Response("not found", { status: 404 });
    },
    websocket: {
      open(socket) {
        sockets.push(socket);
      },
      message(socket, data) {
        const payload = JSON.parse(String(data)) as { action?: string; seq?: number };
        if (payload.action !== "authentication_challenge") return;
        socket.send(JSON.stringify({ seq_reply: payload.seq, status: "OK" }));
      },
    },
  });

  const baseUrl = `http://127.0.0.1:${activeServer.port}`;
  activeBot = createMattermostbot({
    apiKey: "key",
    apiUrl: baseUrl,
    baseUrl,
    botToken: "token",
    directMessages: true,
    state: createMemoryState(),
    teamAllowlist: ["team-allowed"],
    userName: "centaur",
    websocket: { reconnectDelayMs: 10, maxReconnectDelayMs: 50 },
  });
  await activeBot.chat.initialize();
  await waitFor(() => sockets.length === 1);
  sockets[0]?.send(
    JSON.stringify({
      event: "posted",
      data: {
        channel_type: input.channelType,
        post: JSON.stringify(rootPost),
        sender_name: "alice",
      },
    }),
  );
  await waitFor(() => creates.length >= 1 && executes >= 1);
  return { metadata: creates[0]! };
}

describe("Mattermost bot DM email wiring", () => {
  it("stamps the verified email on a DM session", async () => {
    const { metadata } = await runTurn({
      channelType: "D",
      user: { id: USER_ID, username: "alice", email: "ada@example.com", email_verified: true },
    });
    expect(metadata).toMatchObject({
      mattermost_channel_type: "D",
      mattermost_user_email: "ada@example.com",
    });
  });

  it("sends no email for an unverified DM author", async () => {
    const { metadata } = await runTurn({
      channelType: "D",
      user: { id: USER_ID, username: "alice", email: "ada@example.com", email_verified: false },
    });
    expect(metadata.mattermost_channel_type).toBe("D");
    expect("mattermost_user_email" in metadata).toBe(false);
  });

  it("sends neither field for a channel post, even from a verified author", async () => {
    const { metadata } = await runTurn({
      channelType: "O",
      user: { id: USER_ID, username: "alice", email: "ada@example.com", email_verified: true },
    });
    expect("mattermost_channel_type" in metadata).toBe(false);
    expect("mattermost_user_email" in metadata).toBe(false);
  });
});
