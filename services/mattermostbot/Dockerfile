# syntax=docker/dockerfile:1.7

FROM docker.io/library/node:25-slim AS hands-web
WORKDIR /repo
RUN --mount=type=cache,target=/root/.npm npm install -g pnpm@10.34.9
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY patches/ patches/
COPY services/console/web/package.json services/console/web/package.json
RUN --mount=type=cache,target=/root/.local/share/pnpm/store,sharing=locked \
    pnpm install --filter @centaur/console-web --frozen-lockfile
COPY services/console/web/ services/console/web/
RUN pnpm -C services/console/web build:hands \
    && find services/console/web/dist/hands/assets -type f -name '*.map' -delete

FROM oven/bun:1.4.4-slim

WORKDIR /repo
ENV NODE_ENV=production

RUN --mount=type=cache,target=/root/.bun/install/cache,sharing=locked \
    bun install -g pnpm@10.34.9

# Workspace manifests first so dependency install is a cached layer. mattermostbot depends on
# the @centaur/* workspace packages, so they must be present for pnpm to link workspace:* ranges.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY patches/ patches/
COPY packages/ packages/
COPY services/mattermostbot/package.json services/mattermostbot/package.json
RUN --mount=type=cache,target=/root/.local/share/pnpm/store,sharing=locked \
    pnpm install --filter mattermostbot --prod --frozen-lockfile

# Harness config files: response-context.ts imports the baked default models
# so Mattermost response metadata can name the model without a hardcoded copy.
COPY harness/ harness/
COPY services/mattermostbot/ services/mattermostbot/
COPY --from=hands-web /repo/services/console/web/dist/hands/ services/mattermostbot/web/
COPY services/console/public/icon-dark.svg services/console/public/icon-light.svg services/mattermostbot/web/
WORKDIR /repo/services/mattermostbot

EXPOSE 3001
ENV PORT=3001
# Run as the non-root `bun` user (uid/gid 1000) shipped by the base image; the bot only needs
# read access to /repo and listens on 3001 (>1024), so no ownership changes are required.
USER bun
CMD ["bun", "src/server.ts"]
