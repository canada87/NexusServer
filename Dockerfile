# syntax=docker/dockerfile:1
FROM rust:1-alpine AS build
WORKDIR /app
# Dependencies first, so they stay cached between source changes.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked
COPY src src
RUN touch src/main.rs && cargo build --release --locked

FROM scratch
COPY --from=build /app/target/release/nexusserver /nexusserver
ENV NEXUS_DATA_DIR=/data
VOLUME /data
EXPOSE 8080
# As PID 1 it would ignore SIGTERM; killing it is safe because notes are replaced atomically.
STOPSIGNAL SIGKILL
CMD ["/nexusserver"]
