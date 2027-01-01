FROM node:22-bookworm-slim
COPY lib /opt/typescript/lib
COPY LICENSE.txt /opt/typescript/
USER 1000:1000
RUN node /opt/typescript/lib/tsc.js --version
