FROM node:22-bookworm-slim
COPY session.cjs sources.cjs /opt/clade/
ARG SAMPLE=none
RUN printf '%s' "$SAMPLE" > /opt/clade/sample
WORKDIR /work
USER node
