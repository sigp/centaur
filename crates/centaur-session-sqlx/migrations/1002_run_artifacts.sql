-- A scope belongs either to an internal workflow task (stable across attempts)
-- or to a trusted application's run. Never resolve a blob by its id alone.
CREATE TABLE run_artifacts (
    id text PRIMARY KEY,
    scope text NOT NULL,
    name text NOT NULL,
    sha256 text CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    size bigint CHECK (size > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz,
    CHECK ((sha256 IS NULL) = (size IS NULL)),
    CHECK (sha256 IS NOT NULL OR expires_at IS NOT NULL)
);
CREATE INDEX run_artifacts_scope_idx ON run_artifacts (scope, created_at);
CREATE INDEX run_artifacts_expiry_idx ON run_artifacts (expires_at) WHERE expires_at IS NOT NULL;

-- All readers (including retries and quota checks) see the same committed set.
CREATE VIEW visible_run_artifacts AS
SELECT id, scope, name, sha256, size,
       extract(epoch FROM created_at)::bigint AS created,
       extract(epoch FROM expires_at)::bigint AS expires
FROM run_artifacts
WHERE sha256 IS NOT NULL AND (expires_at IS NULL OR expires_at > now());
