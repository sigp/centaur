import { createRemoteJWKSet, jwtVerify } from "jose";
import { join } from "node:path";
import type { MattermostbotOptions } from "./types";
import {
  command,
  ControlError,
  ended,
  handId,
  identity,
  isMember,
  privateChannel,
  recent,
  runId,
  type Rule,
  type Run,
} from "./run-control";

type Subject = { email: string; expires: number };
type Binding = { rule: Rule; run: Run; user: string; canManage: boolean; canAttach: boolean };
type SocketData = {
  upstream: WebSocket;
  valid: () => Promise<boolean>;
  timer?: ReturnType<typeof setInterval>;
};
type Verify = (jwt: string) => Promise<Subject>;
const publicDir = join(import.meta.dir, "../web");
export function webAsset(path: string): string | undefined {
  if (path === "/" || /^\/runs\/[a-f0-9-]{36}$/.test(path)) return join(publicDir, "hands.html");
  if (path === "/icon-dark.svg" || path === "/icon-light.svg") return join(publicDir, path.slice(1));
  if (/^\/spa\/assets\/[a-zA-Z0-9_-]+\.(css|js|woff2|svg)$/.test(path)) return join(publicDir, path.slice(5));
}
const safeHeaders = {
  "cache-control": "no-store",
  "referrer-policy": "no-referrer",
  "x-content-type-options": "nosniff",
  "content-security-policy":
    "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
};
function reply(body: unknown, status = 200) {
  return Response.json(body, { status, headers: safeHeaders });
}
function assertAccess(ok: unknown, code = 403, message = "Permission denied"): asserts ok {
  if (!ok) throw new ControlError(code, message);
}
function snapshot({ rule, run, user, canManage, canAttach }: Binding) {
  return {
    ...run.status,
    root: run.root_id,
    command: rule.command ?? rule.workflow,
    workflow: rule.workflow,
    ...(rule.title ? { title: rule.title.trim() } : {}),
    started: run.started,
    owner: run.author === user || (run.sandbox === true && canManage),
    can_manage: canManage,
    attachable: run.attachable && !ended(run) && canAttach,
    ended: ended(run),
  };
}
function handUrl(o: MattermostbotOptions, b: Binding, op: "pty" | "output", expected: string) {
  assertAccess(op === "pty" ? b.canAttach : b.canManage);
  assertAccess(
    handId.test(expected) && b.run.status.hand === expected && b.run.attachable && !ended(b.run),
    409,
    "Original Hand unavailable",
  );
  const url = new URL("/api/workflows/mattermost/" + op, o.apiUrl);
  url.search = new URLSearchParams({
    channel_id: b.rule.channel,
    workflow_name: b.rule.workflow,
    root_id: b.run.root_id,
    user_id: b.user,
    run_id: b.run.status.run_id,
    hand: expected,
  }).toString();
  if (op === "pty") url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  return url;
}
async function findRuns(o: MattermostbotOptions, user: string) {
  const visible = await Promise.all(
    (o.workflowCommands ?? []).map(async (rule) => {
      if (!(await isMember(o, rule, user))) return undefined;
      const rows = await recent(o, rule);
      const shared = rows.some((r) => r.author !== user && (r.channel_controls || r.channel_terminal))
        && await privateChannel(o, rule).catch(() => false);
      return {
        rule,
        runs: rows.map((run) => {
          // A queued run can be cancelled before it has a Hand.
          const canManage = run.author === user ||
            (shared && rule.channel_controls === true && run.channel_controls === true);
          const canAttach = canManage ||
            (shared && rule.channel_terminal === true && run.channel_terminal === true);
          return { rule, run, user, canManage, canAttach };
        }),
      };
    }),
  );
  const channels = visible.filter((c) => c !== undefined);
  const team = o.teamAllowlist?.length === 1 ? o.teamAllowlist[0] : undefined;
  return {
    runs: channels.flatMap((c) => c.runs).sort((a, b) => b.run.started - a.run.started),
    commands: channels
      .filter(({ rule }) => Boolean(rule.command))
      .map(({ rule }) => ({
        command: rule.command!,
        mention: "@" + (o.userName ?? "centaur").replace(/^@/, "") + " !" + rule.command!,
        channel: rule.channel_name,
        team,
      })),
  };
}

