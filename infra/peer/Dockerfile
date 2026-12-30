FROM node:22-alpine3.21 AS node
FROM docker:27-dind
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/lib/libstdc++.so.6* /usr/lib/libgcc_s.so.1 /usr/lib/
RUN node --version && git --version && mkdir -p /app/tests/browser /app/fixtures/m4 /app/target/debug
# Use the image's cgroup v2 setup without enabling its TCP listener.
ENTRYPOINT ["/usr/local/bin/dind", "dockerd", "--host=unix:///var/run/docker.sock", "--bridge=none", "--iptables=false", "--ip6tables=false", "--ip-forward=false", "--ip-masq=false"]
