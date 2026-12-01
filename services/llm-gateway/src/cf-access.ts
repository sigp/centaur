import { createHash } from "crypto";
import type { Context } from "hono";

export type AdminRole = "admin" | "viewer" | "service";

export interface AdminIdentity {
  email: string;
  githubLogin: string | null;
  githubTeams: string[];
  role: AdminRole;
  isServiceToken: boolean;
}

export interface DynamicAccessPolicy {
  adminEmails: Set<string>;
  adminGithubTeams: Set<string>;
  allowOrgViewers: boolean;
}

export interface CfAccessConfig {
  teamDomain: string | null;
  audience: string | null;
  githubOrg: string;
  adminEmails: Set<string>;
  adminGithubTeams: Set<string>;
  allowOrgViewers?: boolean;
  getPolicy?: () => Promise<DynamicAccessPolicy>;
}

interface AccessClaims {
  email?: unknown;
  common_name?: unknown;
  aud?: unknown;
  iss?: unknown;
  exp?: unknown;
  nbf?: unknown;
  [key: string]: unknown;
}

interface JsonWebKeyData {
  alg?: unknown;
  kid?: unknown;
  kty?: unknown;
  [key: string]: unknown;
}

interface JsonWebKeySet {
  keys?: JsonWebKeyData[];
}

interface AccessIdentityPayload {
  idp?: { username?: unknown } | null;
  teams?: unknown;
  orgs?: unknown;
}

export class AccessAuthError extends Error {
  constructor(
    message: string,
    public readonly status: 401 | 403 = 401,
  ) {
    super(message);
  }
}

const JWKS_TTL_MS = 10 * 60 * 1000;
const IDENTITY_TTL_MS = 5 * 60 * 1000;
const IDENTITY_CACHE_MAX = 2048;

const jwksCache = new Map<string, { expiresAt: number; keys: Map<string, CryptoKey> }>();
const jwksFetches = new Map<string, Promise<Map<string, CryptoKey>>>();
const identityCache = new Map<string, { expiresAt: number; identity: { githubLogin: string | null; githubTeams: string[] } }>();

function base64UrlBytes(value: string): Uint8Array {
  if (!/^[A-Za-z0-9_-]*$/.test(value)) throw new AccessAuthError("invalid Cloudflare Access token encoding");
  const padded = value.replace(/-/g, "+").replace(/_/g, "/") + "=".repeat((4 - (value.length % 4)) % 4);
  const raw = atob(padded);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i += 1) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

function domainUrl(teamDomain: string): string {
  let value = teamDomain.trim();
  if (value.startsWith("https://")) value = value.slice("https://".length);
  else if (value.startsWith("http://")) value = value.slice("http://".length);
  while (value.endsWith("/")) value = value.slice(0, -1);
  if (!value || /[^a-zA-Z0-9.:-]/.test(value)) throw new AccessAuthError("invalid Cloudflare Access team domain");
  return `https://${value}`;
}

