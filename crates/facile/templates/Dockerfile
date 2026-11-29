# Builds Facile, then a small image with the binary and the application.
FROM rust:1-bookworm AS build
RUN rustup target add wasm32-unknown-unknown
# What is only compiled when asked goes at the end of this line:
# `--features http3` (HTTP/3), `--features mongodb`, or `--features "http3 mongodb"`.
RUN cargo install --git https://github.com/maxlestage/Facile facile --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/cargo/bin/facile /usr/local/bin/facile
WORKDIR /app
COPY . .
ENV PORT=3000
EXPOSE 3000
# Without NUAGE_URL or DATABASE_URL the database is kept in /app/data, on the
# container's disk: mount it as a volume (`-v my-app-data:/app/data`), or set
# NUAGE_URL and NUAGE_TOKEN (a Nuage DB server) or DATABASE_URL.
CMD ["facile", "serve", "."]
