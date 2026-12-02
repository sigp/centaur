import type { Ctx } from "../centaur";
import type { SavedFile } from "../_lib/files";
import {
  DOWNLOAD_TIMEOUT_MS,
  downloadTo,
  multipart,
  outputPath,
  requireFiles,
  safeFilename,
} from "../_lib/files";
import { query, readJson } from "../_lib/http";

// Mattermost REST API v4. Behind iron-proxy, MATTERMOST_BOT_TOKEN is injected
// into the Authorization header on the configured MATTERMOST_BASE_URL host via
// ironProxy.infraHeaderGrants; locally MATTERMOST_BOT_TOKEN is read from env.

const UPLOAD_TIMEOUT_MS = 5 * 60 * 1000;

/** A Mattermost user record (bot or human). */
export interface MattermostUser {
  id: string;
  username: string;
  email?: string;
  first_name?: string;
  last_name?: string;
  nickname?: string;
  is_bot?: boolean;
  [field: string]: unknown;
}

/** A Mattermost team record. */
export interface MattermostTeam {
  id: string;
  name: string;
  display_name: string;
  description?: string;
  type?: string;
  [field: string]: unknown;
}

/** A Mattermost channel record (`type`: O=public, P=private, D=DM, G=group). */
export interface MattermostChannel {
  id: string;
  team_id: string;
  type: string;
  name: string;
  display_name: string;
  header?: string;
  purpose?: string;
  delete_at?: number;
  [field: string]: unknown;
}

/** Metadata for a file uploaded to Mattermost. */
export interface MattermostFileInfo {
  id: string;
  user_id?: string;
  post_id?: string;
  channel_id?: string;
  name: string;
  extension?: string;
  size: number;
  mime_type?: string;
  width?: number;
  height?: number;
  [field: string]: unknown;
}

/** A Mattermost post, enriched with optional author username and ISO timestamp. */
export interface MattermostPost {
  id: string;
  create_at: number;
  update_at?: number;
  delete_at?: number;
  user_id: string;
  channel_id: string;
  root_id: string;
  message: string;
  type?: string;
  file_ids?: string[];
  props?: Record<string, unknown>;
  metadata?: Record<string, unknown>;
  /** Resolved Mattermost username (when `resolve_users` is enabled). */
  username?: string;
  /** Resolved display name (when `resolve_users` is enabled). */
  display_name?: string;
  /** ISO-8601 UTC timestamp derived from `create_at`. */
  created_at?: string;
  [field: string]: unknown;
}

/** Chronological list of posts returned by `list_channel_posts`, `get_thread`, or `search_posts`. */
export interface MattermostPostList {
  channel_id?: string;
  posts: MattermostPost[];
  next_post_id?: string;
  prev_post_id?: string;
  has_next?: boolean;
}

/** Result of uploading a file to Mattermost (and optionally posting it). */
export interface UploadedMattermostFile {
  file: MattermostFileInfo;
  post?: MattermostPost;
}

/** Decoded Mattermost thread key (`mattermost:<b64url(channel_id)>[:<b64url(root_post_id)>]`). */
export interface ParsedMattermostThreadKey {
  channel_id: string;
  root_post_id?: string;
}

function apiBase(ctx: Ctx): string {
  const raw = (ctx.env.MATTERMOST_BASE_URL ?? "").trim().replace(/\/+$/, "");
  if (!raw) {
    throw new Error("MATTERMOST_BASE_URL is not set in the Code Mode environment");
  }
  return raw;
}

function authHeaders(ctx: Ctx, extra?: Record<string, string>): Record<string, string> {
  const headers: Record<string, string> = { ...(extra ?? {}) };
  // Behind iron-proxy the bot token is injected via infraHeaderGrants; locally it comes from env.
  const token = (ctx.env.MATTERMOST_BOT_TOKEN ?? "").trim();
  if (token) headers.authorization = `Bearer ${token}`;
  return headers;
}

async function apiGet<T>(ctx: Ctx, path: string, label: string): Promise<T> {
  const res = await ctx.fetch(`${apiBase(ctx)}${path}`, {
    method: "GET",
    headers: authHeaders(ctx, { accept: "application/json" }),
  });
  return (await readJson(res, label)) as T;
}

