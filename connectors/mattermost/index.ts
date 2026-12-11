import type { Ctx } from "../centaur";
import type { SavedFile } from "../_lib/files";
import { DOWNLOAD_TIMEOUT_MS, downloadTo, outputPath, requireFiles, safeFilename } from "../_lib/files";
import { query, readJson } from "../_lib/http";

// Mattermost through Centaur's api-rs proxy (/api/mattermost/*). The proxy holds the bot
// token and allows a channel only when the caller was granted the matching Upload, Download
// or History permission in the Console. A public channel the bot is a member of also allows
// History and Download without a grant, but never Upload (posting and file uploads).

const DEFAULT_CENTAUR_API = "http://api:8000";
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

/** A channel the caller may use, with the permissions it has there (`type`: O=public, P=private). */
export interface MattermostChannel {
  id: string;
  team_id: string;
  type: string;
  name: string;
  display_name: string;
  header?: string;
  purpose?: string;
  can_read_history?: boolean;
  can_upload?: boolean;
  can_download?: boolean;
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

function centaurBase(ctx: Ctx): string {
  return (ctx.env.CENTAUR_API_URL || DEFAULT_CENTAUR_API).replace(/\/+$/, "");
}

function centaurHeaders(ctx: Ctx, extra?: Record<string, string>): Record<string, string> {
  const headers: Record<string, string> = { accept: "application/json", ...extra };
  // Behind iron-proxy the API credential is injected for the API host.
  if (ctx.env.CENTAUR_API_BEARER_TOKEN) headers.authorization = `Bearer ${ctx.env.CENTAUR_API_BEARER_TOKEN}`;
  return headers;
}

function url(ctx: Ctx, path: string, params: Parameters<typeof query>[0] = {}): string {
  return `${centaurBase(ctx)}/api/mattermost${path}${query(params)}`;
}

function seg(value: string): string {
  return encodeURIComponent(value.trim());
}

async function apiGet<T>(ctx: Ctx, path: string, label: string, params?: Parameters<typeof query>[0]): Promise<T> {
  const res = await ctx.fetch(url(ctx, path, params), { method: "GET", headers: centaurHeaders(ctx) });
  return (await readJson(res, label)) as T;
}

async function apiPost<T>(ctx: Ctx, path: string, body: unknown, label: string): Promise<T> {
  const res = await ctx.fetch(url(ctx, path), {
    method: "POST",
    headers: centaurHeaders(ctx, { "content-type": "application/json" }),
    body: JSON.stringify(body),
  });
  return (await readJson(res, label)) as T;
}

function formatDisplayName(user: MattermostUser): string {
  const full = [user.first_name, user.last_name].filter(Boolean).join(" ").trim();
  return full || user.nickname || user.username;
}

async function resolveUsers(ctx: Ctx, userIds: string[]): Promise<Map<string, MattermostUser>> {
  const unique = [...new Set(userIds.filter(Boolean))];
  const map = new Map<string, MattermostUser>();
  for (let i = 0; i < unique.length; i += 200) {
    const res = await ctx.fetch(url(ctx, "/users/ids"), {
      method: "POST",
      headers: centaurHeaders(ctx, { "content-type": "application/json" }),
      body: JSON.stringify(unique.slice(i, i + 200)),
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
    ? await resolveUsers(ctx, posts.map((p) => p.user_id))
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
  if (!name) throw new Error("channel_id or channel_name is required");
  return (await get_channel({ channel_name: name, team_id: args.team_id }, ctx)).id;
}

/** Return the Mattermost bot account profile. */
export async function me(_args: Record<string, never>, ctx: Ctx): Promise<MattermostUser> {
  return await apiGet<MattermostUser>(ctx, "/users/me", "Mattermost me");
}

/** List Mattermost teams the bot account belongs to. */
export async function list_teams(_args: Record<string, never>, ctx: Ctx): Promise<MattermostTeam[]> {
  return await apiGet<MattermostTeam[]>(ctx, "/teams", "Mattermost list_teams");
}

/**
 * List the Mattermost channels you can use, each with `can_read_history`, `can_upload` and
 * `can_download`. Omit `team_id` for all teams. `query` filters by name or display name;
 * `history_only` keeps only channels whose history you can read.
 */
export async function list_channels(
  args: { team_id?: string; query?: string; history_only?: boolean } | undefined,
  ctx: Ctx,
): Promise<MattermostChannel[]> {
  const body = await apiGet<{ channels?: MattermostChannel[] }>(ctx, "/channels", "Mattermost list_channels", {
    team_id: args?.team_id?.trim() || undefined,
    query: args?.query?.trim() || undefined,
    history_only: args?.history_only || undefined,
  });
  return body.channels ?? [];
}

/**
 * Look up a Mattermost channel by `channel_id` or `channel_name` (URL slug such as
 * `"town-square"` or `"#town-square"`). Needs history permission on the channel.
 */
export async function get_channel(
  args: { channel_id?: string; channel_name?: string; team_id?: string },
  ctx: Ctx,
): Promise<MattermostChannel> {
  if (args.channel_id?.trim()) {
    return await apiGet<MattermostChannel>(ctx, `/channels/${seg(args.channel_id)}`, "Mattermost get_channel");
  }
  const slug = args.channel_name ? cleanChannelName(args.channel_name) : "";
  if (!slug) throw new Error("channel_id or channel_name is required");
  const byName = (teamId: string) =>
    ctx.fetch(url(ctx, `/teams/${seg(teamId)}/channels/name/${encodeURIComponent(slug)}`), {
      method: "GET",
      headers: centaurHeaders(ctx),
    });
  if (args.team_id?.trim()) {
    return (await readJson(await byName(args.team_id), "Mattermost get_channel")) as MattermostChannel;
  }
  let lastError = "";
  for (const team of await list_teams({}, ctx)) {
    const res = await byName(team.id);
    if (res.ok) return (await res.json()) as MattermostChannel;
    lastError = `HTTP ${res.status}: ${(await res.text()).slice(0, 300)}`;
  }
  throw new Error(`Mattermost channel "${slug}" not found in your teams${lastError ? ` (${lastError})` : ""}`);
}

/**
 * Read recent posts from a Mattermost channel (chronological, oldest first).
 *
 * Accepts `channel_id` or `channel_name`. Needs history permission on the channel. Resolves
 * author usernames by default (`resolve_users: true`). Use `per_page` (default 30, max 200),
 * `page`, `since` (epoch ms), `before` (post id) or `after` (post id) to paginate.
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
  const raw = await apiGet<RawPostList>(ctx, `/channels/${seg(channelId)}/posts`, "Mattermost list_channel_posts", {
    page: args.page !== undefined ? Math.max(0, Math.floor(args.page)) : undefined,
    per_page: Math.max(1, Math.min(200, Math.floor(args.per_page ?? 30))),
    since: args.since,
    before: args.before?.trim() || undefined,
    after: args.after?.trim() || undefined,
  });
  return await hydratePostList(ctx, raw, args.resolve_users !== false, channelId);
}

/**
 * Read every post in a Mattermost thread (chronological, oldest first). Pass the thread's
 * `root_id` or any reply's `post_id`. Needs history permission on the thread's channel.
 */
export async function get_thread(
  args: { post_id: string; per_page?: number; resolve_users?: boolean },
  ctx: Ctx,
): Promise<MattermostPostList> {
  const postId = (args.post_id ?? "").trim();
  if (!postId) throw new Error("post_id is required");
  const raw = await apiGet<RawPostList>(ctx, `/posts/${seg(postId)}/thread`, "Mattermost get_thread", {
    perPage: args.per_page !== undefined ? Math.max(1, Math.min(200, Math.floor(args.per_page))) : undefined,
  });
  return await hydratePostList(ctx, raw, args.resolve_users !== false);
}

/**
 * Search Mattermost posts in a team using Mattermost search syntax (for example
 * `"in:town-square deploy"` or `"from:alice"`). Omit `team_id` to use your first team. Results
 * are limited to channels whose history you can read.
 */
export async function search_posts(
  args: { terms: string; team_id?: string; is_or_search?: boolean; resolve_users?: boolean },
  ctx: Ctx,
): Promise<MattermostPostList> {
  const terms = (args.terms ?? "").trim();
  if (!terms) throw new Error("terms is required");
  let teamId = (args.team_id ?? "").trim();
  if (!teamId) {
    const teams = await list_teams({}, ctx);
    if (teams.length === 0) throw new Error("you do not belong to any Mattermost team");
    teamId = teams[0].id;
  }
  const raw = await apiPost<RawPostList>(
    ctx,
    `/teams/${seg(teamId)}/posts/search`,
    { terms, is_or_search: args.is_or_search === true },
    "Mattermost search_posts",
  );
  return await hydratePostList(ctx, raw, args.resolve_users !== false);
}

/**
 * Post a message to a Mattermost channel or thread (`root_id`), with optional already-uploaded
 * `file_ids`. Needs upload permission on the channel.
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
  const payload: Record<string, unknown> = { channel_id: channelId, message: args.message ?? "" };
  if (args.root_id?.trim()) payload.root_id = args.root_id.trim();
  if (args.file_ids && args.file_ids.length > 0) payload.file_ids = args.file_ids;
  return await apiPost<MattermostPost>(ctx, "/posts", payload, "Mattermost post_message");
}

function basename(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts[parts.length - 1] ?? "file";
}

/**
 * Upload a file to a Mattermost channel and (by default) post it into the channel or thread
 * (`root_id`). Needs upload permission on the channel.
 *
 * Provide exactly one file source:
 * - `path`: a file path in the Code Mode workspace (`ctx.files`).
 * - `content`: inline UTF-8 text.
 * - `content_base64`: base64-encoded binary content.
 *
 * Set `post: false` to upload without posting (returns `{ file }`, so you can attach several
 * `file.id`s to one `post_message`).
 *
 * @requires files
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
  const sources = [args.path !== undefined, args.content !== undefined, args.content_base64 !== undefined].filter(
    Boolean,
  ).length;
  if (sources !== 1) throw new Error("provide exactly one of path, content, or content_base64");

  let filename: string;
  let body: string | Uint8Array | { file: string };
  if (args.path !== undefined) {
    const info = await requireFiles(ctx, "mattermost.upload_file(path)").stat(args.path);
    if (!info) throw new Error(`file not found: ${args.path}`);
    filename = safeFilename(args.filename || basename(args.path), "upload");
    body = { file: args.path };
  } else if (args.content_base64 !== undefined) {
    filename = safeFilename(args.filename || "upload.bin", "upload.bin");
    body = ctx.base64.decode(args.content_base64);
  } else {
    filename = safeFilename(args.filename || "upload.txt", "upload.txt");
    body = args.content ?? "";
  }

  const res = await ctx.fetch(url(ctx, "/files", { channel_id: channelId, filename }), {
    method: "POST",
    headers: centaurHeaders(ctx, { "content-type": args.content_type || "application/octet-stream" }),
    body,
    timeout_ms: UPLOAD_TIMEOUT_MS,
  });
  const uploaded = (await readJson(res, "Mattermost upload_file")) as { file_infos?: MattermostFileInfo[] };
  const file = uploaded.file_infos?.[0];
  if (!file || typeof file.id !== "string") {
    throw new Error("Mattermost upload_file succeeded but returned no file_infos");
  }
  if (args.post === false) return { file };
  const post = await post_message(
    { channel_id: channelId, message: args.message ?? "", root_id: args.root_id, file_ids: [file.id] },
    ctx,
  );
  return { file, post };
}

/** Inspect metadata for a Mattermost file attachment. Needs download permission on its channel. */
export async function get_file_info(args: { file_id: string }, ctx: Ctx): Promise<MattermostFileInfo> {
  const fileId = (args.file_id ?? "").trim();
  if (!fileId) throw new Error("file_id is required");
  return await apiGet<MattermostFileInfo>(ctx, `/files/${seg(fileId)}/info`, "Mattermost get_file_info");
}

/**
 * Download a Mattermost file attachment to the Code Mode workspace. Needs download permission
 * on the file's channel.
 *
 * @requires files
 */
export async function download_file(args: { file_id: string; path?: string }, ctx: Ctx): Promise<SavedFile> {
  const fileId = (args.file_id ?? "").trim();
  if (!fileId) throw new Error("file_id is required");
  let filename = `${fileId}.bin`;
  if (!args.path) {
    const info = await get_file_info({ file_id: fileId }, ctx).catch(() => undefined);
    if (info?.name) filename = info.name;
  }
  return await downloadTo(
    ctx,
    url(ctx, `/files/${seg(fileId)}`),
    outputPath(args.path, "mattermost", filename),
    "Mattermost download_file",
    { headers: centaurHeaders(ctx), timeout_ms: DOWNLOAD_TIMEOUT_MS },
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
  if (!channel_id) throw new Error(`invalid channel_id in thread key: ${JSON.stringify(args.thread_key)}`);
  const root_post_id = parts[2] ? ctx.base64.decodeText(parts[2]).trim() : undefined;
  return root_post_id ? { channel_id, root_post_id } : { channel_id };
}
