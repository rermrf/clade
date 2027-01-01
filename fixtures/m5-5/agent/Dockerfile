FROM node:22-bookworm-slim
COPY --chmod=0555 editor /opt/clade/editor
# Windows checkouts may use CRLF. Linux treats a trailing CR as part of the interpreter path.
RUN ["sed", "-i", "s/\\r$//", "/opt/clade/editor"]
WORKDIR /work
USER 1000:1000