async function apiPost<T>(
  ctx: Ctx,
  path: string,
  body: unknown,
  label: string,
): Promise<T> {
  const res = await ctx.fetch(`${apiBase(ctx)}${path}`, {
    method: "POST",
    headers: authHeaders(ctx, {
      accept: "application/json",
      "content-type": "application/json",
    }),
    body: JSON.stringify(body),
  });
  return (await readJson(res, label)) as T;
}

function formatDisplayName(user: MattermostUser): string {
  const full = [user.first_name, user.last_name].filter(Boolean).join(" ").trim();
  return full || user.nickname || user.username;
}

async function resolveUsers(
  ctx: Ctx,
  userIds: string[],
): Promise<Map<string, MattermostUser>> {
  const unique = [...new Set(userIds.filter(Boolean))];
  const map = new Map<string, MattermostUser>();
  if (unique.length === 0) return map;
  for (let i = 0; i < unique.length; i += 200) {
    const batch = unique.slice(i, i + 200);
    const res = await ctx.fetch(`${apiBase(ctx)}/api/v4/users/ids`, {
      method: "POST",
      headers: authHeaders(ctx, {
        accept: "application/json",
        "content-type": "application/json",
      }),
      body: JSON.stringify(batch),
    });
    if (!res.ok) continue;
    const users = (await res.json()) as MattermostUser[];
    if (Array.isArray(users)) {
      for (const user of users) {
        if (user && typeof user.id === "string") map.set(user.id, user);
      }
    }
  }
  return map;
}

interface RawPostList {
  order?: string[];
  posts?: Record<string, MattermostPost>;
  next_post_id?: string;
  prev_post_id?: string;
  has_next?: boolean;
}

async function hydratePostList(
  ctx: Ctx,
  raw: RawPostList,
  shouldResolveUsers: boolean,
  channelId?: string,
): Promise<MattermostPostList> {
  const postMap = raw.posts ?? {};
  const orderedIds = Array.isArray(raw.order) ? raw.order : Object.keys(postMap);
  const posts = orderedIds
    .map((id) => postMap[id])
    .filter((p): p is MattermostPost => Boolean(p))
    .sort((a, b) => (a.create_at ?? 0) - (b.create_at ?? 0));

  const users = shouldResolveUsers
    ? await resolveUsers(
        ctx,
        posts.map((p) => p.user_id),
      )
    : new Map<string, MattermostUser>();

  const enriched = posts.map((post) => {
    const user = users.get(post.user_id);
    const created_at =
      typeof post.create_at === "number" && Number.isFinite(post.create_at)
        ? new Date(post.create_at).toISOString()
        : undefined;
    return {
      ...post,
      ...(user ? { username: user.username, display_name: formatDisplayName(user) } : {}),
      ...(created_at ? { created_at } : {}),
    };
  });

  return {
    ...(channelId ? { channel_id: channelId } : {}),
    posts: enriched,
    ...(raw.next_post_id ? { next_post_id: raw.next_post_id } : {}),
    ...(raw.prev_post_id ? { prev_post_id: raw.prev_post_id } : {}),
    ...(typeof raw.has_next === "boolean" ? { has_next: raw.has_next } : {}),
  };
}

