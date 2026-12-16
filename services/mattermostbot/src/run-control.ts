import { createHash, createHmac, timingSafeEqual } from "node:crypto";
import type { StateAdapter } from "chat";
import type { MattermostbotOptions } from "./types";
import { isMattermostTeamRecordAllowed } from "./mattermost-allowlist";
import { workflowStatusText } from "./workflow-commands";

export type Rule = NonNullable<MattermostbotOptions["workflowCommands"]>[number];
export interface Run {
  task_id?: string;
  author: string;
  root_id: string;
  sandbox?: boolean;
  started: number;
  attachable: boolean;
  channel_terminal?: boolean;
  channel_controls?: boolean;
  status: { run_id: string; state: string; hand?: string; [key: string]: unknown };
}
export interface LocalTerminalOpener {
  label: string;
  scheme: string;
}
export interface Config {
  origin: string;
  callbacks: string;
  issuer: string;
  audience: string;
  port: number;
  opener?: LocalTerminalOpener;
}
const forbiddenSchemes = new Set(["http", "https", "javascript", "data", "vbscript", "file", "blob", "about"]);
export const mmId = /^[a-z0-9]{26}$/;
export const runId = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/;
export const handId = /^hnd_[a-f0-9]{12}$/;
export const ended = (run: Run) => ["completed", "cancelled", "failed"].includes(run.status.state);

export class ControlError extends Error {
  constructor(
    readonly code: number,
    message: string,
  ) {
    super(message);
  }
}
export function configFromEnv(env: NodeJS.ProcessEnv): Config | undefined {
  const origin = env.WORKFLOW_WEB_ORIGIN;
  if (!origin) return;
  const callbacks = env.WORKFLOW_CALLBACK_ORIGIN;
  const issuer = env.WORKFLOW_ACCESS_ISSUER;
  const audience = env.WORKFLOW_ACCESS_AUD;
  const port = Number(env.WORKFLOW_WEB_PORT ?? "3002");
  const openLabel = env.WORKFLOW_CLIENT_OPEN_LABEL?.trim();
  const openScheme = env.WORKFLOW_CLIENT_OPEN_SCHEME?.trim().toLowerCase();
  if (
    !/^https:\/\/[a-z0-9.-]+$/.test(origin) ||
    !callbacks ||
    !/^https?:\/\/[a-z0-9.-]+(:\d+)?$/.test(callbacks) ||
    !issuer ||
    !/^https:\/\/[a-z0-9-]+\.cloudflareaccess\.com$/.test(issuer) ||
    !audience ||
    !Number.isInteger(port) ||
    port < 1024 ||
    port > 65535 ||
    Boolean(openLabel) !== Boolean(openScheme) ||
    (openLabel && !/^[A-Za-z0-9][A-Za-z0-9 ._-]{0,31}$/.test(openLabel)) ||
    (openScheme && (!/^[a-z][a-z0-9+.-]{1,31}$/.test(openScheme) || forbiddenSchemes.has(openScheme)))
  ) {
    throw new Error("Invalid workflow access settings");
  }
  const opener = openLabel && openScheme ? { label: openLabel, scheme: openScheme } : undefined;
  return { origin, callbacks, issuer, audience, port, ...(opener ? { opener } : {}) };
}

