FROM docker:27-dind AS tools
FROM node:22-alpine3.21
COPY --from=tools /usr/bin/git /usr/bin/git
COPY --from=tools /usr/lib/libpcre2-8.so.0* /usr/lib/
COPY provider.cjs verify.cjs /lab/
USER node
WORKDIR /tmp
ENTRYPOINT ["node","/lab/provider.cjs"]
