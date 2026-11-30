# syntax=docker/dockerfile:1.7

FROM oven/bun:1.4.4-slim@sha256:1846adf22496bd711036aae8be147e57bdebbaea2e5264e3e0b5af1db187d9a4

LABEL org.opencontainers.image.source="https://github.com/sigp/centaur"

WORKDIR /app

COPY services/llm-gateway/package.json services/llm-gateway/bun.lock ./
RUN bun install --frozen-lockfile --production

COPY services/llm-gateway/src ./src
COPY services/llm-gateway/models.yml ./models.yml

RUN useradd --system --uid 1001 --create-home --shell /usr/sbin/nologin gateway \
    && chown -R gateway:gateway /app

USER 1001:1001

ENV PORT=8443 \
    METRICS_PORT=9090 \
    ADMIN_PORT=8080 \
    MODELS_FILE=/app/models.yml

EXPOSE 8443 9090 8080

CMD ["bun", "run", "src/index.ts"]