export async function mm<T>(
  o: MattermostbotOptions,
  path: string,
  method = "GET",
  body?: unknown,
): Promise<T> {
  const response = await (o.fetch ?? fetch)(new URL("/api/v4/" + path, o.baseUrl), {
    method,
    headers: { authorization: "Bearer " + o.botToken, "content-type": "application/json" },
    redirect: "error",
    signal: AbortSignal.timeout(8000),
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!response.ok)
    throw new ControlError(
      [401, 403, 404].includes(response.status) ? 403 : 502,
      "Mattermost access unavailable",
    );
  return (await response.json()) as T;
}

export async function command(o: MattermostbotOptions, rule: Rule, action: string, fields: object = {}) {
  const response = await (o.fetch ?? fetch)(new URL("/api/workflows/mattermost/command", o.apiUrl), {
    method: "POST",
    headers: { authorization: "Bearer " + o.apiKey, "content-type": "application/json" },
    redirect: "error",
    signal: AbortSignal.timeout(12000),
    body: JSON.stringify({ workflow_name: rule.workflow, channel_id: rule.channel, action, ...fields }),
  });
  if (!response.ok)
    throw new ControlError(
      [403, 404].includes(response.status) ? response.status : 502,
      "Workflow unavailable",
    );
  return (await response.json()) as Record<string, unknown>;
}
export async function recent(o: MattermostbotOptions, rule: Rule): Promise<Run[]> {
  const { runs } = await command(o, rule, "runs");
  if (!Array.isArray(runs)) throw new ControlError(502, "Run list unavailable");
  return (runs as Run[]).filter(
    (r) =>
      runId.test(r.status?.run_id) &&
      ((mmId.test(r.root_id) && mmId.test(r.author)) ||
        (r.sandbox === true && (mmId.test(r.root_id) || runId.test(r.root_id)))),
  );
}
export async function isMember(o: MattermostbotOptions, rule: Rule, id: string) {
  if (!mmId.test(id)) return false;
  try {
    const m = await mm<{ user_id: string; channel_id: string }>(
      o,
      `channels/${rule.channel}/members/${id}`,
    );
    return m.user_id === id && m.channel_id === rule.channel;
  } catch (error) {
    if (error instanceof ControlError && error.code === 403) return false;
    throw error;
  }
}

// Read the live channel, bypassing the chat adapter's metadata cache. A
// channel made public or archived must lose shared access promptly.
export async function privateChannel(o: MattermostbotOptions, rule: Rule) {
  if (rule.channel_terminal !== true && rule.channel_controls !== true) return false;
  const channel = await mm<{ id: string; team_id: string; type: string; delete_at: number }>(
    o, "channels/" + rule.channel,
  );
  return channel.id === rule.channel && channel.type === "P" && channel.delete_at === 0 &&
    (await isMattermostTeamRecordAllowed(channel, o));
}

export function workflowInput(rule: Rule, goal: string, user: string, root: string) {
  return {
    goal,
    mattermost: {
      channel_id: rule.channel,
      user_id: user,
      root_id: root,
      ...(rule.channel_terminal === true || rule.channel_controls === true ? { terminal_access: "channel" } : {}),
      ...(rule.channel_controls === true ? { control_access: "channel" } : {}),
    },
  };
}

export async function identity(o: MattermostbotOptions, email: string): Promise<string> {
  const user = await mm<{
    id: string;
    email: string;
    is_bot?: boolean;
    delete_at: number;
    email_verified?: boolean;
  }>(o, "users/email/" + encodeURIComponent(email));
  if (
    !mmId.test(user.id) ||
    user.email?.toLowerCase() !== email.toLowerCase() ||
    user.delete_at !== 0 ||
    user.is_bot ||
    user.email_verified === false
  )
    throw new ControlError(403, "No active verified Mattermost account");
  if (user.email_verified !== true) {
    const cfg = await mm<{ RequireEmailVerification?: string }>(o, "config/client?format=old");
    if (cfg.RequireEmailVerification !== "true")
      throw new ControlError(403, "Email verification required");
  }
  return user.id;
}

function signature(
  o: MattermostbotOptions,
  rule: Rule,
  root: string,
  id: string,
  action: string,
): Buffer {
  if (!o.apiKey) throw new Error("Missing workflow ingress credentials");
  return createHmac("sha256", o.apiKey)
    .update(JSON.stringify(["run-card-v1", rule.channel, rule.workflow, root, id, action]))
    .digest();
}

export function card(
  o: MattermostbotOptions,
  rule: Rule,
  root: string,
  id: string,
  run?: Run,
  taskId?: string,
) {
  const conf = o.runControl!;
  const state = run?.status.state ?? "pending";
  const done = run && ended(run);
  const url = conf.origin + "/runs/" + id;
  const activity = workflowStatusText(run?.status ?? { state }, "", false) ?? "Starting workflow…";
  const controls = rule.channel_controls === true && (!run || run.channel_controls === true);
  const shell = rule.channel_terminal === true && (!run || run.channel_terminal === true);
  const access = controls
    ? "While this channel is private, members can open a shell, view Job output and stop this run."
    : shell
      ? "Channel members can open a shell while this channel is private. Only the starter can use Job output or Stop."
      : "";
  const hand = run?.status.hand;
  const links = [`[Open run](${url})`];
  if (run?.attachable && hand && handId.test(hand)) {
    links.push(
      `[Job output](${url}#output)`,
      `[Browser terminal](${url}#terminal-${hand})`,
    );
    if (conf.opener) {
      links.push(`[Open in ${conf.opener.label}](${url}#open-${hand})`);
    }
  }
  // The confirmation page checks the signed-in user independently. A callback
  // alone cannot authorize a stop, open a shell, or disclose output.
  const actions = (done ? [] : ["status", "stop"]).map((action) => ({
    id: "run" + action,
    name: action === "status" ? "Check status" : "Stop…",
    type: "button",
    style: action === "stop" ? "danger" : "default",
    integration: {
      url: conf.callbacks + "/api/mattermost/run",
      context: {
        root,
        id,
        action,
        proof: signature(o, rule, root, id, action).toString("hex"),
      },
    },
  }));
  const heading = rule.title?.trim() || rule.workflow.replaceAll("_", " ");
  const resolvedTaskId =
    taskId && runId.test(taskId)
      ? taskId
      : run?.task_id && runId.test(run.task_id)
        ? run.task_id
        : undefined;
  return {
    message: `**${heading}** · ${links.join("  ·  ")}`,
    props: {
      centaur_run_id: id,
      ...(resolvedTaskId ? { centaur_task_id: resolvedTaskId } : {}),
      attachments: [
        {
          fallback: `${heading} · ${state}`,
          text: access && !done ? activity + "\n" + access : activity,
          color: state === "failed" ? "#cc4a43" : done ? "#67728a" : "#087c70",
          actions,
        },
      ],
    },
  };
}

export async function runAction(o: MattermostbotOptions, body: unknown) {
  const b = body as {
    channel_id?: string;
    post_id?: string;
    user_id?: string;
    context?: Record<string, string>;
  };
  const { root, id, action, proof } = b?.context ?? {};
  const rule = o.workflowCommands?.find(
    (r) =>
      r.channel === b?.channel_id &&
      typeof proof === "string" &&
      /^[a-f0-9]{64}$/.test(proof) &&
      !!root &&
      mmId.test(root) &&
      !!id &&
      runId.test(id) &&
      !!action &&
      ["status", "stop"].includes(action) &&
      timingSafeEqual(signature(o, r, root, id, action), Buffer.from(proof, "hex")),
  );
  if (
    !rule ||
    !b.post_id ||
    !mmId.test(b.post_id) ||
    !b.user_id ||
    !mmId.test(b.user_id) ||
    !id ||
    !root
  )
    throw new ControlError(403, "Invalid workflow action");
  const post = await mm<{
    root_id: string;
    channel_id: string;
    user_id: string;
    props?: { centaur_run_id?: string };
  }>(o, "posts/" + b.post_id);
  if (
    post.channel_id !== rule.channel ||
    post.root_id !== root ||
    post.props?.centaur_run_id !== id ||
    post.user_id !== (await mm<{ id: string }>(o, "users/me")).id ||
    !(await isMember(o, rule, b.user_id))
  )
    throw new ControlError(403, "Unavailable workflow action");
  const view = await command(o, rule, "status", { root_id: root, user_id: b.user_id, expected_run: id });
  const prefix = rule.command ? "@" + (o.userName ?? "centaur") + " !" + rule.command : "";
  if (action === "stop")
    return {
      ephemeral_text: `[Confirm cancellation in Centaur](${o.runControl!.origin}/runs/${id}#stop)`,
    };
  return { ephemeral_text: workflowStatusText(view, prefix, false) ?? "Status unavailable." };
}

type Pointer = { post: string; root: string; stamp?: string };
type ThreadPost = {
  id?: string;
  root_id?: string;
  channel_id?: string;
  user_id?: string;
  delete_at?: number;
  create_at?: number;
  props?: {
    centaur_run_id?: string;
    centaur_task_id?: string;
    attachments?: Array<{ text?: string }>;
  };
};
const key = (id: string) => "workflow-card:v1:" + id;
const claimKey = (id: string) => "workflow-card-claim:v1:" + id;
const cardIdentity = (id: string, taskId?: string) => (taskId && runId.test(taskId) ? taskId : id);
const ttl = 8 * 24 * 3600 * 1000;

async function findExistingThreadCard(
  o: MattermostbotOptions,
  rule: Rule,
  root: string,
  id: string,
  taskId?: string,
  hand?: string,
): Promise<string | undefined> {
  try {
    const [me, thread] = await Promise.all([
      mm<{ id?: string }>(o, "users/me"),
      mm<{ order?: string[]; posts?: Record<string, ThreadPost> }>(o, `posts/${root}/thread`),
    ]);
    if (!me?.id || !mmId.test(me.id) || !thread?.posts || typeof thread.posts !== "object") {
      return undefined;
    }
    const candidates = Object.values(thread.posts)
      .filter(
        (post): post is ThreadPost & { id: string } =>
          Boolean(post?.id && mmId.test(post.id)) &&
          post.channel_id === rule.channel &&
          post.root_id === root &&
          post.user_id === me.id &&
          (post.delete_at ?? 0) === 0 &&
          typeof post.props?.centaur_run_id === "string",
      )
      .sort((a, b) => (b.create_at ?? 0) - (a.create_at ?? 0));

    if (taskId && runId.test(taskId)) {
      const byTask = candidates.find((post) => post.props?.centaur_task_id === taskId);
      if (byTask) return byTask.id;
    }
    const byRun = candidates.find((post) => post.props?.centaur_run_id === id);
    if (byRun) return byRun.id;

    // Recover legacy cards posted before centaur_task_id existed when a task
    // retries across a rollout: a Hand ID belongs to a single workflow task.
    if (hand && handId.test(hand)) {
      const needle = "Hand `" + hand + "`";
      const byHand = candidates.find(
        (post) =>
          !post.props?.centaur_task_id &&
          post.props?.attachments?.some((att) => typeof att?.text === "string" && att.text.includes(needle)),
      );
      if (byHand) return byHand.id;
    }
    return undefined;
  } catch {
    return undefined;
  }
}

export async function postCard(
  o: MattermostbotOptions,
  state: StateAdapter,
  rule: Rule,
  root: string,
  id: string,
  taskId?: string,
  run?: Run,
) {
  if (!runId.test(id) || !mmId.test(root)) return false;
  const resolvedTaskId = taskId && runId.test(taskId) ? taskId : run?.task_id && runId.test(run.task_id) ? run.task_id : undefined;
  const cardId = cardIdentity(id, resolvedTaskId);
  if (await state.get(key(cardId))) return true;
  if (cardId !== id && (await state.get(key(id)))) return true;
  const data = card(o, rule, root, id, run, resolvedTaskId);
  const post = await mm<{ id: string }>(o, "posts", "POST", {
    channel_id: rule.channel,
    root_id: root,
    ...data,
  });
  const stamp = run ? createHash("sha256").update(JSON.stringify(data)).digest("hex") : undefined;
  await state.set(
    key(cardId),
    { post: post.id, root, ...(stamp ? { stamp } : {}) } satisfies Pointer,
    ttl,
  );
  return true;
}

export async function updateCards(o: MattermostbotOptions, state: StateAdapter) {
  for (const rule of o.workflowCommands ?? []) {
    for (const run of await recent(o, rule)) {
      const id = run.status.run_id;
      const taskId = run.task_id && runId.test(run.task_id) ? run.task_id : undefined;
      const cardId = cardIdentity(id, taskId);
      let legacyKey: string | undefined;
      let pointer = await state.get<Pointer>(key(cardId));
      if (!pointer && cardId !== id) {
        pointer = await state.get<Pointer>(key(id));
        if (pointer) legacyKey = key(id);
      }
      if (!pointer && o.runControl && !ended(run) && mmId.test(run.root_id)) {
        const existingPost = await findExistingThreadCard(
          o,
          rule,
          run.root_id,
          id,
          taskId,
          run.status.hand,
        );
        if (existingPost) {
          pointer = { post: existingPost, root: run.root_id };
          await state.set(key(cardId), pointer, ttl);
        } else if (
          run.sandbox === true &&
          Date.now() / 1000 - run.started < 3600 &&
          (await state.setIfNotExists(claimKey(cardId), true, ttl))
        ) {
          try {
            const racedPost = await findExistingThreadCard(
              o,
              rule,
              run.root_id,
              id,
              taskId,
              run.status.hand,
            );
            if (racedPost) {
              pointer = { post: racedPost, root: run.root_id };
              await state.set(key(cardId), pointer, ttl);
            } else {
              await postCard(o, state, rule, run.root_id, id, taskId, run);
              pointer = await state.get<Pointer>(key(cardId));
            }
          } catch {
            await state.delete(claimKey(cardId)).catch(() => {});
            o.logger?.warn("workflow_card_post_failed", { run: id, task: cardId });
            continue;
          }
        }
      }
      if (!pointer || pointer.root !== run.root_id || !mmId.test(pointer.post)) continue;
      const data = card(o, rule, pointer.root, id, run, taskId);
      const stamp = createHash("sha256").update(JSON.stringify(data)).digest("hex");
      if (stamp === pointer.stamp && !legacyKey) continue;
      try {
        await mm(o, "posts/" + pointer.post + "/patch", "PUT", data);
        if (ended(run)) {
          await state.delete(key(cardId));
        } else {
          await state.set(key(cardId), { ...pointer, stamp }, ttl);
        }
        if (legacyKey) await state.delete(legacyKey).catch(() => {});
      } catch {
        o.logger?.warn("workflow_card_refresh_failed", { run: id, task: cardId });
      }
    }
  }
}