function cleanChannelName(name: string): string {
  return name.trim().replace(/^#/, "").toLowerCase();
}

async function resolveChannelId(
  ctx: Ctx,
  args: { channel_id?: string; channel_name?: string; team_id?: string },
): Promise<string> {
  const direct = (args.channel_id ?? "").trim();
  if (direct) return direct;
  const name = args.channel_name ? cleanChannelName(args.channel_name) : "";
  if (!name) {
    throw new Error("channel_id or channel_name is required");
  }
  const channel = await get_channel({ channel_name: name, team_id: args.team_id }, ctx);
  return channel.id;
}

/** Return the Mattermost bot account profile (`GET /api/v4/users/me`). */
export async function me(ctx: Ctx): Promise<MattermostUser> {
  return await apiGet<MattermostUser>(ctx, "/api/v4/users/me", "Mattermost me");
}

/** List Mattermost teams the bot account belongs to. */
export async function list_teams(ctx: Ctx): Promise<MattermostTeam[]> {
  return await apiGet<MattermostTeam[]>(
    ctx,
    "/api/v4/users/me/teams",
    "Mattermost list_teams",
  );
}

/**
 * List Mattermost channels the bot is a member of. Omit `team_id` to list
 * channels across all teams the bot belongs to.
 */
export async function list_channels(
  args: { team_id?: string; include_deleted?: boolean } | undefined,
  ctx: Ctx,
): Promise<MattermostChannel[]> {
  const qs = query({ include_deleted: args?.include_deleted || undefined });
  if (args?.team_id?.trim()) {
    return await apiGet<MattermostChannel[]>(
      ctx,
      `/api/v4/users/me/teams/${encodeURIComponent(args.team_id.trim())}/channels${qs}`,
      "Mattermost list_channels",
    );
  }
  const teams = await list_teams(ctx);
  const all: MattermostChannel[] = [];
  const seen = new Set<string>();
  for (const team of teams) {
    const channels = await apiGet<MattermostChannel[]>(
      ctx,
      `/api/v4/users/me/teams/${encodeURIComponent(team.id)}/channels${qs}`,
      "Mattermost list_channels",
    );
    for (const ch of channels) {
      if (!seen.has(ch.id)) {
        seen.add(ch.id);
        all.push(ch);
      }
    }
  }
  return all;
}

/**
 * Look up a Mattermost channel by `channel_id` or `channel_name` (URL slug such
 * as `"centaur-devops"` or `"#town-square"`).
 */
export async function get_channel(
  args: { channel_id?: string; channel_name?: string; team_id?: string },
  ctx: Ctx,
): Promise<MattermostChannel> {
  if (args.channel_id?.trim()) {
    return await apiGet<MattermostChannel>(
      ctx,
      `/api/v4/channels/${encodeURIComponent(args.channel_id.trim())}`,
      "Mattermost get_channel",
    );
  }
  const slug = args.channel_name ? cleanChannelName(args.channel_name) : "";
  if (!slug) {
    throw new Error("channel_id or channel_name is required");
  }
  if (args.team_id?.trim()) {
    return await apiGet<MattermostChannel>(
      ctx,
      `/api/v4/teams/${encodeURIComponent(args.team_id.trim())}/channels/name/${encodeURIComponent(slug)}`,
      "Mattermost get_channel",
    );
  }
  const teams = await list_teams(ctx);
  let lastError: unknown;
  for (const team of teams) {
    const res = await ctx.fetch(
      `${apiBase(ctx)}/api/v4/teams/${encodeURIComponent(team.id)}/channels/name/${encodeURIComponent(slug)}`,
      {
        method: "GET",
        headers: authHeaders(ctx, { accept: "application/json" }),
      },
    );
    if (res.ok) {
      return (await res.json()) as MattermostChannel;
    }
    lastError = `HTTP ${res.status}: ${(await res.text()).slice(0, 300)}`;
  }
  throw new Error(
    `Mattermost channel "${slug}" not found in bot teams${lastError ? ` (${String(lastError)})` : ""}`,
  );
}

/**
 * Read recent posts from a Mattermost channel (chronological, oldest first).
 *
 * Accepts either `channel_id` or `channel_name` (slug such as `"centaur-devops"`).
 * Resolves author usernames by default (`resolve_users: true`). Use `per_page`
 * (default 30, max 200), `page`, `since` (epoch ms), `before` (post id), or
 * `after` (post id) to paginate.
 */
export async function list_channel_posts(
  args: {
    channel_id?: string;
    channel_name?: string;
    team_id?: string;
    page?: number;
    per_page?: number;
    since?: number;
    before?: string;
    after?: string;
    resolve_users?: boolean;
  },
  ctx: Ctx,
): Promise<MattermostPostList> {
  const channelId = await resolveChannelId(ctx, args);
  const perPage = Math.max(1, Math.min(200, Math.floor(args.per_page ?? 30)));
  const qs = query({
    page: args.page !== undefined ? Math.max(0, Math.floor(args.page)) : undefined,
    per_page: perPage,
    since: args.since,
    before: args.before?.trim() || undefined,
    after: args.after?.trim() || undefined,
  });
  const raw = await apiGet<RawPostList>(
    ctx,
    `/api/v4/channels/${encodeURIComponent(channelId)}/posts${qs}`,
    "Mattermost list_channel_posts",
  );
  return await hydratePostList(ctx, raw, args.resolve_users !== false, channelId);
}

/**
 * Read every post in a Mattermost thread (chronological, oldest first).
 * Pass either the thread's `root_id` or any reply's `post_id`.
 */
export async function get_thread(
  args: { post_id: string; per_page?: number; resolve_users?: boolean },
  ctx: Ctx,
): Promise<MattermostPostList> {
  const postId = (args.post_id ?? "").trim();
  if (!postId) throw new Error("post_id is required");
  const qs = query({
    perPage: args.per_page !== undefined ? Math.max(1, Math.min(200, Math.floor(args.per_page))) : undefined,
  });
  const raw = await apiGet<RawPostList>(
    ctx,
    `/api/v4/posts/${encodeURIComponent(postId)}/thread${qs}`,
    "Mattermost get_thread",
  );
  return await hydratePostList(ctx, raw, args.resolve_users !== false);
}

/**
 * Search Mattermost posts in a team using Mattermost search syntax (for example
 * `"in:centaur-devops deploy"` or `"from:kingy"`). Omit `team_id` to use the
 * bot's first team.
 */
export async function search_posts(
  args: {
    terms: string;
    team_id?: string;
    is_or_search?: boolean;
    resolve_users?: boolean;
  },
  ctx: Ctx,
): Promise<MattermostPostList> {
  const terms = (args.terms ?? "").trim();
  if (!terms) throw new Error("terms is required");
  let teamId = (args.team_id ?? "").trim();
  if (!teamId) {
    const teams = await list_teams(ctx);
    if (teams.length === 0) throw new Error("bot does not belong to any Mattermost team");
    teamId = teams[0].id;
  }
  const raw = await apiPost<RawPostList>(
    ctx,
    `/api/v4/teams/${encodeURIComponent(teamId)}/posts/search`,
    { terms, is_or_search: args.is_or_search === true },
    "Mattermost search_posts",
  );
  return await hydratePostList(ctx, raw, args.resolve_users !== false);
}

/**
 * Post a message to a Mattermost channel or thread (`root_id`), with optional
 * already-uploaded `file_ids`.
 */
export async function post_message(
  args: {
    channel_id?: string;
    channel_name?: string;
    team_id?: string;
    message: string;
    root_id?: string;
    file_ids?: string[];
  },
  ctx: Ctx,
): Promise<MattermostPost> {
  const channelId = await resolveChannelId(ctx, args);
  const payload: Record<string, unknown> = {
    channel_id: channelId,
    message: args.message ?? "",
  };
  if (args.root_id?.trim()) payload.root_id = args.root_id.trim();
  if (args.file_ids && args.file_ids.length > 0) payload.file_ids = args.file_ids;
  return await apiPost<MattermostPost>(
    ctx,
    "/api/v4/posts",
    payload,
    "Mattermost post_message",
  );
}

function basename(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts[parts.length - 1] ?? "file";
}

/**
 * Upload a file to a Mattermost channel and (by default) post it into the
 * channel or thread (`root_id`).
 *
 * Provide exactly one file source:
 * - `path`: a file path in the Code Mode workspace (`ctx.files`, e.g. from `tools.chart.render` or `ctx.files.write`).
 * - `content`: inline UTF-8 text (e.g. markdown, CSV, JSON, SVG, script).
 * - `content_base64`: base64-encoded binary content (e.g. PNG, PDF).
 *
 * Set `post: false` to upload the file without posting a message (returning `{ file }` so
 * you can attach multiple `file.id`s to a single `post_message`).
 */
export async function upload_file(
  args: {
    channel_id?: string;
    channel_name?: string;
    team_id?: string;
    path?: string;
    content?: string;
    content_base64?: string;
    filename?: string;
    content_type?: string;
    message?: string;
    root_id?: string;
    post?: boolean;
  },
  ctx: Ctx,
): Promise<UploadedMattermostFile> {
  const channelId = await resolveChannelId(ctx, args);
  const sources = [
    args.path !== undefined,
    args.content !== undefined,
    args.content_base64 !== undefined,
  ].filter(Boolean).length;
  if (sources !== 1) {
    throw new Error("provide exactly one of path, content, or content_base64");
  }

  let filename: string;
  let fileBody: string | Uint8Array | { file: string };
  if (args.path !== undefined) {
    const files = requireFiles(ctx, "mattermost.upload_file(path)");
    const info = await files.stat(args.path);
    if (!info) throw new Error(`file not found: ${args.path}`);
    filename = safeFilename(args.filename || basename(args.path), "upload");
    fileBody = { file: args.path };
  } else if (args.content_base64 !== undefined) {
    filename = safeFilename(args.filename || "upload.bin", "upload.bin");
    fileBody = ctx.base64.decode(args.content_base64);
  } else {
    filename = safeFilename(args.filename || "upload.txt", "upload.txt");
    fileBody = args.content ?? "";
  }

  const form = multipart([
    { name: "channel_id", body: channelId },
    {
      name: "files",
      filename,
      content_type: args.content_type || "application/octet-stream",
      body: fileBody,
    },
  ]);

  const res = await ctx.fetch(
    `${apiBase(ctx)}/api/v4/files${query({ channel_id: channelId })}`,
    {
      method: "POST",
      headers: authHeaders(ctx, {
        accept: "application/json",
        "content-type": form.content_type,
      }),
      body: form.body,
      timeout_ms: UPLOAD_TIMEOUT_MS,
    },
  );
  const uploaded = (await readJson(res, "Mattermost upload_file")) as {
    file_infos?: MattermostFileInfo[];
  };
  const file = uploaded.file_infos?.[0];
  if (!file || typeof file.id !== "string") {
    throw new Error("Mattermost upload_file succeeded but returned no file_infos");
  }

  if (args.post === false) {
    return { file };
  }
  const post = await post_message(
    {
      channel_id: channelId,
      message: args.message ?? "",
      root_id: args.root_id,
      file_ids: [file.id],
    },
    ctx,
  );
  return { file, post };
}

/** Inspect metadata for a Mattermost file attachment (`GET /api/v4/files/{file_id}/info`). */
export async function get_file_info(
  args: { file_id: string },
  ctx: Ctx,
): Promise<MattermostFileInfo> {
  const fileId = (args.file_id ?? "").trim();
  if (!fileId) throw new Error("file_id is required");
  return await apiGet<MattermostFileInfo>(
    ctx,
    `/api/v4/files/${encodeURIComponent(fileId)}/info`,
    "Mattermost get_file_info",
  );
}

/**
 * Download a Mattermost file attachment to the Code Mode workspace.
 *
 * @requires files
 */
export async function download_file(
  args: { file_id: string; path?: string },
  ctx: Ctx,
): Promise<SavedFile> {
  const fileId = (args.file_id ?? "").trim();
  if (!fileId) throw new Error("file_id is required");
  let filename = `${fileId}.bin`;
  if (!args.path) {
    const info = await get_file_info({ file_id: fileId }, ctx).catch(() => undefined);
    if (info?.name) filename = info.name;
  }
  const target = outputPath(args.path, "mattermost", filename);
  return await downloadTo(
    ctx,
    `${apiBase(ctx)}/api/v4/files/${encodeURIComponent(fileId)}`,
    target,
    "Mattermost download_file",
    {
      headers: authHeaders(ctx),
      timeout_ms: DOWNLOAD_TIMEOUT_MS,
    },
  );
}

/**
 * Decode a Centaur Mattermost thread key (`mattermost:<b64url(channel_id)>[:<b64url(root_post_id)>]`)
 * into Mattermost `channel_id` and optional `root_post_id`.
 */
export async function parse_thread_key(
  args: { thread_key: string },
  ctx: Ctx,
): Promise<ParsedMattermostThreadKey> {
  const parts = (args.thread_key ?? "").trim().split(":");
  if (parts.length < 2 || parts.length > 3 || parts[0] !== "mattermost") {
    throw new Error(`not a Mattermost thread key: ${JSON.stringify(args.thread_key)}`);
  }
  const channel_id = ctx.base64.decodeText(parts[1]).trim();
  if (!channel_id) {
    throw new Error(`invalid channel_id in thread key: ${JSON.stringify(args.thread_key)}`);
  }
  const root_post_id = parts[2] ? ctx.base64.decodeText(parts[2]).trim() : undefined;
  return root_post_id ? { channel_id, root_post_id } : { channel_id };
}
