# A gay-server app as a small image (docs/server.md, "One file and Docker").
# From the repository's root:
#
#   docker build -f crates/gay-server/Dockerfile --build-arg APP=examples/server/hello -t hello .
#   docker run --rm -p 8787:8787 -v hello-data:/data hello
#
# The first stage builds gay-server and then the app as one file (`gay-server
# build`); the image holds only that file, on distroless (glibc, no shell),
# running as a user that isn't root. The database (app.yaml db:) goes in
# /data, a volume. `docker stop` sends SIGTERM: requests in flight finish
# first (limits.drain-ms).
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p gay-server
ARG APP=examples/server/hello
RUN target/release/gay-server build "$APP" --out /out/app && mkdir -p /out/data

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /out/app /app
COPY --from=build --chown=nonroot:nonroot /out/data /data
WORKDIR /data
VOLUME /data
EXPOSE 8787
# The app's settings come from its app.yaml; --host 0.0.0.0 so the port
# docker publishes reaches it. Add flags after the image name in docker run
# (--metrics 0.0.0.0:9090, --isolates 2, ...).
ENTRYPOINT ["/app", "--host", "0.0.0.0"]
