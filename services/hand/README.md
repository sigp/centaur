# Hand image

`services/hand` builds the slim image a Centaur hand runs: a Linux box with a
shell, Git, GitHub CLI, and `centaur-hand`, which serves nanocode's Codex
workspace tools (`exec_command`, `write_stdin`, `apply_patch`, `job_*`) over
HTTP. Code Mode cells call them as `tools.hand.<name>(...)`. It is not the
sandbox image and has no harness, session state, repo cache, or credentials of
its own.

## HTTP API

| Route | Auth | Answer |
|---|---|---|
| `POST /tools/{name}` on `:7070` | `Authorization: Bearer <hand token>` | The tool's answer for its JSON input (at most 4 MiB): `{success, output}`, and for `exec_command` and `write_stdin` also `exit_code` once the command exits or a numeric `session_id` while it runs; `404` for an unknown tool, `400` for bad JSON |
| `GET /files?path=<path>` on `:7070` | `Authorization: Bearer <hand token>` | Streams a regular file from the workspace as `application/octet-stream` with `Content-Length`; `404` if missing, `403` on symlink escape, `400` for invalid path or non-regular file |
| `PUT /files?path=<path>` on `:7070` | `Authorization: Bearer <hand token>` | Streams an upload (at most 100 MiB) atomically into the workspace and returns `{path, bytes}`; `413` if oversized, `403` on symlink escape, `400` for invalid path or directory target |
| `GET` or `PUT /artifact-file?path=<path>` on `:7070` | Hand bearer | Same workspace and file checks as `/files`, with a 50 GiB ceiling for artifact transfers |
| `GET /healthz` on `:7071` | none | `ok`, once the tool server is serving |

Process state (`exec_command` sessions polled by `write_stdin`) lives in the
daemon across calls and turns. Calls run concurrently; a client that
disconnects mid-call stops that call and the process it started.

## Run artifacts

Enable `apiRs.artifacts` on the chart with a private S3 bucket, its HTTPS
endpoint and a Secret containing `ACCESS_KEY` and `SECRET_KEY`. Only api-rs
needs these credentials. Configure the bucket to abort stale multipart uploads.

In `workflow` mode the workflow's default agent thread must have a leased,
authorized profile Hand to transfer files. No operation starts a new Hand.
A Code Mode cell can save a reviewed output, list the run's files and restore
one by ID before the lease ends.

```js
const file = await tools.artifacts.save({path: "out/results.json", name: "results.json"})
await tools.artifacts.list()
await tools.artifacts.restore({id: file.id, path: "restored/results.json"})
```

Python workflows can call the same service. The save is a durable step keyed
by name. Give a new revision a distinct step name. Restoration always runs
against the current workspace.

```python
file = await ctx.save_artifact(path="out/results.json", name="results.json", step="baseline")
files = await ctx.list_artifacts()
await ctx.restore_artifact(artifact_id=file["id"], path="restored/results.json")
```

Use plain filenames of up to 128 ASCII letters, digits, underscores, dashes
or periods with no leading period. A repeat save of the same name and bytes
returns the original receipt. The default limits are 16 files and 10 MiB
total per task with a seven-day lifetime. See the [workflow client](../../contrib/workflow-client/README.md)
for downloads after completion.

A separate deployment can use `application` mode. Its trusted backend checks
access to the external run. Using its admin credential it can POST raw bytes
with `X-Artifact-Name` and optional `X-Artifact-Sha256` to
`/api/workflows/artifacts/{run}`, GET a list at the same path and GET or DELETE
`/api/workflows/artifacts/{run}/{id}`. Application files have no automatic expiry.
They are unavailable to workflow cells and the workflow client.

Python-enabled derived images can use `centaur_artifacts` in
`/opt/centaur/python` for `upload_source`, `restore` and `workspace_patch`.
Directory packing and verified restoration use local temporary disk. Allow space
for both the archive and its extracted contents. Directory artifacts omit links
and special files. Patch capture uses a separate Git index and returns a file
list when the diff exceeds 32 MiB.

## Environment

| Variable | Default | Meaning |
|---|---|---|
| `CENTAUR_HAND_LISTEN` | `0.0.0.0:7070` | Tool server address. |
| `CENTAUR_HAND_HEALTH_LISTEN` | `0.0.0.0:7071` | Readiness address. |
| `CENTAUR_HAND_TOKEN_FILE` | `/var/run/centaur-hand/token` | The per-hand bearer, read once and never logged. The daemon refuses to start without it. |
| `CENTAUR_HAND_WORKSPACE` | `/home/agent/workspace` | Where tools run. |

Everything else comes from the pod spec, `hands.extraEnv` included. When
`/etc/centaur-hand/ca.crt` is mounted, `/entrypoint.sh` points
`SSL_CERT_FILE` and the usual client variables at the image's roots plus that
certificate.

The image sets `NO_COLOR=1` and `PY_COLORS=0` so tool output carries no color
escapes. Git has no identity: set `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`,
`GIT_COMMITTER_NAME`, and `GIT_COMMITTER_EMAIL` in `hands.extraEnv` or a
derived image so the hand's commits are attributed the way you want.

Git rewrites GitHub SSH URLs to HTTPS and uses `gh auth git-credential`. For
private clones, pushes, and `gh`, set `GITHUB_TOKEN` in `hands.extraEnv` to the
principal's iron-proxy replace placeholder (by convention the literal
`GITHUB_TOKEN`, never a real token); the hand's sidecar swaps it on the wire.

## Extending the image

Deployments build their own hand image with the toolchains their repositories
need, and describe them in `~/AGENTS.md`, which the model reads after checkout.
The base image's `~/AGENTS.md` describes the base; append a section for what
you add:

```dockerfile
FROM centaur-hand:latest

USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3 python3-venv \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL https://github.com/astral-sh/uv/releases/latest/download/uv-x86_64-unknown-linux-gnu.tar.gz \
       | tar -xz --strip-components=1 -C /usr/local/bin uv-x86_64-unknown-linux-gnu/uv
USER agent
RUN printf '%s\n' '' '## Python' \
    '- Python 3.12 and uv are installed. Use `uv venv` and `uv pip install`; system pip refuses installs.' \
    >> /home/agent/AGENTS.md
```

Keep the full entrypoint, `["/usr/bin/tini", "--", "/entrypoint.sh"]`, and the
`agent` user at uid/gid 1001. Add runtimes, CLIs, and libraries; never
per-lease files or secrets.

## Running locally

```bash
just _build-hand
install -d -m 0700 /tmp/hand-token
printf 'dev-token\n' > /tmp/hand-token/token
docker run --rm -p 7070:7070 -p 7071:7071 \
  -v /tmp/hand-token/token:/var/run/centaur-hand/token:ro \
  centaur-hand:latest
curl -fsS -H 'Authorization: Bearer dev-token' \
  -d '{"cmd": "uname -a"}' http://127.0.0.1:7070/tools/exec_command
```