async function fetchJwks(teamDomain: string): Promise<Map<string, CryptoKey>> {
  const endpoint = `${domainUrl(teamDomain)}/cdn-cgi/access/certs`;
  let body: JsonWebKeySet;
  try {
    const res = await fetch(endpoint, { headers: { accept: "application/json" }, signal: AbortSignal.timeout(10_000) });
    if (!res.ok) throw new AccessAuthError("Cloudflare Access signing keys unavailable");
    body = (await res.json()) as JsonWebKeySet;
  } catch (err) {
    if (err instanceof AccessAuthError) throw err;
    throw new AccessAuthError("Cloudflare Access signing keys unavailable");
  }
  if (!body || !Array.isArray(body.keys)) throw new AccessAuthError("Cloudflare Access returned invalid signing keys");
  const keys = new Map<string, CryptoKey>();
  await Promise.all(
    body.keys.map(async (jwk) => {
      const kid = typeof jwk.kid === "string" ? jwk.kid : null;
      if (!kid || jwk.kty !== "RSA" || jwk.alg !== "RS256") return;
      try {
        const key = await crypto.subtle.importKey(
          "jwk",
          jwk as never,
          { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
          false,
          ["verify"],
        );
        keys.set(kid, key);
      } catch {
        // Ignore unusable keys.
      }
    }),
  );
  if (!keys.size) throw new AccessAuthError("Cloudflare Access returned no usable signing keys");
  jwksCache.set(endpoint, { expiresAt: Date.now() + JWKS_TTL_MS, keys });
  return keys;
}

async function signingKeys(teamDomain: string, forceRefresh = false): Promise<Map<string, CryptoKey>> {
  const endpoint = `${domainUrl(teamDomain)}/cdn-cgi/access/certs`;
  const cached = jwksCache.get(endpoint);
  if (!forceRefresh && cached && cached.expiresAt > Date.now()) return cached.keys;
  const pending = jwksFetches.get(endpoint);
  if (pending && !forceRefresh) return pending;
  const req = fetchJwks(teamDomain).finally(() => jwksFetches.delete(endpoint));
  jwksFetches.set(endpoint, req);
  return req;
}

function hasAudience(claim: unknown, audience: string): boolean {
  return typeof claim === "string" ? claim === audience : Array.isArray(claim) && claim.some((x) => x === audience);
}

function claimNumber(claim: unknown): number | null {
  return typeof claim === "number" && Number.isFinite(claim)
    ? claim
    : typeof claim === "string" && /^\d+(?:\.\d+)?$/.test(claim)
      ? Number(claim)
      : null;
}

export async function verifyAccessJwt(
  assertion: string,
  teamDomain: string,
  audience: string,
): Promise<{ email: string | null; commonName: string | null; claims: AccessClaims }> {
  const parts = assertion.split(".");
  if (parts.length !== 3) throw new AccessAuthError("invalid Cloudflare Access token");
  const [encodedHeader, encodedPayload, encodedSignature] = parts as [string, string, string];
  let header: { alg?: unknown; kid?: unknown };
  let payload: AccessClaims;
  try {
    header = JSON.parse(new TextDecoder().decode(base64UrlBytes(encodedHeader)));
    payload = JSON.parse(new TextDecoder().decode(base64UrlBytes(encodedPayload)));
  } catch {
    throw new AccessAuthError("invalid Cloudflare Access token JSON");
  }
  if (header.alg !== "RS256" || typeof header.kid !== "string") {
    throw new AccessAuthError("unsupported Cloudflare Access token");
  }
  const signed = new TextEncoder().encode(`${encodedHeader}.${encodedPayload}`);
  const signature = base64UrlBytes(encodedSignature);
  let key = (await signingKeys(teamDomain)).get(header.kid);
  if (!key) key = (await signingKeys(teamDomain, true)).get(header.kid);
  const valid =
    key &&
    (await crypto.subtle.verify(
      { name: "RSASSA-PKCS1-v1_5" },
      key,
      signature as unknown as Parameters<typeof crypto.subtle.verify>[2],
      signed as unknown as Parameters<typeof crypto.subtle.verify>[3],
    ));
  if (!valid) throw new AccessAuthError("Cloudflare Access token signature is invalid");

  if (!hasAudience(payload.aud, audience)) throw new AccessAuthError("Cloudflare Access token audience is invalid");
  const now = Math.floor(Date.now() / 1000);
  const exp = claimNumber(payload.exp);
  if (exp === null || exp <= now) throw new AccessAuthError("Cloudflare Access token has expired");
  const nbf = claimNumber(payload.nbf);
  if (nbf !== null && nbf > now + 30) throw new AccessAuthError("Cloudflare Access token is not active");
  const issuer = typeof payload.iss === "string" ? payload.iss.replace(/\/+$/, "") : null;
  if (!issuer || issuer !== domainUrl(teamDomain)) throw new AccessAuthError("Cloudflare Access token issuer is invalid");

  const email = typeof payload.email === "string" && payload.email.trim() ? payload.email.trim().toLowerCase() : null;
  const commonName =
    typeof payload.common_name === "string" && payload.common_name.trim() ? payload.common_name.trim() : null;
  if (!email && !commonName) throw new AccessAuthError("Cloudflare Access token has no subject");
  return { email, commonName, claims: payload };
}

export function extractGithubIdentity(
  body: AccessIdentityPayload,
  githubOrg: string,
): { githubLogin: string | null; githubTeams: string[] } {
  const orgs = Array.isArray(body.orgs) ? body.orgs : [];
  const orgIds = new Set(
    orgs.flatMap((value) => {
      if (!value || typeof value !== "object") return [];
      const row = value as Record<string, unknown>;
      return typeof row.name === "string" &&
        row.name.toLowerCase() === githubOrg.toLowerCase() &&
        (typeof row.id === "string" || typeof row.id === "number")
        ? [String(row.id)]
        : [];
    }),
  );
  const teams: string[] = [];
  if (Array.isArray(body.teams)) {
    for (const value of body.teams) {
      if (!value || typeof value !== "object") continue;
      const row = value as Record<string, unknown>;
      if (orgIds.size > 0 && !orgIds.has(String(row.org_id))) continue;
      for (const field of [row.name, row.slug]) {
        if (typeof field === "string" && field.trim()) {
          const normalized = field.trim().toLowerCase();
          if (!teams.includes(normalized)) teams.push(normalized);
        }
      }
    }
  }
  const login = body.idp && typeof body.idp.username === "string" ? body.idp.username.trim() : "";
  return { githubLogin: login || null, githubTeams: teams };
}

async function fetchGithubIdentity(
  teamDomain: string,
  token: string,
  githubOrg: string,
): Promise<{ githubLogin: string | null; githubTeams: string[] }> {
  const cacheKey = createHash("sha256").update(token).digest("hex");
  const cached = identityCache.get(cacheKey);
  if (cached && cached.expiresAt > Date.now()) return cached.identity;
  const res = await fetch(`${domainUrl(teamDomain)}/cdn-cgi/access/get-identity`, {
    headers: { cookie: `CF_Authorization=${token}`, accept: "application/json" },
    signal: AbortSignal.timeout(10_000),
  });
  if (!res.ok) return { githubLogin: null, githubTeams: [] };
  const identity = extractGithubIdentity((await res.json()) as AccessIdentityPayload, githubOrg);
  if (identityCache.size >= IDENTITY_CACHE_MAX) {
    identityCache.delete(identityCache.keys().next().value!);
  }
  identityCache.set(cacheKey, { expiresAt: Date.now() + IDENTITY_TTL_MS, identity });
  return identity;
}

export function resolveAdminRole(
  email: string,
  githubTeams: string[],
  cfg: Pick<CfAccessConfig, "adminEmails" | "adminGithubTeams">,
): "admin" | "viewer" {
  if (cfg.adminEmails.has(email.toLowerCase())) return "admin";
  if (githubTeams.some((t) => cfg.adminGithubTeams.has(t.toLowerCase()))) return "admin";
  return "viewer";
}

export type AdminAuthenticator = (c: Context) => Promise<AdminIdentity | null>;

export function createCfAccessAuthenticator(cfg: CfAccessConfig): AdminAuthenticator {
  const resolvePolicy = async (): Promise<DynamicAccessPolicy> => {
    if (cfg.getPolicy) return cfg.getPolicy();
    return {
      adminEmails: cfg.adminEmails,
      adminGithubTeams: cfg.adminGithubTeams,
      allowOrgViewers: cfg.allowOrgViewers ?? true,
    };
  };

  return async (c: Context): Promise<AdminIdentity | null> => {
    const policy = await resolvePolicy();
    if (!cfg.teamDomain || !cfg.audience) {
      // Local/dev mode (never used when CF_ACCESS_TEAM_DOMAIN + CF_ACCESS_AUD are set).
      const email = (c.req.header("x-admin-user") || "local@sigmaprime.io").trim().toLowerCase();
      const teamsRaw = c.req.header("x-admin-teams") || "";
      const githubTeams = teamsRaw
        .split(",")
        .map((s) => s.trim().toLowerCase())
        .filter(Boolean);
      const roleHeader = c.req.header("x-admin-role")?.trim().toLowerCase();
      const role: AdminRole =
        roleHeader === "viewer"
          ? "viewer"
          : roleHeader === "service"
            ? "service"
            : roleHeader === "admin"
              ? "admin"
              : resolveAdminRole(email, githubTeams, policy);
      if (role === "viewer" && !policy.allowOrgViewers) {
        throw new AccessAuthError("access is restricted to gateway admins", 403);
      }
      return { email, githubLogin: null, githubTeams, role, isServiceToken: role === "service" };
    }

    const assertion = c.req.header("cf-access-jwt-assertion")?.trim();
    if (!assertion) return null;

    const verified = await verifyAccessJwt(assertion, cfg.teamDomain, cfg.audience);
    if (!verified.email && verified.commonName) {
      return {
        email: `service:${verified.commonName}`,
        githubLogin: null,
        githubTeams: [],
        role: "service",
        isServiceToken: true,
      };
    }

    const email = verified.email!;
    let githubLogin: string | null = null;
    let githubTeams: string[] = [];
    try {
      const gh = await fetchGithubIdentity(cfg.teamDomain, assertion, cfg.githubOrg);
      githubLogin = gh.githubLogin;
      githubTeams = gh.githubTeams;
    } catch {
      // Fail safely to email-only check if get-identity is transiently unavailable.
    }

    const role = resolveAdminRole(email, githubTeams, policy);
    if (role === "viewer" && !policy.allowOrgViewers) {
      throw new AccessAuthError("access is restricted to gateway admins", 403);
    }
    return { email, githubLogin, githubTeams, role, isServiceToken: false };
  };
}
