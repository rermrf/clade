FROM node:22-bookworm-slim
WORKDIR /sdk
COPY package.json package-lock.json ./
RUN npm ci --omit=optional --fetch-timeout=1200000 --fetch-retries=1 --ignore-scripts --no-fund --no-audit && mkdir /index && chown node /index
USER node
RUN node -e "require('@lancedb/lancedb')"
CMD ["sleep", "infinity"]
