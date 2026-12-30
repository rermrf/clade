FROM node:22-bookworm-slim
WORKDIR /opt/tools
RUN npm install --ignore-scripts --no-fund --no-audit --fetch-timeout=1200000 --fetch-retries=1 --omit=optional \
      @openai/codex@0.180.0 @openai/codex-linux-x64@npm:@openai/codex@0.180.0-linux-x64 prettier@3.6.2
ENV PATH=/opt/tools/node_modules/.bin:$PATH HOME=/tmp CODEX_TELEMETRY_DISABLED=1
RUN codex --version && prettier --version
USER node
WORKDIR /work
