# Exact linux/amd64 layers of library/rust:1.91.1-slim-bookworm. Neither
# contains a whiteout. Avoid registry resolution by the offline builder.
FROM scratch
LABEL org.opencontainers.image.base.digest="sha256:8514999d4786ef12efe89239e86b3d0a021b94b9d35108c8efe6c79ca7dc1a65"
ADD ae4ce04d0e1ccb5db08fa441b79635de5590399fae652d10bd3379b231be0ead /
ADD 71b62edce77096f953090f649fe5c4629eec2b41f9861782317c206c7d2a5f96 /
ENV PATH=/usr/local/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo
RUN set -eu; test "$(uname -m)" = x86_64; \
    test "$(rustc --version)" = "rustc 1.91.1 (ed61e7d7e 2025-11-07)"; \
    test "$(cargo --version)" = "cargo 1.91.1 (ea2d97820 2025-10-10)"; \
    for bin in cargo rustc rustdoc; do ln -sf "$(rustup which "$bin")" "/usr/local/cargo/bin/$bin"; done; \
    mkdir -p /opt/cargo; \
    printf '%s\n' '[source.crates-io]' 'replace-with = "locked"' '[source.locked]' 'directory = "/opt/vendor"' '[net]' 'offline = true' > /opt/cargo/config.toml
COPY guard.c /opt/clade/guard.c
RUN cc -O2 -Wall -Werror /opt/clade/guard.c -o /opt/clade/guard
COPY manifest /opt/dependencies.sha256
COPY locks.json /opt/locks.json
COPY vendor/ /opt/vendor/
WORKDIR /work
USER 1000:1000
RUN cargo --version && rustc -vV && cc --version && sha256sum /opt/dependencies.sha256
