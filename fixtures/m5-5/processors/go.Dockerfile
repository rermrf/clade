FROM node:22-bookworm-slim
COPY go /opt/go
RUN chmod 755 /opt/go/bin/go /opt/go/pkg/tool/linux_amd64/* && mkdir /opt/cache && chown 1000 /opt/cache
ENV GOROOT=/opt/go GOCACHE=/opt/cache GOPROXY=off GOENV=off GOTOOLCHAIN=local CGO_ENABLED=0
USER 1000:1000
RUN /opt/go/bin/go version && /opt/go/bin/go build -p 2 testing net/http