export function startRunServer(o: MattermostbotOptions, verifyForTest?: Verify) {
  const config = o.runControl!;
  const keys = createRemoteJWKSet(new URL(config.issuer + "/cdn-cgi/access/certs"));
  const verify: Verify =
    verifyForTest ??
    (async (token) => {
      const { payload } = await jwtVerify(token, keys, {
        issuer: config.issuer,
        audience: config.audience,
        algorithms: ["RS256"],
        requiredClaims: ["exp", "sub", "email"],
      });
      assertAccess(typeof payload.email === "string" && typeof payload.exp === "number" && !!payload.sub);
      return { email: payload.email, expires: payload.exp };
    });
  // A separate listener keeps the integration endpoints off the web tunnel.
  return Bun.serve<SocketData>({
    port: config.port,
    maxRequestBodySize: 1024,
    async fetch(req, server) {
      try {
        const path = new URL(req.url).pathname;
        const token = req.headers.get("cf-access-jwt-assertion");
        assertAccess(token, 401, "Sign in through Access");
        const person = await verify(token).catch(() => undefined);
        assertAccess(person && person.expires * 1000 > Date.now(), 401, "Session expired");
        const page = webAsset(path);
        if (page && req.method === "GET") {
          const file = Bun.file(page);
          assertAccess(await file.exists(), 404, "Not found");
          return new Response(file, { headers: safeHeaders });
        }
        const match = /^\/api\/runs(?:\/([a-f0-9-]{36})(?:\/(stop|pty|output|artifacts)(?:\/(hnd_[0-9a-f]{12}|[a-f0-9-]{36}))?)?)?$/.exec(path);
        assertAccess(match, 404, "Not found");
        const [, id, action, expected] = match;
        const remove = action === "artifacts" && req.method === "DELETE";
        if (remove) {
          assertAccess(expected && runId.test(expected) && req.headers.get("x-centaur-confirm") === expected);
          assertAccess(req.headers.get("origin") === config.origin);
        } else {
          assertAccess(req.method === (action === "stop" ? "POST" : "GET"), 405, "Unsupported method");
        }
        if (req.headers.has("origin") || action === "pty" || action === "stop") {
          assertAccess(req.headers.get("origin") === config.origin);
        }
        if (action === "stop") assertAccess(req.headers.get("x-centaur-confirm") === id);
        const user = await identity(o, person.email);
        const { runs, commands } = await findRuns(o, user);
        if (!id)
          return reply({
            runs: runs.map(snapshot),
            site: o.baseUrl,
            commands,
            ...(config.opener ? { opener: config.opener } : {}),
          });
        const b = runs.find((x) => x.run.status.run_id === id);
        assertAccess(runId.test(id) && b, 404, "Run unavailable");
        if (!action) return reply({ run: snapshot(b), site: o.baseUrl });
        if (action === "artifacts") {
          // Shared controls do not grant access to saved files for user-authored runs;
          // channel-scoped sandbox runs grant access to verified private channel members.
          assertAccess(user === b.run.author || (b.run.sandbox === true && b.canManage));
          assertAccess(!expected || runId.test(expected), 404, "Artifact unavailable");
          const url = new URL("/api/workflows/mattermost/artifacts", o.apiUrl);
          url.search = new URLSearchParams({
            channel_id: b.rule.channel, workflow_name: b.rule.workflow, user_id: user,
            root_id: b.run.root_id, run_id: id, ...(expected ? { id: expected } : {}),
          }).toString();
          const response = await (o.fetch ?? fetch)(url, {
            headers: { authorization: "Bearer " + o.apiKey },
            redirect: "error",
            signal: req.signal,
            method: req.method,
          });
          assertAccess(response.ok, response.status === 404 ? 404 : 503, "Artifact unavailable");
          if (remove) return reply({ removed: expected });
          if (!expected) return reply(await response.json());
          const headers = new Headers(safeHeaders);
          headers.set("content-type", "application/octet-stream");
          headers.set("content-disposition", response.headers.get("content-disposition") ?? "attachment");
          for (const name of ["content-length", "x-artifact-sha256"]) {
            const value = response.headers.get(name);
            if (value) headers.set(name, value);
          }
          return new Response(response.body, { headers });
        }
        assertAccess(action === "pty" ? b.canAttach : b.canManage);
        if (action === "stop") {
          assertAccess(!expected && !ended(b.run), 409, "Run has already finished");
          const view = await command(o, b.rule, "stop", {
            root_id: b.run.root_id,
            user_id: user,
            expected_run: id,
          });
          o.logger?.info("workflow_stop_requested", { run: id, user, state: view.state });
          return reply(view);
        }
        assertAccess(expected && handId.test(expected), 409, "Original Hand unavailable");
        const headers = { authorization: "Bearer " + o.apiKey };
        if (action === "output") {
          const resp = await (o.fetch ?? fetch)(handUrl(o, b, "output", expected), {
            headers,
            redirect: "error",
            signal: AbortSignal.timeout(10000),
          });
          assertAccess(resp.ok, 409, "No job output is available on this worker");
          const { output } = (await resp.json()) as { output: string };
          return reply({ output });
        }
        assertAccess(req.headers.get("upgrade")?.toLowerCase() === "websocket", 400, "WebSocket required");
        const upstream = new WebSocket(handUrl(o, b, "pty", expected).href, {
          headers,
        } as unknown as string[]);
        upstream.binaryType = "arraybuffer";
        // The first frame may contain the shell prompt. Buffer it during the
        // second handshake and impose a hard bound on slow consumers.
        const pending: (string | ArrayBuffer)[] = [];
        let pendingBytes = 0;
        upstream.onmessage = (ev) => {
          pendingBytes += typeof ev.data === "string" ? ev.data.length : ev.data.byteLength;
          if (pendingBytes > 262144) upstream.close();
          else pending.push(ev.data);
        };
        const opened = await new Promise<boolean>((resolve) => {
          const timer = setTimeout(() => resolve(false), 13000);
          function finish(value: boolean) {
            clearTimeout(timer);
            resolve(value);
          }
          upstream.onopen = () => finish(true);
          upstream.onerror = () => finish(false);
          upstream.onclose = () => finish(false);
        });
        if (!opened || req.signal.aborted) {
          upstream.close();
          throw new ControlError(409, "Original Hand unavailable");
        }
        const valid = async () =>
          person.expires * 1000 > Date.now() &&
          (await identity(o, person.email)) === user &&
          (await isMember(o, b.rule, user)) &&
          (user === b.run.author || (await privateChannel(o, b.rule)));
        if (user !== b.run.author && !(await valid().catch(() => false))) {
          upstream.close();
          throw new ControlError(403, "Channel access changed");
        }
        const data: SocketData & { pending: typeof pending } = { upstream, valid, pending };
        if (!server.upgrade(req, { data })) {
          upstream.close();
          throw new ControlError(400, "Upgrade failed");
        }
        o.logger?.info("workflow_terminal_opened", { run: id, user, hand: expected });
        return;
      } catch (e) {
        return e instanceof ControlError
          ? reply({ error: e.message }, e.code)
          : reply({ error: "Workflow service unavailable" }, 503);
      }
    },
    websocket: {
      maxPayloadLength: 65536,
      backpressureLimit: 1024 * 1024,
      closeOnBackpressureLimit: true,
      idleTimeout: 90,
      sendPings: true,
      open(ws) {
        const u = ws.data.upstream;
        if (u.readyState !== WebSocket.OPEN) {
          ws.close(1011);
          return;
        }
        u.onmessage = (event) => {
          if (ws.send(event.data) === 0) ws.close(1011);
        };
        u.onclose = () => ws.close(1000);
        u.onerror = () => ws.close(1011);
        for (const frame of (ws.data as SocketData & { pending: (string | ArrayBuffer)[] }).pending.splice(0))
          ws.send(frame);
        ws.data.timer = setInterval(async () => {
          if (!(await ws.data.valid().catch(() => false))) ws.close(1008);
        }, 30000);
      },
      message(ws, msg) {
        const u = ws.data.upstream;
        if (u.readyState !== WebSocket.OPEN || u.bufferedAmount > 1024 * 1024) ws.close(1011);
        else u.send(msg);
      },
      close(ws) {
        clearInterval(ws.data.timer);
        ws.data.upstream.close();
      },
    },
  });
}
