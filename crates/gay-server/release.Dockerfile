# ghcr.io/bogay/gay-server: gay-server alone, without an app (docs/server.md, "The gay-server
# image"). Release: publish builds it from the program the release ships, in the folder that is
# in gay-server-<version>-linux-x86_64.tar.gz:
#
#   docker build -f crates/gay-server/release.Dockerfile -t gay-server gay-server-<version>-linux-x86_64
#   docker run --rm -p 8787:8787 -v ./my-api:/app:ro -v my-api-data:/data gay-server
#
# crates/gay-server/Dockerfile is the other way: it builds the source, with one app inside.
#
# The base has to be the system the release is built on (ubuntu-latest) or a newer one, as the
# program needs that system's glibc. It has no certificates of its own: without any, gay-server
# uses the Mozilla roots it carries.
FROM ubuntu:26.04
# The user distroless calls nonroot, as in the other image, so a volume can move between them.
RUN mkdir /app /data && chown 65532:65532 /data
# gay-server.wasm is what `gay-server build --target workers` looks for next to the program.
COPY gay-server gay-server.wasm /usr/local/bin/
COPY LICENSE THIRD_PARTY_NOTICES.txt /usr/share/doc/gay-server/
USER 65532:65532
WORKDIR /data
VOLUME /data
EXPOSE 8787
# The app is /app, mounted or copied in. app.yaml's relative db: and blobs: are in /data, for
# every gay-server command, so /app can be read-only.
ENV GAY_SERVER_DATA=/data
# The port is app.yaml's (8787 without one), and --host 0.0.0.0 lets docker publish it. Flags
# after the image's name in docker run are added to these, and a flag given twice counts the
# last time.
ENTRYPOINT ["gay-server", "run", "/app", "--host", "0.0.0.0"]
